//! Compare the retained map against independent resolution after edits.
//! Reusing a map is safe only if both visible links and hidden ranges agree.

use kern_core::{BlockIndex, DefinitionMap};

fn check(
    index: &mut BlockIndex,
    current: &mut DefinitionMap,
    start: usize,
    end: usize,
    insert: &str,
) -> bool {
    let before = index.text_buffer().to_string();
    index.apply_edit(start..end, insert);
    let fresh = DefinitionMap::from_index(index);
    let oracle = DefinitionMap::from_text(&index.text_buffer().to_string());
    assert_eq!(
        (fresh.fingerprint(), fresh.spans()),
        (oracle.fingerprint(), oracle.spans()),
        "indexed resolution differs from full text after {start}..{end} => {insert:?} in {before:?}, now {:?}\n{fresh:?}\n{oracle:?}",
        index.text_buffer().to_string(),
    );
    let reused = current.rebase_index(index);
    if !reused {
        current.clone_from(&fresh);
    }
    assert_eq!(
        (current.fingerprint(), current.spans(), current.identity()),
        (fresh.fingerprint(), fresh.spans(), fresh.identity()),
        "edit {start}..{end} => {insert:?} in {before:?}, now {:?}\n{current:?}\n{fresh:?}",
        index.text_buffer().to_string()
    );
    reused
}

#[test]
fn complete_untouched_breaks_isolate_unrelated_reference_syntax() {
    for text in [
        "[a]: /url\n\nalpha beta\n\n[a]\n",
        "[a]: /url\n \t\nalpha beta\n\n[a]\n",
        "[a]\n\nalpha beta\n\n[a]\n\n[a]: /url\n",
        "[a]: /url\n\nalpha beta\n\n[b]: /url\n",
    ] {
        for insert in ["[", "]", ":", "#", "\n", "\n\n", "🦋", "  \n[ab]"] {
            let mut index = BlockIndex::interactive(text, false);
            let mut current = index.definitions().clone();
            let at = text.find("beta").unwrap();
            assert!(
                check(&mut index, &mut current, at, at, insert),
                "{text:?} {insert:?}"
            );
        }
    }
}

#[test]
fn structure_multiline_labels_titles_and_partial_blanks() {
    for (text, insert, count) in [
        ("[a]: /url\n  ^ \n[a]\n", "\"title\"", 1),
        ("[a]: /url\n   ^\n[a]\n", "\"title\"", 1),
        ("[a]: /url\n\"a\n  ^\nb\"\n\n[a]\n", "part", 1),
        ("[a\n ^ \nb]: /url\n\n[a b]\n", "word", 1),
        ("^[a\nup\n]: /two\n\nrest\n", "x", 0),
        ("^text\n\n[a]: /url\n\n[a]\n", "```\n", 0),
        ("```\n^\n\n[a]: /url\n\n[a]\n", "```", 1),
        ("[a]^\n\n[b]: /b\n", ": /a", 2),
        ("[a]: /end^\n", "\\", 1),
        ("[multi\nline]: /url^ invalid\n-\n", "\n", 1),
        ("[a]: /first\n\n[a]: /second\n^\n[a]\n", "x", 1),
        ("> [a]: /one\n>  ^\n\n[a]\n", "'more'", 1),
        ("[a]: /two\n\n# title\n\n^[b]: /three\n", "## ", 1),
    ] {
        let at = text.find('^').unwrap();
        let mut index = BlockIndex::interactive(&text.replace('^', ""), false);
        let mut current = index.definitions().clone();
        check(&mut index, &mut current, at, at, insert);
        assert_eq!(current.len(), count, "{text:?}");
        check(
            &mut index,
            &mut current,
            at,
            at + insert.chars().count(),
            "",
        );
    }
}

#[test]
fn generated_edits_match_fresh_resolution() {
    const FRAGMENTS: &[&str] = &[
        "\n",
        "  ",
        "\t",
        "[",
        "]",
        ":",
        "\n\n",
        "[a]: /aa",
        "]:",
        "한",
        "🦋",
        "\"",
        "```\n",
        "\n\n[a]: /target\n",
        "",
        "",
        "# ",
        ">\n",
        "    ",
        "1. ",
        "  't'",
        "---\n",
        "<div>\n",
        "\n>\n",
        "[x\n",
        "\\",
        "a",
        "<u>",
        " /more\n",
    ];
    let mut seed = 0x719923bad321_u64;
    let mut pick = |max| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed as usize) % max
    };
    let mut reused = 0;
    for _ in 0..96 {
        let mut index = BlockIndex::interactive(
            "doc\n\n[a]: /one \n 'a'\n\n - [a]\n\n[ref\ntwo]: /test\n\n[b]: /b\n\n> [q]: /q\n\n```\n[a]\n```\n\n[a]: /dup\n", false);
        let mut current = index.definitions().clone();
        for _ in 0..48 {
            let len = index.text_buffer().len_chars();
            let start = pick(len + 1);
            let end = (start + pick(5)).min(len);
            let insert = FRAGMENTS[pick(FRAGMENTS.len())];
            reused += usize::from(check(&mut index, &mut current, start, end, insert));
        }
    }
    assert!(reused > 500, "expected a mix of reused and rebuilt maps");
}
