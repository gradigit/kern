//! File codec: encoding detection, byte-identical round trips, line-ending
//! restoration and the shell open/save path that uses it.

mod common;

use std::path::{Path, PathBuf};

use common::{app, key_with, scratch, type_text};
use kern_shell::encoding::{
    decode, decode_file, decode_file_owned, detect_line_ending, encode, encode_with_encoding,
    Encoding, FileMeta, LineEnding,
};
use kern_shell::{App, Effect, Event};
use kern_view::{Key, MockMetrics, Modifiers};

/// The 3.8 MB benchmark fixture, relative to the repository root.
const BIG_FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

/// The repository fixture `relative`, found from this crate upward.
fn repo_fixture(relative: &str) -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(relative).is_file())
        .map(|root| root.join(relative))
        .unwrap_or_else(|| panic!("fixture {relative} not found above {}", start.display()))
}

/// The single save effect of `effects`: its path and the bytes the host writes.
fn save(effects: &[Effect]) -> (&Path, &[u8]) {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Save { path, contents } => Some((path.as_path(), contents.as_slice())),
            _ => None,
        })
        .expect("a save effect")
}

// -- detection ------------------------------------------------------------

#[test]
fn decode_detects_each_encoding() {
    let cases: &[(&[u8], Encoding, &str)] = &[
        (&b"plain"[..], Encoding::Utf8, "plain"),
        (&b"\xEF\xBB\xBFplain"[..], Encoding::Utf8Bom, "plain"),
        (&b"\xFF\xFEh\x00i\x00"[..], Encoding::Utf16Le, "hi"),
        (&b"\xFE\xFF\x00h\x00i"[..], Encoding::Utf16Be, "hi"),
        // E9 alone is not valid UTF-8: the Latin-1 fallback reads it.
        (&b"caf\xE9"[..], Encoding::Latin1, "café"),
    ];
    for &(bytes, encoding, text) in cases {
        let (decoded, meta) = decode(bytes);
        assert_eq!(decoded, text, "text of {bytes:02X?}");
        assert_eq!(meta.encoding, encoding, "encoding of {bytes:02X?}");
    }
}

#[test]
fn a_utf8_bom_is_stripped_on_open_and_written_back_on_save() {
    let (text, meta) = decode(b"\xEF\xBB\xBFtitle\n");
    assert_eq!(text, "title\n", "the BOM is not a document character");
    assert_eq!(meta.encoding, Encoding::Utf8Bom);
    assert_eq!(encode(&text, &meta), b"\xEF\xBB\xBFtitle\n");
    assert_eq!(encode(&text, &FileMeta::default()), b"title\n");
}

#[test]
fn utf16_without_a_bom_is_not_guessed() {
    // "hi" in UTF-16 LE is also valid UTF-8 (ASCII plus NULs): without a BOM
    // the bytes are taken literally as UTF-8, and the round trip is
    // byte-identical - a guess that is wrong would corrupt on save instead.
    let (text, meta) = decode(b"h\x00i\x00");
    assert_eq!(meta.encoding, Encoding::Utf8);
    assert_eq!(text, "h\u{0}i\u{0}");
    assert_eq!(encode(&text, &meta), b"h\x00i\x00");
}

// -- round trips ----------------------------------------------------------

#[test]
fn round_trip_is_byte_identical_for_every_encoding() {
    const SAMPLE: &str = "first line\nsecond: é中🙂\n\nlast without newline";
    for encoding in [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
    ] {
        for line_ending in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
            let meta = FileMeta {
                encoding,
                line_ending,
            };
            let bytes = encode(SAMPLE, &meta);
            let (text, decoded) = decode(&bytes);
            assert_eq!(decoded, meta, "{encoding:?} {line_ending:?}");
            assert_eq!(text, SAMPLE, "{encoding:?} {line_ending:?}");
            assert_eq!(
                encode(&text, &decoded),
                bytes,
                "byte-identical round trip for {encoding:?} {line_ending:?}"
            );
        }
    }
}

#[test]
fn latin1_round_trips() {
    for sample in ["café naïve\n", "café\r\nnaïve\r\n", "± 255 chars"] {
        let meta = FileMeta {
            encoding: Encoding::Latin1,
            line_ending: detect_line_ending(sample),
        };
        let bytes = encode(sample, &meta);
        let (text, decoded) = decode(&bytes);
        assert_eq!(text, kern_shell::encoding::normalize_line_endings(sample));
        assert_eq!(decoded, meta);
        assert_eq!(encode(&text, &decoded), bytes);
    }
    // Every Latin-1 byte survives; CR is excluded because it is a line
    // ending and is normalized on save.
    let bytes: Vec<u8> = (0..=255u8).filter(|&byte| byte != b'\r').collect();
    let (text, meta) = decode(&bytes);
    assert_eq!(meta.encoding, Encoding::Latin1);
    assert_eq!(text.chars().count(), 255);
    assert_eq!(encode(&text, &meta), bytes);
}

#[test]
fn latin1_upgrades_to_utf8_when_the_text_no_longer_fits() {
    let meta = FileMeta {
        encoding: Encoding::Latin1,
        line_ending: LineEnding::Lf,
    };
    assert!(Encoding::Latin1.can_represent("café"));
    assert!(!Encoding::Latin1.can_represent("🙂"));
    assert_eq!(Encoding::Latin1.effective_for("café"), Encoding::Latin1);
    assert_eq!(Encoding::Latin1.effective_for("🙂"), Encoding::Utf8);
    let (bytes, encoding) = encode_with_encoding("🙂", &meta);
    assert_eq!(
        encoding,
        Encoding::Utf8,
        "the effective encoding is reported"
    );
    assert_eq!(bytes, "🙂".as_bytes(), "UTF-8 instead of losing the emoji");
    assert_eq!(decode(&bytes).0, "🙂");
}

#[test]
fn surrogate_pairs_round_trip_through_utf16() {
    // U+1F642, a non-BMP character: one surrogate pair in UTF-16.
    let le = [0xFF, 0xFE, 0x3D, 0xD8, 0x42, 0xDE];
    let be = [0xFE, 0xFF, 0xD8, 0x3D, 0xDE, 0x42];
    assert_eq!(
        decode(&le),
        (
            "🙂".to_string(),
            FileMeta {
                encoding: Encoding::Utf16Le,
                line_ending: LineEnding::Lf,
            }
        )
    );
    assert_eq!(
        encode(
            "🙂",
            &FileMeta {
                encoding: Encoding::Utf16Le,
                line_ending: LineEnding::Lf,
            }
        ),
        le
    );
    assert_eq!(
        encode(
            "🙂",
            &FileMeta {
                encoding: Encoding::Utf16Be,
                line_ending: LineEnding::Lf,
            }
        ),
        be
    );
    // Astral and BMP characters mixed, both byte orders.
    let sample = "a🙂𝄞中\u{10FFFF}z";
    for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
        let meta = FileMeta {
            encoding,
            line_ending: LineEnding::Lf,
        };
        let bytes = encode(sample, &meta);
        let (text, decoded) = decode(&bytes);
        assert_eq!(text, sample);
        assert_eq!(decoded, meta);
        assert_eq!(encode(&text, &decoded), bytes);
    }
}

// -- edge cases -----------------------------------------------------------

#[test]
fn empty_files_round_trip() {
    let (text, meta) = decode(b"");
    assert_eq!(text, "");
    assert_eq!(meta, FileMeta::default());
    assert!(encode(&text, &meta).is_empty());
    // A BOM-only file keeps its BOM.
    let (text, meta) = decode(b"\xFF\xFE");
    assert_eq!(text, "");
    assert_eq!(meta.encoding, Encoding::Utf16Le);
    assert_eq!(encode(&text, &meta), b"\xFF\xFE");
}

#[test]
fn a_file_without_a_trailing_newline_round_trips() {
    for bytes in [&b"abc"[..], &b"a\nb"[..], "\u{10FFFF}".as_bytes()] {
        let (text, meta) = decode(bytes);
        assert_eq!(encode(&text, &meta), bytes);
    }
}

#[test]
fn a_crlf_only_file_round_trips() {
    for bytes in [&b"\r\n"[..], &b"\r\n\r\n"[..]] {
        let (text, meta) = decode(bytes);
        assert_eq!(text, "\n".repeat(bytes.len() / 2));
        assert_eq!(meta.line_ending, LineEnding::CrLf);
        assert_eq!(encode(&text, &meta), bytes);
    }
}

#[test]
fn malformed_utf16_falls_back_safely() {
    // Odd byte length: the trailing half unit is dropped.
    let (text, meta) = decode(&[0xFF, 0xFE, b'A', 0x00, b'B']);
    assert_eq!(meta.encoding, Encoding::Utf16Le);
    assert_eq!(text, "A");
    assert_eq!(encode(&text, &meta), [0xFF, 0xFE, b'A', 0x00]);

    // Lone high surrogate: U+FFFD.
    let (text, meta) = decode(&[0xFF, 0xFE, 0x00, 0xD8]);
    assert_eq!(text, "\u{FFFD}");
    assert_eq!(encode(&text, &meta), [0xFF, 0xFE, 0xFD, 0xFF]);

    // Lone low surrogate: U+FFFD.
    let (text, _) = decode(&[0xFF, 0xFE, 0x00, 0xDC]);
    assert_eq!(text, "\u{FFFD}");

    // A high surrogate followed by a non-low unit: both are repaired.
    let (text, _) = decode(&[0xFF, 0xFE, 0x00, 0xD8, b'A', 0x00]);
    assert_eq!(text, "\u{FFFD}A");

    // The same policy in big-endian order.
    let (text, meta) = decode(&[0xFE, 0xFF, 0xD8, 0x00, 0x00, 0x41]);
    assert_eq!(text, "\u{FFFD}A");
    assert_eq!(meta.encoding, Encoding::Utf16Be);
}

// -- line endings ---------------------------------------------------------

#[test]
fn line_endings_are_detected() {
    let cases = [
        ("", LineEnding::Lf),
        ("no break", LineEnding::Lf),
        ("a\nb\n", LineEnding::Lf),
        ("a\r\nb\r\n", LineEnding::CrLf),
        ("a\rb\r", LineEnding::Cr),
        ("a\r\nb\nc\r\n", LineEnding::CrLf),
        // Ties go to the style seen first.
        ("a\nb\r\n", LineEnding::Lf),
        ("a\r\nb\n", LineEnding::CrLf),
        ("a\rb\nc\r\n", LineEnding::Cr),
        // A CRLF counts once, not as CR plus LF.
        ("a\r\nb\r\nc\r\n", LineEnding::CrLf),
        // Tie-break corner: LF(1) is seen first but is not tied; CR and CRLF
        // tie at 2 and CR appears first.
        ("a\nb\rc\r\nd\re\r\n", LineEnding::Cr),
    ];
    for (text, expected) in cases {
        assert_eq!(detect_line_ending(text), expected, "for {text:?}");
    }
}

#[test]
fn line_endings_are_restored_on_save() {
    for style in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
        let original = "one\ntwo\nthree".replace('\n', style.as_str());
        let (text, meta) = decode(original.as_bytes());
        assert_eq!(meta.line_ending, style);
        assert_eq!(text, "one\ntwo\nthree");
        assert_eq!(encode(&text, &meta), original.as_bytes(), "for {style:?}");
    }
}

#[test]
fn mixed_endings_are_normalized_to_the_dominant_style_on_save() {
    let (text, meta) = decode(b"a\r\nb\nc\r\n");
    assert_eq!(text, "a\nb\nc\n", "the buffer is always LF");
    assert_eq!(meta.line_ending, LineEnding::CrLf);
    assert_eq!(
        encode(&text, &meta),
        b"a\r\nb\r\nc\r\n",
        "interior mixed endings are normalized to the dominant style"
    );
}

// -- the 3.8 MB fixture ----------------------------------------------------

#[test]
fn the_3_8_mb_fixture_converted_to_utf16_crlf_round_trips() {
    let source = std::fs::read_to_string(repo_fixture(BIG_FIXTURE)).expect("read fixture");
    assert!(!source.contains('\r'), "the fixture is LF UTF-8");
    let crlf = source.replace('\n', "\r\n");
    let units = crlf.encode_utf16().count();
    for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
        let meta = FileMeta {
            encoding,
            line_ending: LineEnding::CrLf,
        };
        let bytes = encode(&crlf, &meta);
        assert_eq!(bytes.len(), 2 + units * 2, "BOM plus two bytes per unit");
        let (text, decoded) = decode(&bytes);
        assert_eq!(decoded, meta);
        assert_eq!(text, source, "the decoded text is the original LF text");
        assert_eq!(encode(&text, &decoded), bytes, "byte-identical round trip");
    }
}

// -- the shell open/save path ---------------------------------------------

#[test]
fn the_shell_round_trips_a_utf16_crlf_file() {
    let path = scratch("shell-utf16-crlf.md");
    let original = "heading\r\n\r\nhéllo 🙂\r\nno trailing newline";
    let meta = FileMeta {
        encoding: Encoding::Utf16Le,
        line_ending: LineEnding::CrLf,
    };
    std::fs::write(&path, encode(original, &meta)).expect("write fixture");

    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "heading\n\nhéllo 🙂\nno trailing newline");
    assert_eq!(app.file_meta(), meta);
    assert!(!app.is_dirty(), "decoding is not an edit");

    type_text(&mut app, "x");
    assert!(app.is_dirty());
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    let (saved_path, contents) = save(&effects);
    assert_eq!(saved_path, path.as_path());
    assert_eq!(contents, encode(&app.text(), &app.file_meta()).as_slice());
    assert!(
        contents.starts_with(&[0xFF, 0xFE]),
        "the BOM is written back"
    );
    assert!(
        contents.windows(4).any(|unit| unit == b"\r\0\n\0"),
        "the CRLF style is written back (UTF-16 LE units)"
    );

    // The host writes the bytes, then confirms.
    std::fs::write(&path, contents).expect("write saved bytes");
    app.handle(Event::Saved);
    assert!(!app.is_dirty());

    let reopened = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("reopen");
    assert_eq!(reopened.text(), app.text());
    assert_eq!(reopened.file_meta(), meta);
}

#[test]
fn a_crlf_file_is_clean_and_saves_back_unchanged() {
    let path = scratch("shell-crlf-clean.md");
    std::fs::write(&path, b"one\r\ntwo\r\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "one\ntwo\n");
    assert!(
        !app.is_dirty(),
        "the bytes differ from the buffer but the text does not"
    );
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"one\r\ntwo\r\n");
}

#[test]
fn an_edit_and_undo_returns_a_crlf_file_to_clean() {
    let path = scratch("shell-crlf-undo.md");
    std::fs::write(&path, b"abc\r\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    type_text(&mut app, "x");
    assert!(app.is_dirty());
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    assert!(!app.is_dirty(), "dirty compares the decoded text");
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"abc\r\n");
}

#[test]
fn a_utf8_bom_file_keeps_its_bom_on_save() {
    let path = scratch("shell-bom.md");
    std::fs::write(&path, b"\xEF\xBB\xBFtitle\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "title\n");
    assert_eq!(app.file_meta().encoding, Encoding::Utf8Bom);
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"\xEF\xBB\xBFtitle\n");
}

#[test]
fn a_latin1_file_stays_latin1_across_a_save() {
    let path = scratch("shell-latin1.md");
    std::fs::write(&path, b"caf\xE9\r\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "café\n");
    assert_eq!(
        app.file_meta(),
        FileMeta {
            encoding: Encoding::Latin1,
            line_ending: LineEnding::CrLf,
        }
    );
    type_text(&mut app, "!");
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"!caf\xE9\r\n");
}

#[test]
fn a_cr_only_file_is_restored() {
    let path = scratch("shell-cr.md");
    std::fs::write(&path, b"a\rb\r").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "a\nb\n");
    assert_eq!(app.file_meta().line_ending, LineEnding::Cr);
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"a\rb\r");
}

#[test]
fn open_text_normalizes_line_endings_and_remembers_the_style() {
    let path = scratch("embedder-crlf.md");
    let mut app = app(320.0, 120.0);
    app.open_text(path, "a\r\nb\r\n");
    assert_eq!(app.text(), "a\nb\n");
    assert_eq!(app.file_meta().line_ending, LineEnding::CrLf);
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(save(&effects).1, b"a\r\nb\r\n");
}

// -- fix round 1: passthrough, repairs, effective encoding ----------------

/// UTF-16 code units of `text` in the requested byte order, without a BOM.
fn utf16_bytes(text: &str, little_endian: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|unit| {
            if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            }
        })
        .collect()
}

#[test]
fn decode_file_reports_repairs() {
    let repaired = |bytes: &[u8]| decode_file(bytes).repaired;
    assert!(!repaired(b"plain"));
    assert!(!repaired(b"\xEF\xBB\xBFplain"));
    assert!(!repaired(b"\xFF\xFEh\x00i\x00"));
    assert!(!repaired(b"caf\xE9"));
    assert!(
        repaired(&[0xFF, 0xFE, b'A', 0x00, b'B']),
        "odd UTF-16 length"
    );
    assert!(repaired(&[0xFF, 0xFE, 0x00, 0xD8]), "lone surrogate");
    assert!(
        repaired(&[0xEF, 0xBB, 0xBF, 0xFF, 0xFE, 0x41]),
        "invalid UTF-8 after a UTF-8 BOM"
    );
    let decoded = decode_file(&[0xFF, 0xFE, 0x00, 0xD8]);
    assert_eq!(decoded.text, "\u{FFFD}", "the repaired text is displayed");
    assert_eq!(decoded.meta.encoding, Encoding::Utf16Le);
}

#[test]
fn a_leading_bom_character_is_written_as_a_bom() {
    // Inherent ambiguity: a document that starts with U+FEFF is written as
    // EF BB BF and the next open strips it as a BOM (documented).
    let bytes = encode("\u{FEFF}title", &FileMeta::default());
    assert_eq!(bytes, b"\xEF\xBB\xBFtitle");
    assert_eq!(decode(&bytes).0, "title");
}

#[test]
fn bomless_utf16_line_breaks_are_not_rewritten_by_a_clean_save() {
    for little_endian in [true, false] {
        let bytes = utf16_bytes("a\r\nb\r\n", little_endian);
        // Without a BOM the stream reads as UTF-8 text with NULs; CR and LF
        // no longer form CRLF, so the ending is misdetected (documented).
        let (text, meta) = decode(&bytes);
        assert!(text.contains('\0'));
        assert_eq!(meta.line_ending, LineEnding::Cr);

        let path = scratch(&format!("shell-bomless-utf16-{little_endian}.md"));
        std::fs::write(&path, &bytes).expect("write fixture");
        let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
        assert!(!app.is_dirty());
        let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
        assert_eq!(
            save(&effects).1,
            bytes.as_slice(),
            "a clean save writes the original bytes, not the normalized text"
        );
    }
}

#[test]
fn malformed_files_keep_their_bytes_until_an_edit_and_warn_once() {
    let cases: &[(&str, &[u8])] = &[
        ("odd-utf16", &[0xFF, 0xFE, b'A', 0x00, b'B'][..]),
        ("lone-surrogate", &[0xFF, 0xFE, 0x00, 0xD8][..]),
        (
            "utf8-bom-invalid",
            &[0xEF, 0xBB, 0xBF, 0xFF, 0xFE, 0x41][..],
        ),
        // Latin-1 text whose first bytes look like a UTF-16 BOM.
        ("latin1-bom-prefix", &[0xFF, 0xFE, 0x41][..]),
    ];
    for &(name, bytes) in cases {
        let path = scratch(&format!("shell-malformed-{name}.md"));
        std::fs::write(&path, bytes).expect("write fixture");
        let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
        assert!(!app.is_dirty(), "{name}");
        let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
        assert_eq!(
            save(&effects).1,
            bytes,
            "{name}: a clean save keeps the original bytes"
        );
        app.handle(Event::Saved);

        // An edit makes the save write the repaired text - warned once.
        type_text(&mut app, "x");
        let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::ShowWarning(_))),
            "{name}: the first lossy save warns: {effects:?}"
        );
        assert_ne!(save(&effects).1, bytes, "{name}: the repair is written");
        app.handle(Event::Saved);
        let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
        assert!(
            effects
                .iter()
                .all(|effect| !matches!(effect, Effect::ShowWarning(_))),
            "{name}: the warning is shown once: {effects:?}"
        );
    }
}

#[test]
fn mixed_endings_and_binary_content_survive_a_clean_save() {
    let cases: &[(&str, &[u8])] = &[
        ("mixed", &b"a\r\nb\nc\r"[..]),
        ("binary", &b"\x00\nA\rB\x00"[..]),
    ];
    for &(name, bytes) in cases {
        let path = scratch(&format!("shell-clean-{name}.md"));
        std::fs::write(&path, bytes).expect("write fixture");
        let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
        assert!(!app.is_dirty(), "{name}");
        let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
        assert_eq!(
            save(&effects).1,
            bytes,
            "{name}: a plain Ctrl+S does not rewrite an unedited file"
        );
    }
}

#[test]
fn latin1_upgrade_updates_the_meta_and_does_not_flip_back() {
    let path = scratch("shell-latin1-upgrade.md");
    std::fs::write(&path, b"caf\xE9\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.file_meta().encoding, Encoding::Latin1);

    type_text(&mut app, "🙂");
    assert_eq!(
        app.file_meta().encoding,
        Encoding::Utf8,
        "the accessor reports the encoding the next save will use"
    );
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(
        save(&effects).1,
        app.text().as_bytes(),
        "the upgrade writes UTF-8"
    );
    app.handle(Event::Saved);
    assert_eq!(
        app.file_meta().encoding,
        Encoding::Utf8,
        "the written encoding becomes the file's"
    );

    // Undo the emoji: the file stays UTF-8 instead of flipping back.
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert_eq!(
        save(&effects).1,
        app.text().as_bytes(),
        "still UTF-8 after the undo"
    );
}

#[test]
fn save_as_keeps_the_source_encoding() {
    let source = scratch("shell-save-as-source.md");
    let target = scratch("shell-save-as-target.md");
    let meta = FileMeta {
        encoding: Encoding::Utf16Le,
        line_ending: LineEnding::CrLf,
    };
    std::fs::write(&source, encode("a\r\nb\r\n", &meta)).expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &source, 320.0, 120.0).expect("open");
    app.handle(Event::SaveAsRequested);
    let effects = app.handle(Event::SaveAsPath(Some(target.clone())));
    let (path, contents) = save(&effects);
    assert_eq!(path, target.as_path());
    assert_eq!(contents, encode(&app.text(), &meta).as_slice());
}

#[test]
fn event_text_normalizes_line_endings() {
    let mut app = app(320.0, 120.0);
    app.handle(Event::Text("a\r\nb\rc".to_string()));
    assert_eq!(app.text(), "a\nb\nc");

    // A CR committed into a CRLF document must not make a clean save
    // disagree with the file.
    let path = scratch("shell-event-text-cr.md");
    std::fs::write(&path, b"a\r\nb").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    app.handle(Event::Text("\r".to_string()));
    assert_eq!(app.text(), "\na\nb");
    let effects = key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    let contents = save(&effects).1.to_vec();
    std::fs::write(&path, &contents).expect("write saved bytes");
    app.handle(Event::Saved);
    let reopened = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("reopen");
    assert_eq!(reopened.text(), app.text());
}

// -- owned decode / round-trip flag (KU-win-054) --------------------------

/// Raw encoded bytes for `text` WITHOUT normalizing line endings, so tests
/// can feed mixed endings in every supported encoding.
fn raw_in(encoding: Encoding, text: &str) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut bytes = b"\xEF\xBB\xBF".to_vec();
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        Encoding::Utf16Le => {
            let mut bytes = b"\xFF\xFE".to_vec();
            bytes.extend(utf16_bytes(text, true));
            bytes
        }
        Encoding::Utf16Be => {
            let mut bytes = b"\xFE\xFF".to_vec();
            bytes.extend(utf16_bytes(text, false));
            bytes
        }
        Encoding::Latin1 => text
            .chars()
            .map(|ch| u8::try_from(u32::from(ch)).expect("latin1"))
            .collect(),
    }
}

#[test]
fn utf16_matches_the_standard_decoder_at_every_batch_boundary() {
    for pad in 0..=258 {
        for tail in [
            &[0xd83c, 0xdf0a, 0xd800, 0xdc00, 0xdbff, 0xdfff][..],
            &[0xd83c, 0xd83c, 0xdf0a, 0xdf0a],
            &[0xdc00, 0x08, 0xd800],
            &[0xfffd, 0xfeff, 0x0080, 0x007f, 0x0000],
        ] {
            for lead in [b'a' as u16, '한' as u16] {
                let mut units = vec![lead; pad];
                units.extend_from_slice(tail);
                let expected = String::from_utf16_lossy(&units);
                let malformed = String::from_utf16(&units).is_err();
                for le in [false, true] {
                    let encoding = if le {
                        Encoding::Utf16Le
                    } else {
                        Encoding::Utf16Be
                    };
                    let mut bytes = raw_in(encoding, "");
                    for &unit in &units {
                        let pair = if le {
                            unit.to_le_bytes()
                        } else {
                            unit.to_be_bytes()
                        };
                        bytes.extend_from_slice(&pair);
                    }
                    let (decoded, original) = decode_file_owned(bytes.clone());
                    assert_eq!(decoded.text, expected, "{pad} {encoding:?} {tail:?}");
                    assert_eq!(decoded.repaired, malformed);
                    assert_eq!(decoded.meta.encoding, encoding);
                    if malformed {
                        assert_eq!(original, Some(bytes.clone()));
                    } else {
                        assert_eq!(encode(&expected, &decoded.meta), bytes);
                    }
                    bytes.push(17);
                    let (decoded, original) = decode_file_owned(bytes.clone());
                    assert!(decoded.repaired);
                    assert_eq!(decoded.text, expected);
                    assert_eq!(original, Some(bytes));
                }
            }
        }
    }
}

#[test]
fn owned_utf8_reuses_the_file_allocation_for_every_uniform_ending() {
    for encoding in [Encoding::Utf8, Encoding::Utf8Bom] {
        for line_ending in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
            for text in ["\n", "한글\n🙂\n\nend", &"café🦀\n".repeat(4096)] {
                let meta = FileMeta {
                    encoding,
                    line_ending,
                };
                let bytes = encode(text, &meta);
                let allocation = bytes.as_ptr();
                let (decoded, original) = decode_file_owned(bytes);
                assert_eq!(decoded.text, text);
                assert_eq!(decoded.meta, meta);
                assert!(decoded.round_trips && original.is_none());
                assert_eq!(decoded.text.as_ptr(), allocation, "{meta:?}");
            }
        }
    }
}

#[test]
fn mixed_endings_preserve_the_bytes_and_resolve_all_first_seen_ties() {
    let endings = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr];
    for mut key in 0..3usize.pow(7) {
        let mut counts = [0; 3];
        let mut order = Vec::new();
        let mut raw = String::new();
        for _ in 0..7 {
            let index = key % 3;
            key /= 3;
            if counts[index] == 0 {
                order.push(index);
            }
            counts[index] += 1;
            raw.push_str("川🙂");
            raw.push_str(endings[index].as_str());
        }
        let most = counts.into_iter().max().unwrap();
        let preferred = *order.iter().find(|&&i| counts[i] == most).unwrap();
        assert_eq!(detect_line_ending(&raw), endings[preferred]);
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let bytes = raw_in(encoding, &raw);
            let (decoded, original) = decode_file_owned(bytes.clone());
            assert_eq!(decoded, decode_file(&bytes));
            assert_eq!(decoded.text, "川🙂\n".repeat(7));
            assert_eq!(decoded.meta.line_ending, endings[preferred]);
            assert_eq!(decoded.round_trips, most == 7);
            assert_eq!(original, (most < 7).then_some(bytes));
        }
    }
}

#[test]
fn round_trip_flag_matches_encode_and_owned_decode_matches_borrowed() {
    let raw_samples = [
        "",
        "plain",
        "a\nb\n",
        "a\r\nb\r\n",
        "a\rb\r",
        "a\r\nb\n",
        "a\nb\r\n",
        "a\r\r\nb",
        "\r\n\r",
        "line\r\n\rline\n",
        "é中🙂\n",
    ];
    for encoding in [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Latin1,
    ] {
        for sample in raw_samples {
            if encoding == Encoding::Latin1 && sample.chars().any(|ch| u32::from(ch) > 0xFF) {
                continue;
            }
            let bytes = raw_in(encoding, sample);
            let borrowed = decode_file(&bytes);
            let expected = encode(&borrowed.text, &borrowed.meta) == bytes;
            assert_eq!(
                borrowed.round_trips, expected,
                "{encoding:?} {sample:?}: round_trips must equal actual encode comparison"
            );
            let (owned, original) = decode_file_owned(bytes.clone());
            assert_eq!(owned, borrowed, "{encoding:?} {sample:?}");
            assert_eq!(
                original,
                if expected { None } else { Some(bytes.clone()) },
                "{encoding:?} {sample:?}: original bytes kept exactly when not round-tripping"
            );
        }
    }
}

#[test]
fn malformed_inputs_never_round_trip_and_keep_original_bytes() {
    let cases: &[&[u8]] = &[
        &[0xFF, 0xFE, b'A', 0x00, b'B'],       // odd UTF-16 length
        &[0xFF, 0xFE, 0x00, 0xD8],             // lone UTF-16 surrogate
        &[0xEF, 0xBB, 0xBF, 0xFF, 0xFE, 0x41], // invalid UTF-8 after BOM
    ];
    for bytes in cases {
        let decoded = decode_file(bytes);
        assert!(decoded.repaired);
        assert!(!decoded.round_trips, "repaired bytes must not round-trip");
        let (owned, original) = decode_file_owned(bytes.to_vec());
        assert_eq!(owned, decoded);
        assert_eq!(original.as_deref(), Some(*bytes));
    }
}

#[test]
fn encode_generates_round_tripping_files_and_open_skips_original_retention() {
    let samples = ["", "plain", "a\nb\n", "a\r\nb\r\n", "café naïve"];
    for encoding in [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Latin1,
    ] {
        for line_ending in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
            let meta = FileMeta {
                encoding,
                line_ending,
            };
            for sample in samples {
                if !encoding.can_represent(sample) {
                    continue;
                }
                let bytes = encode(sample, &meta);
                let decoded = decode_file(&bytes);
                assert!(
                    decoded.round_trips,
                    "{encoding:?} {line_ending:?} {sample:?} should round-trip"
                );
                let (owned, original) = decode_file_owned(bytes);
                assert_eq!(owned, decoded);
                assert_eq!(original, None);
            }
        }
    }
}

#[test]
fn normalize_line_endings_matches_the_reference_and_is_invariant() {
    for sample in [
        "",
        "plain",
        "a\nb",
        "a\r\nb",
        "a\rb",
        "a\r\r\nb",
        "\r\n\r",
        "é\r\n中\r🙂\r\n",
    ] {
        let reference = sample.replace("\r\n", "\n").replace('\r', "\n");
        let actual = kern_shell::encoding::normalize_line_endings(sample);
        assert_eq!(actual, reference, "sample {sample:?}");
    }
}
