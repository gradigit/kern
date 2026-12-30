//! Compare visible pages with lexing the body in one pass, including
//! first visiting the end, returning backwards and editing an opener.
use super::*;

fn verify(index: &BlockIndex, cache: &mut Highlight, lang: Language) {
    cache.begin(0, index);
    let doc = index
        .text_buffer()
        .slice(0..index.text_buffer().len_chars());
    let start = doc.find('\n').unwrap() + 1;
    let end = doc.rfind("~~~").unwrap();
    let mut expected = vec![Style::Widget; doc.len()];
    lexer::scan(
        lang,
        &doc[start..end],
        Mode::Plain,
        |r, role| {
            expected[start + r.start..start + r.end].fill(Style::Syntax(role));
        },
        true,
    );
    let pages = index.logical_blocks(0);
    assert!(pages.len() > 8);
    for n in pages.clone().rev().chain(pages) {
        let range = index.block_byte_range(n).unwrap();
        let source = &doc[range.clone()];
        cache.for_fragment(index, n, range.start, source);
        let mut cell = 0;
        while cell < source.len() {
            let (style, next) = cache.span(cell, source.len(), Style::Widget);
            assert!(next > cell && source.is_char_boundary(next));
            let target = range.start + cell..range.start + next;
            assert!(
                expected[target.clone()].iter().all(|&s| s == style),
                "{lang:?} page {n} {:?} {style:?} expected {:?}",
                target,
                expected[target.start]
            );
            cell = next;
        }
    }
    assert!(cache.pages.len() <= MAX_PAGES);
}

#[test]
fn all_multiline_delimiters_match_the_one_pass_scanner_on_a_cold_jump() {
    for (tag, open, close) in [
        ("rust", "/*", "*/"),
        ("swift", "/*", "*/"),
        ("htm", "<!--", "-->"),
        ("hs", "{-", "-}"),
        ("ocaml", "(*", "*)"),
        ("ps1", "<#", "#>"),
        ("lua", "--[[", "]]"),
        ("js", "`", "`"),
        ("py", "'''", "'''"),
        ("gql", "\"\"\"", "\"\"\""),
        ("other", "`", "`"),
        ("ts", "\"line\\", "\""),
    ] {
        let lang = Language::named(tag).unwrap();
        let text = format!(
            "~~~{tag} flags\n{}{open}\n{}{close}\n{}~~~\n",
            "name = 1\n".repeat(283),
            "let 한글 = 111\n".repeat(4520),
            "name = 2\n".repeat(315)
        );
        let mut index = BlockIndex::interactive(&text, false);
        let mut cache = Highlight::default();
        verify(&index, &mut cache, lang);
        let offset = text.find(open).unwrap();
        index.apply_edit(offset..offset + open.len(), "x");
        verify(&index, &mut cache, lang);
        index.apply_edit(offset..offset + 1, open);
        verify(&index, &mut cache, lang);
    }
}

#[test]
fn cursor_can_seek_into_a_cached_span_after_other_rows_and_document_replacement() {
    let mut cache = Highlight::default();
    for (gen, tag, mark) in [(10, "rust", true), (11, "py", false)] {
        let text = format!("~~~{tag}\nlet x = 22; // here\n~~~");
        let index = BlockIndex::interactive(&text, false);
        cache.begin(gen, &index);
        cache.for_fragment(&index, 0, 0, &text);
        for (needle, role) in [
            ("here", Role::Marker),
            ("let", Role::Link),
            ("2", Role::Math),
            ("here", Role::Marker),
        ] {
            let offset = text.find(needle).unwrap();
            let (style, end) = cache.span(offset, text.len(), Style::Widget);
            assert!(end > offset);
            assert_eq!(style == Style::Syntax(role), mark || needle == "2");
        }
    }
}
