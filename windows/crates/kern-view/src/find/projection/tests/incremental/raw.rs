use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

fn refresh(state: &mut EditorState<Document>, last: &SearchDocument) -> SearchDocument {
    state
        .search_snapshot()
        .project_reusing(Some(last), || false)
        .unwrap()
}

fn reused(a: &SearchDocument, b: &SearchDocument) -> usize {
    a.raw
        .0
        .iter()
        .filter(|x| {
            b.raw
                .0
                .iter()
                .any(|y| Arc::ptr_eq(&x.last_query, &y.last_query))
        })
        .count()
}

#[test]
fn deleting_boundary_crlf_can_join_hits_and_undo_must_remove_them() {
    let row = format!("aa{}cafe\u{301}\r\n", "가🖤z".repeat(60));
    let mut state = editor(&row.repeat(990));
    state.set_source_mode(true);
    let mut doc = state.search_snapshot().project(|| false).unwrap();
    assert!(doc.raw.0.len() >= 6);
    let term = "caféaa";
    assert_eq!(
        doc.search_background(term, || false).unwrap().match_count(),
        0
    );
    let at = doc.raw.0[3].range.start;
    state.set_selection_ends(Caret::before(at - 2), Caret::before(at));
    for (cmd, count) in [
        (Command::DeleteSelection, 1),
        (Command::Undo, 0),
        (Command::Redo, 1),
    ] {
        state.apply(cmd);
        let next = refresh(&mut state, &doc);
        assert!(reused(&doc, &next) >= 3);
        assert_eq!(
            next.search_background(term, || false)
                .unwrap()
                .match_count(),
            count
        );
        check(&state, &next, &[term, "cafe\r\naa", "🖤z", "z가", "aa"]);
        doc = next;
    }
}

#[test]
fn raw_pages_rebase_after_multibyte_bursts_and_invalidate_on_switch() {
    let text = format!(
        "{}CHAPTER\n\n{}tailé",
        "**hello** [x](test) Z\n\n".repeat(8700),
        "한글 🙂 end\n".repeat(14000)
    );
    let mut state = editor(&text);
    state.set_source_mode(true);
    let mut doc = state.search_snapshot().project(|| false).unwrap();
    for (at, value) in [
        (text.find("CHAPTER").unwrap(), "Café\u{301}"),
        (0, "[ref]: /hello\n\n"),
        (usize::MAX, "nd\nEND"),
    ] {
        let pos = at.min(doc.source.len_bytes());
        let query = "end";
        let _ = doc.search(query, || false).unwrap();
        insert(&mut state, pos, value);
        let next = refresh(&mut state, &doc);
        assert!(reused(&doc, &next) >= 3);
        check(
            &state,
            &next,
            &["END", "tailend", "hello", "[x]", "é", "end\n한"],
        );
        doc = next;
    }
    state.set_source_mode(false);
    let next = refresh(&mut state, &doc);
    assert_eq!(reused(&doc, &next), 0);
    assert!(next.visible.is_some());
    check(&state, &next, &["**hello**", "hello", "[x]", "end"]);
}

#[test]
fn unchanged_plain_text_needs_only_the_edited_blocks_until_syntax_appears() {
    let row = format!("plain {} café\n\n", "중간".repeat(45));
    let mut state = editor(&row.repeat(1500));
    let doc = state.search_snapshot().project(|| false).unwrap();
    assert!(doc.visible.is_none());
    assert!(doc.raw.0.len() >= 5);
    let at = row.len() * 620;
    insert(&mut state, at, "More ");
    let visits = AtomicUsize::new(0);
    let next = state
        .search_snapshot()
        .project_reusing(Some(&doc), || {
            visits.fetch_add(1, Relaxed);
            false
        })
        .unwrap();
    assert!(visits.load(Relaxed) < 200);
    assert!(reused(&doc, &next) >= 3);
    check(&state, &next, &["plain", "more", "cafe"]);
    for (pos, syntax) in [
        (at, "# "),
        (0, "**hidden** "),
        (usize::MAX, "[label](path)"),
    ] {
        insert(&mut state, pos.min(next.source.len_bytes()), syntax);
        let formatted = refresh(&mut state, &next);
        assert!(formatted.visible.is_some());
        check(&state, &formatted, &["# ", "plain", "**", "hidden", "path"]);
        state.apply(Command::Undo);
        let plain = refresh(&mut state, &formatted);
        assert!(plain.visible.is_none());
        check(&state, &plain, &["plain", "café"]);
    }
}

#[test]
fn cold_parallel_scan_and_cache_match_continuous_scan_for_visible_and_source() {
    let row = format!(
        "**start** {} [cafe\u{301}](target) $\\frac{{x}}{{x}}$\n\n",
        "one two ".repeat(140)
    );
    let text = row.repeat(2100);
    for mode in [true, false] {
        let index = BlockIndex::interactive_for_layout(&text, mode);
        let doc = SearchDocument::build_background(&index, || false).unwrap();
        let calls = AtomicUsize::new(0);
        assert!(doc
            .search_background("cafe", || calls.fetch_add(1, Relaxed) > 100)
            .is_none());
        let flat = SearchDocument::build(&index, None, || false).unwrap();
        for term in ["café", "start", "target", "two", "x", "x/x", "\n\n", ""] {
            let all = flat.search(term, || false).unwrap();
            for _ in 0..2 {
                let hits = doc.search_background(term, || false).unwrap();
                assert!(hits.matches == all.matches, "mode={mode} term={term:?}");
            }
        }
    }
}

#[test]
fn one_unbroken_line_and_oversized_terms_stream_without_artificial_edges() {
    let text = format!("{}e\u{301}끝", "z".repeat(240_000));
    let index = BlockIndex::interactive_for_layout(&text, true);
    let doc = SearchDocument::build_background(&index, || false).unwrap();
    assert_eq!(doc.raw.0.len(), 1);
    for term in ["z".repeat(8200), "zé끝".to_string(), "z".repeat(514)] {
        assert_eq!(
            doc.search_background(&term, || false)
                .unwrap()
                .match_count(),
            if term.ends_with('끝') {
                1
            } else {
                240_000 / term.len()
            }
        );
    }
}
