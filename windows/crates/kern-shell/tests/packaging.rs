//! Structural checks for the Windows packaging inputs, runnable on any host:
//! the application manifest template, the generated `.ico`, the version
//! resource, the resource-compiler gating in `build.rs`, and the packaging
//! script/CI wiring.
//!
//! These do not need Windows. The parts that do (does the embedded manifest
//! actually take effect, does Explorer show the icon) are listed in the unit
//! report as bring-up checks.
//!
//! The checks are written against parsed structure, not substrings of the raw
//! files: comments are stripped before resource assertions, the manifest is
//! parsed with namespaces, and every icon entry is decoded.

#[path = "../build_support/resource.rs"]
mod resource;
#[path = "../build_support/version.rs"]
mod version;

use std::fs;
use std::path::PathBuf;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const ASM_V1: &str = "urn:schemas-microsoft-com:asm.v1";
const ASM_V3: &str = "urn:schemas-microsoft-com:asm.v3";
const SMI_2005: &str = "http://schemas.microsoft.com/SMI/2005/WindowsSettings";
const SMI_2016: &str = "http://schemas.microsoft.com/SMI/2016/WindowsSettings";

/// The largest ICO entry stored as a DIB; larger entries are PNG.
/// Mirrors `PNG_MAX_SIZE` in `windows/scripts/gen-icon.py`.
const PNG_MAX_SIZE: usize = 128;

fn windows_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_path(relative: &str) -> PathBuf {
    windows_dir().join("..").join(relative)
}

fn read(relative: &str) -> String {
    let path = windows_dir().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn read_bytes(relative: &str) -> Vec<u8> {
    let path = windows_dir().join(relative);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

// --- manifest -------------------------------------------------------------

fn rendered_manifest() -> String {
    let template = read("AppManifest.xml");
    version::render_manifest(&template, env!("CARGO_PKG_VERSION"))
        .unwrap_or_else(|error| panic!("render AppManifest.xml: {error}"))
}

fn parse_manifest(manifest: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse(manifest).expect("AppManifest.xml does not parse")
}

fn only_element<'a>(doc: &'a roxmltree::Document<'a>, local: &str) -> roxmltree::Node<'a, 'a> {
    let matches: Vec<_> = doc
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == local)
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one <{local}>, found {}",
        matches.len()
    );
    matches[0]
}

#[test]
fn manifest_template_is_versioned_by_the_build() {
    let template = read("AppManifest.xml");
    assert_eq!(
        template.matches("@KERN_VERSION@").count(),
        1,
        "AppManifest.xml must contain exactly one version placeholder"
    );
    // The template itself is well-formed XML: the placeholder is a legal
    // attribute value.
    roxmltree::Document::parse(&template).expect("the manifest template is well-formed");
    let rendered = rendered_manifest();
    assert!(!rendered.contains("@KERN_VERSION@"));
}

#[test]
fn manifest_declares_exact_namespaced_settings() {
    let manifest = rendered_manifest();
    let doc = parse_manifest(&manifest);
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "assembly");
    assert_eq!(root.tag_name().namespace(), Some(ASM_V1));

    let check = |local: &str, namespace: &str, text: &str| {
        let node = only_element(&doc, local);
        assert_eq!(
            node.tag_name().namespace(),
            Some(namespace),
            "<{local}> must be in {namespace}"
        );
        assert_eq!(node.text(), Some(text), "<{local}> text");
    };
    // A wrong xmlns makes Windows ignore the setting entirely, so the
    // namespace is asserted, not just the element name.
    check("dpiAwareness", SMI_2016, "PerMonitorV2");
    check("dpiAware", SMI_2005, "true/pm");
    check("longPathAware", SMI_2016, "true");
    assert_eq!(
        only_element(&doc, "windowsSettings").tag_name().namespace(),
        Some(ASM_V3)
    );
}

#[test]
fn manifest_declares_as_invoker_trust() {
    let manifest = rendered_manifest();
    let doc = parse_manifest(&manifest);
    let trust = only_element(&doc, "trustInfo");
    assert_eq!(trust.tag_name().namespace(), Some(ASM_V3));
    let level = only_element(&doc, "requestedExecutionLevel");
    assert_eq!(level.tag_name().namespace(), Some(ASM_V3));
    assert_eq!(level.attribute("level"), Some("asInvoker"));
    assert_eq!(level.attribute("uiAccess"), Some("false"));
}

#[test]
fn manifest_identity_and_compatibility_are_exact() {
    let manifest = rendered_manifest();
    let doc = parse_manifest(&manifest);
    let identities: Vec<_> = doc
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "assemblyIdentity")
        .collect();
    assert_eq!(identities.len(), 2, "app identity plus the dependency");
    let app = identities
        .iter()
        .find(|node| node.attribute("name") == Some("Kern"))
        .expect("application assemblyIdentity");
    let dotted = version::ResourceVersion::parse(env!("CARGO_PKG_VERSION"))
        .expect("numeric crate version")
        .dotted();
    assert_eq!(app.attribute("version"), Some(dotted.as_str()));
    assert_eq!(app.attribute("type"), Some("win32"));
    assert_eq!(app.attribute("processorArchitecture"), Some("*"));

    // The full Common Controls identity: a wrong token can fail process
    // startup with an activation-context error, not just look different.
    let common = identities
        .iter()
        .find(|node| node.attribute("name") == Some("Microsoft.Windows.Common-Controls"))
        .expect("Common Controls dependency");
    assert_eq!(common.attribute("type"), Some("win32"));
    assert_eq!(common.attribute("version"), Some("6.0.0.0"));
    assert_eq!(common.attribute("processorArchitecture"), Some("*"));
    assert_eq!(common.attribute("publicKeyToken"), Some("6595b64144ccf1df"));
    assert_eq!(common.attribute("language"), Some("*"));

    let mut guids: Vec<&str> = doc
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "supportedOS")
        .map(|node| node.attribute("Id").expect("supportedOS Id"))
        .collect();
    guids.sort_unstable();
    assert_eq!(
        guids,
        [
            "{1f676c76-80e1-4239-95bb-83d0f6d0da78}", // Windows 8.1
            "{35138b9a-5d96-4fbd-8e2d-a2440225f93a}", // Windows 7
            "{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}", // Windows 8
            "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}", // Windows 10/11
        ]
    );
}

// --- icon ------------------------------------------------------------------

#[test]
fn ico_entries_decode_to_their_declared_sizes() {
    let ico = read_bytes("assets/kern.ico");
    assert!(ico.len() > 6, "kern.ico is too short");
    assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0, "ICONDIR reserved");
    assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1, "ICONDIR type");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert!(count >= 4, "expected at least 16/32/48/256, got {count}");

    let entries_end = 6 + 16 * count;
    assert!(ico.len() > entries_end, "no image data");
    let mut sizes = Vec::new();
    let mut expected_offset = entries_end;
    for index in 0..count {
        let entry = &ico[6 + 16 * index..6 + 16 * (index + 1)];
        let width = if entry[0] == 0 {
            256
        } else {
            usize::from(entry[0])
        };
        let height = if entry[1] == 0 {
            256
        } else {
            usize::from(entry[1])
        };
        assert_eq!(width, height, "entry {index} is not square");
        assert_eq!(entry[2], 0, "entry {index} color count");
        assert_eq!(entry[3], 0, "entry {index} reserved");
        let planes = u16::from_le_bytes([entry[4], entry[5]]);
        let bits = u16::from_le_bytes([entry[6], entry[7]]);
        assert_eq!(planes, 1, "entry {index} planes");
        assert_eq!(bits, 32, "entry {index} bit count");
        let length = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        assert_eq!(
            offset, expected_offset,
            "entry {index} offset is not contiguous"
        );
        assert!(
            offset + length <= ico.len(),
            "entry {index} overruns the file"
        );
        expected_offset += length;

        let payload = &ico[offset..offset + length];
        let decoded = if payload.starts_with(PNG_SIGNATURE) {
            assert!(
                width > PNG_MAX_SIZE,
                "entry {index}: {width}px PNG entries are not read by classic GDI icon APIs"
            );
            check_png(payload, index)
        } else {
            assert!(
                width <= PNG_MAX_SIZE,
                "entry {index}: {width}px entries must be PNG"
            );
            check_dib(payload, index)
        };
        assert_eq!(
            decoded,
            (width, height),
            "entry {index}: directory says {width}x{height}, payload says {decoded:?}"
        );
        sizes.push(width);
    }
    assert_eq!(
        expected_offset,
        ico.len(),
        "trailing bytes after the last image"
    );
    assert_eq!(sizes, [16, 32, 48, 64, 128, 256], "entries ascending");
}

/// Validates one embedded PNG: chunk lengths, CRCs, IHDR fields, IDAT
/// inflation and IEND, and returns the IHDR dimensions.
fn check_png(png: &[u8], entry: usize) -> (usize, usize) {
    let mut position = PNG_SIGNATURE.len();
    let mut ihdr = None;
    let mut idat = Vec::new();
    let mut saw_iend = false;
    while position < png.len() {
        assert!(position + 12 <= png.len(), "entry {entry}: truncated chunk");
        let length = u32::from_be_bytes(png[position..position + 4].try_into().unwrap()) as usize;
        let kind = &png[position + 4..position + 8];
        let body_end = position + 8 + length;
        assert!(
            body_end + 4 <= png.len(),
            "entry {entry}: {:?} chunk overruns",
            String::from_utf8_lossy(kind)
        );
        let crc = u32::from_be_bytes(png[body_end..body_end + 4].try_into().unwrap());
        assert_eq!(
            crc,
            crc32(&png[position + 4..body_end]),
            "entry {entry}: bad CRC for {}",
            String::from_utf8_lossy(kind)
        );
        let body = &png[position + 8..body_end];
        match kind {
            b"IHDR" => {
                assert!(ihdr.is_none(), "entry {entry}: IHDR is not first");
                assert_eq!(length, 13);
                ihdr = Some(body);
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => {
                assert_eq!(length, 0);
                saw_iend = true;
            }
            _ => {}
        }
        position = body_end + 4;
        if saw_iend {
            break;
        }
    }
    assert_eq!(position, png.len(), "entry {entry}: bytes after IEND");

    let ihdr = ihdr.expect("no IHDR");
    let width = u32::from_be_bytes(ihdr[0..4].try_into().unwrap()) as usize;
    let height = u32::from_be_bytes(ihdr[4..8].try_into().unwrap()) as usize;
    let depth = ihdr[8];
    let color = ihdr[9];
    let interlace = ihdr[12];
    assert_eq!(depth, 8, "entry {entry}: bit depth");
    assert_eq!(color, 6, "entry {entry}: colour type (RGBA)");
    assert_eq!(interlace, 0, "entry {entry}: interlace");

    // Inflate the real pixel stream: a corrupt IDAT passes every structural
    // check above, which is exactly the bug this assertion catches.
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat)
        .unwrap_or_else(|error| panic!("entry {entry}: IDAT does not inflate: {error:?}"));
    let stride = 1 + width * 4;
    assert_eq!(
        raw.len(),
        height * stride,
        "entry {entry}: inflated {width}x{height} RGBA to {} bytes",
        raw.len()
    );
    for row in 0..height {
        let filter = raw[row * stride];
        assert!(filter <= 4, "entry {entry}: row {row} filter {filter}");
    }
    (width, height)
}

/// Validates one 32-bit icon DIB and returns its dimensions.
fn check_dib(dib: &[u8], entry: usize) -> (usize, usize) {
    assert!(dib.len() >= 40, "entry {entry}: truncated BITMAPINFOHEADER");
    let header_size = u32::from_le_bytes(dib[0..4].try_into().unwrap());
    assert_eq!(header_size, 40, "entry {entry}: biSize");
    let width = i32::from_le_bytes(dib[4..8].try_into().unwrap());
    let height = i32::from_le_bytes(dib[8..12].try_into().unwrap());
    let planes = u16::from_le_bytes(dib[12..14].try_into().unwrap());
    let bits = u16::from_le_bytes(dib[14..16].try_into().unwrap());
    let compression = u32::from_le_bytes(dib[16..20].try_into().unwrap());
    let image_size = u32::from_le_bytes(dib[20..24].try_into().unwrap()) as usize;
    assert!(width > 0, "entry {entry}: biWidth {width}");
    assert_eq!(height, width * 2, "entry {entry}: biHeight is XOR + AND");
    assert_eq!(planes, 1, "entry {entry}: biPlanes");
    assert_eq!(bits, 32, "entry {entry}: biBitCount");
    assert_eq!(
        compression, 0,
        "entry {entry}: biCompression must be BI_RGB"
    );

    let width = width as usize;
    let xor_len = width * width * 4;
    let and_len = width.div_ceil(32) * 4 * width;
    assert_eq!(image_size, xor_len + and_len, "entry {entry}: biSizeImage");
    assert_eq!(
        dib.len(),
        40 + xor_len + and_len,
        "entry {entry}: payload is header + XOR + AND"
    );
    (width, width)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

// --- version resource ------------------------------------------------------

/// Removes `//` and `/* */` comments, leaving quoted strings untouched.
fn strip_rc_comments(rc: &str) -> String {
    let mut out = String::new();
    let mut chars = rc.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '/' && chars.peek() == Some(&'/') {
            while let Some(&next) = chars.peek() {
                if next == '\n' {
                    break;
                }
                chars.next();
            }
        } else if character == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(next) = chars.next() {
                if next == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else if character == '"' {
            out.push(character);
            while let Some(next) = chars.next() {
                out.push(next);
                if next == '\\' {
                    if let Some(escaped) = chars.next() {
                        out.push(escaped);
                    }
                } else if next == '"' {
                    break;
                }
            }
        } else {
            out.push(character);
        }
    }
    out
}

fn active_rc() -> String {
    strip_rc_comments(&read("kern.rc"))
}

#[test]
fn rc_comment_stripping_keeps_quoted_paths() {
    let stripped =
        strip_rc_comments("// gone\nA ICON \"dir//icon.ico\" // gone\n/* block\ncomment */ B 1\n");
    assert!(stripped.contains("A ICON \"dir//icon.ico\""), "{stripped}");
    assert!(!stripped.contains("gone"), "{stripped}");
    assert!(!stripped.contains("comment"), "{stripped}");
    assert!(stripped.contains("B 1"), "{stripped}");
}

#[test]
fn rc_directives_are_active_and_versioned_from_the_header() {
    let rc = active_rc();
    assert!(rc.contains("#include \"kern-version.h\""), "{rc}");
    assert!(rc.contains("#define RT_MANIFEST 24"), "{rc}");
    assert!(rc.contains("IDI_KERN ICON \"assets/kern.ico\""), "{rc}");
    assert!(rc.contains("1 RT_MANIFEST \"KernApp.manifest\""), "{rc}");
    assert!(rc.contains("FILEVERSION KERN_VERSION_COMMA"), "{rc}");
    assert!(rc.contains("PRODUCTVERSION KERN_VERSION_COMMA"), "{rc}");
    assert!(
        rc.contains("VALUE \"FileVersion\", KERN_VERSION_STRING"),
        "{rc}"
    );
    assert!(
        rc.contains("VALUE \"ProductVersion\", KERN_VERSION_STRING"),
        "{rc}"
    );
    assert!(rc.contains("VALUE \"ProductName\", \"Kern\""), "{rc}");
    assert!(
        rc.contains("VALUE \"OriginalFilename\", \"kern-shell.exe\""),
        "{rc}"
    );

    // No version literal may reappear: the generated header is the only
    // source, so a stale number cannot hide here.
    let numeric = version::ResourceVersion::parse(env!("CARGO_PKG_VERSION"))
        .expect("numeric crate version")
        .comma();
    assert!(
        !rc.contains(&numeric),
        "kern.rc must not hard-code the version {numeric}"
    );
}

#[test]
fn rc_version_info_structure_is_consistent() {
    let rc = active_rc();
    assert_eq!(rc.matches("VERSIONINFO").count(), 1, "{rc}");
    let begins = rc.matches("BEGIN").count();
    let ends = rc.matches("END").count();
    assert_eq!(begins, ends, "unbalanced BEGIN/END: {begins} vs {ends}");
    assert!(begins >= 4, "VERSIONINFO needs its block pairs: {begins}");
    assert!(rc.contains("BLOCK \"StringFileInfo\""), "{rc}");
    assert!(rc.contains("BLOCK \"VarFileInfo\""), "{rc}");
    assert!(rc.contains("BLOCK \"040904b0\""), "{rc}");
    assert!(rc.contains("VALUE \"Translation\", 0x409, 1200"), "{rc}");
    // The string block key is the language/codepage of the Translation value:
    // 0x409 -> 0409, 1200 -> 04b0.
    assert!(rc.contains("040904b0"), "{rc}");
}

#[test]
fn version_header_single_sources_the_crate_version() {
    let header = version::version_header(env!("CARGO_PKG_VERSION")).expect("numeric version");
    let parsed = version::ResourceVersion::parse(env!("CARGO_PKG_VERSION")).expect("numeric");
    assert!(header.contains(&format!("#define KERN_VERSION_COMMA {}", parsed.comma())));
    assert!(header.contains(&format!(
        "#define KERN_VERSION_STRING \"{}\"",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(header.contains(&format!(
        "#define KERN_VERSION_DOTTED \"{}\"",
        parsed.dotted()
    )));
}

// --- gating ----------------------------------------------------------------

#[test]
fn build_script_gates_resources_and_degrades_to_a_warning() {
    let build = read("crates/kern-shell/build.rs");
    assert!(
        build.contains("CARGO_CFG_TARGET_OS"),
        "resources must be gated on the target OS"
    );
    assert!(build.contains("ResourceCompiler::for_target_env"));
    assert!(
        build.contains("cargo:warning="),
        "a missing resource compiler must warn, not fail"
    );
    assert!(
        build.contains("missing_warning(&target)"),
        "the warning must name the target"
    );
    assert!(
        build.contains("rustc-link-arg-bins"),
        "the resource object must reach the linker"
    );
    assert!(
        !build.contains("process::exit"),
        "a missing resource compiler must not exit the build"
    );
}

#[test]
fn build_script_watches_every_resource_input_and_override() {
    let build = read("crates/kern-shell/build.rs");
    for watched in [
        "kern.rc",
        "AppManifest.xml",
        "assets/kern.ico",
        "build_support/resource.rs",
        "build_support/version.rs",
    ] {
        assert!(build.contains(watched), "build.rs must watch {watched}");
    }
    for changed in ["RC", "WINDRES", "WindowsSdkDir", "WindowsSDKVersion"] {
        assert!(
            build.contains(&format!("cargo:rerun-if-env-changed={changed}")),
            "build.rs must rerun when {changed} changes"
        );
    }
}

#[test]
fn the_window_class_loads_the_same_icon_id_as_the_resource() {
    let rc = active_rc();
    let id = rc
        .lines()
        .find_map(|line| line.trim().strip_prefix("#define IDI_KERN "))
        .expect("IDI_KERN in kern.rc");
    let win32 = read("crates/kern-shell/src/win32.rs");
    assert!(
        win32.contains(&format!("const IDI_KERN: usize = {id};")),
        "win32.rs must use the kern.rc icon id {id}"
    );
    let frame = read("crates/kern-shell/src/win32/frame.rs");
    assert!(
        frame.contains("let icon = LoadIconW(instance, IDI_KERN as *const u16)"),
        "the window class must load the embedded icon"
    );
    assert!(
        frame
            .split_once("let outer = WNDCLASSW {")
            .and_then(|(_, class)| class.split_once("};"))
            .is_some_and(|(outer, _)| outer.contains("hIcon: icon,")),
        "the top-level frame must use the embedded icon"
    );
}

// --- packaging wiring ------------------------------------------------------

#[test]
fn packaging_script_verifies_the_version_resource() {
    let script = read("scripts/package-windows.ps1");
    assert!(script.contains("$versionInfo = (Get-Item -LiteralPath $exe).VersionInfo"));
    assert!(script.contains("$versionInfo.ProductName -ne 'Kern'"));
    assert!(script.contains("$versionInfo.FileVersion"));
    assert!(script.contains("$versionInfo.ProductVersion"));
    assert!(
        script.contains("throw"),
        "a missing resource must fail the package step"
    );
}

#[test]
fn package_requires_current_window_resources_before_staging() {
    let script = read("scripts/package-windows.ps1");
    let checks = script.split_once("$stageDir = ").unwrap().0;
    let rc = active_rc();
    assert!(checks.contains("[KernResources]::FindResourceW"));
    for resource in ["id=101; kind=14", "id=1; kind=24", "id=210; kind=5"] {
        assert!(checks.contains(resource));
    }
    assert!(rc.contains("210 DIALOGEX"));
    assert!(read("crates/kern-shell/src/win32/links.rs").contains("210usize as *const u16"));
    for id in ["2101", "2102", "2103"] {
        assert!(rc.contains(id));
    }
}

#[test]
fn x64_package_checks_the_machine_and_visual_cpp_runtime_before_staging() {
    let config = read(".cargo/config.toml");
    assert!(config.contains("[target.x86_64-pc-windows-msvc]"));
    assert!(config.contains("target-feature=+crt-static"));
    let script = read("scripts/package-windows.ps1");
    let before_stage = script.split_once("$stageDir = ").unwrap().0;
    assert!(before_stage.contains("[IO.File]::ReadAllBytes($exe)"));
    assert!(before_stage.contains("x64 = 0x8664"));
    assert!(before_stage.contains("$machine -ne $machines[$arch]"));
    assert!(before_stage.contains("VCRUNTIME|MSVCP|CONCRT"));
    assert!(before_stage.contains("throw \"Unexpected Visual C++ runtime"));

    #[cfg(all(target_arch = "x86_64", target_env = "msvc"))]
    {
        let image = fs::read(env!("CARGO_BIN_EXE_kern-shell")).unwrap();
        assert!(
            !image
                .split(|&byte| byte == 0)
                .any(|s| s.eq_ignore_ascii_case(b"VCRUNTIME140.dll")),
            "the packaged executable must run without a separate Visual C++ redistributable"
        );
    }
}

#[test]
fn packaging_script_honours_configuration_and_cleans_its_stage() {
    let script = read("scripts/package-windows.ps1");
    assert!(script.contains("[ValidateSet('release', 'debug')]"));
    assert!(script.contains("--profile $profile"));
    assert!(script.contains("$metadata.target_directory"));
    assert!(script.contains("$Configuration\\kern-shell.exe"));
    // The one destructive line is guarded to target\package.
    assert!(script.contains("refusing to clean"));
    assert!(script.contains("Remove-Item -LiteralPath $stageFull -Recurse -Force"));
    assert!(script.contains("Kern-$version-windows-$arch"));
    assert!(script.contains("Get-FileHash"));
    assert!(script.contains("Compress-Archive"));
    assert!(script.contains("artifact: $zip"));
    assert!(script.contains("USAGE.md"));
    // One JSON document, not one line assumed.
    assert!(script.contains("| Out-String"));
}

#[test]
fn packaging_script_stages_the_windows_docs_and_license() {
    let script = read("scripts/package-windows.ps1");
    // The tracked Windows docs are the source, never the macOS README and
    // never an inline heredoc.
    assert!(script.contains("Join-Path $windowsDir 'README.windows.md'"));
    assert!(script.contains("Join-Path $windowsDir 'USAGE.md'"));
    // The exact quoted name: a second staging line anywhere would still trip
    // this, while "README.windows.md" does not.
    assert!(
        !script.contains("'README.md'"),
        "the repository's macOS README must not be packaged"
    );
    assert!(
        !script.contains("Kern - Windows portable build"),
        "inline USAGE text is back"
    );
    assert!(!script.contains("Without a path Kern asks for a file to open"));
    // Staged under their own names, next to the licence.
    assert!(script.contains("Join-Path $stageFull 'README.windows.md'"));
    assert!(script.contains("Join-Path $stageFull 'USAGE.md'"));
    assert!(script.contains("Join-Path $stageFull 'LICENSE'"));
    // The docs the script copies exist.
    for doc in [
        "README.windows.md",
        "USAGE.md",
        "LIMITATIONS.md",
        "THIRD-PARTY-NOTICES.txt",
    ] {
        assert!(windows_dir().join(doc).is_file(), "{doc} is missing");
    }
}

#[test]
fn portable_package_verifies_the_final_entries_before_emitting_the_checksum() {
    let script = read("scripts/package-windows.ps1");
    let compress = script.find("Compress-Archive -LiteralPath").unwrap();
    let verify = script
        .find("[IO.Compression.ZipFile]::OpenRead($zip)")
        .unwrap();
    let checksum = script
        .find("Set-Content -LiteralPath \"$zip.sha256\"")
        .unwrap();
    assert!(compress < verify && verify < checksum);
    let verification = &script[verify..checksum];
    assert!(verification
        .contains("@($exe, $license, $readme, $usage, $limitations, $notices, $runtime)"));
    assert!(verification.contains("$matchesInZip.Count -ne 1"));
    assert!(verification.contains("Get-FileHash -Algorithm SHA256 -InputStream"));
    assert!(verification.contains("Get-FileHash -Algorithm SHA256 -LiteralPath $file"));
    assert!(
        read("scripts/test-installer-windows.ps1").contains("Get-FileHash -LiteralPath $source")
    );
}

#[test]
fn ci_checks_the_icon_and_uploads_the_package() {
    let path = repo_path(".github/workflows/windows.yml");
    let workflow = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    assert!(workflow.contains("python scripts/gen-icon.py --check"));
    assert!(workflow.contains("python scripts/gen-notices.py --check"));
    assert!(workflow.contains("package-windows.ps1"));
    assert!(workflow.contains("upload-artifact"));
    assert!(workflow.contains("windows/target/package/*.zip"));
    assert!(workflow.contains("windows/target/package/*-setup.exe"));
    assert!(workflow.contains("test-install-windows.ps1"));
    assert!(workflow.contains("test-installer-windows.ps1"));
    assert!(!workflow.contains("--exclude kern-bench"));
    assert!(workflow.contains("windows/target/package/*.sha256"));
    assert!(workflow.contains("if-no-files-found: error"));
    // The package step must run after the release build it packages.
    let release = workflow.find("Release build").expect("release build step");
    let package = workflow.find("package-windows.ps1").expect("package step");
    assert!(release < package, "package before release build");
}

#[test]
fn installer_and_zip_ship_the_same_version_and_scope() {
    let package = read("scripts/package-windows.ps1");
    let installer = read("packaging/kern.iss");
    assert!(installer.contains(r#"GetStringFileInfo(KernBinary, "ProductVersion")"#));
    assert!(installer.contains("Source: \"{#KernBinary}\""));
    assert!(package.contains("/DKernBinary=$exe"));
    assert!(package.contains("$installer.sha256"));
    assert!(!installer.contains("[UninstallDelete]"));
    assert!(!installer.contains(".swarm"));
    assert!(installer.contains("PrivilegesRequired=lowest"));
    assert!(installer.contains("SupportedTypes"));
    assert!(!installer.contains("Root: HKLM"));
    for name in [
        "README.windows.md",
        "USAGE.md",
        "LIMITATIONS.md",
        "LICENSE",
        "THIRD-PARTY-NOTICES.txt",
        "COPYRIGHT-library.html",
    ] {
        assert!(package.contains(&format!("Join-Path $stageFull '{name}'")));
        assert!(installer.contains(name));
        assert!(read("scripts/install-windows.ps1").contains(name));
        assert!(read("scripts/uninstall-windows.ps1").contains(name));
    }
}
