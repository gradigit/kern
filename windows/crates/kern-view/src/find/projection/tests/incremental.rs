use super::*;

mod raw;
use crate::{Caret, Command, EditorState, TextMetrics};
use std::sync::Arc;

#[derive(Clone)]
struct Document;
impl TextMetrics for Document {
    fn document_layout(&self) -> bool {
        true
    }
    fn advance(&self, _: char) -> f32 {
        8.0
    }
    fn line_height(&self) -> f32 {
        20.0
    }
    fn ascent(&self) -> f32 {
        15.0
    }
    fn widget_advance(&self, _: &kern_core::WidgetKind) -> f32 {
        24.0
    }
}

#[test]
fn workers_release_the_editor_index_before_parsing_and_can_cancel_during_planning() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Weak,
    };
    let index = Arc::new(BlockIndex::interactive(
        "aa **cc**\n\n".repeat(4500).as_str(),
        false,
    ));
    let reads = AtomicUsize::new(0);
    let parsed = AtomicUsize::new(0);
    let doc = SearchDocument::with_reader(
        || {
            reads.fetch_add(1, Relaxed);
            Some(index.clone())
        },
        &|| {
            if reads.load(Relaxed) > 1 {
                // This small input fits in one section on a single thread.
                assert_eq!(Arc::strong_count(&index), 1);
                parsed.fetch_add(1, Relaxed);
            }
            false
        },
        None,
        &History::default(),
        &Weak::new(),
    )
    .unwrap();
    assert!(parsed.load(Relaxed) >= 4500);
    assert_eq!(doc.search("cc", || false).unwrap().match_count(), 4500);

    let source = BlockIndex::interactive(&"## group\n\n".repeat(36_000), false);
    let calls = AtomicUsize::new(0);
    let runs = AtomicUsize::new(0);
    let cancelled = SearchDocument::with_reader(
        || {
            runs.fetch_add(1, Relaxed);
            Some(&source)
        },
        &|| calls.fetch_add(1, Relaxed) >= 4,
        None,
        &History::default(),
        &Weak::new(),
    );
    assert!(cancelled.is_none());
    assert_eq!(runs.load(Relaxed), 1, "started a parse after cancellation");
    assert_eq!(calls.load(Relaxed), 5);
}

fn editor(text: &str) -> EditorState<Document> {
    EditorState::new_configured(
        BlockIndex::interactive_for_layout(text, false),
        760.0,
        450.0,
        Document,
        None,
        false,
    )
}

fn book() -> String {
    let row = format!(
        "**cafe\u{301}** [shown][ref] $\\frac{{x}}{{x}}$ {}end\n\n",
        "word 한글 ".repeat(68)
    );
    format!(
        "# [x] first\n\n{}middle\n\n{}\n[ref]: /old\n\n",
        row.repeat(205),
        row.repeat(205)
    )
}

fn insert(state: &mut EditorState<Document>, at: usize, text: &str) {
    state.set_caret(Caret::before(at));
    state.apply(Command::Insert(text.into()));
}

fn shared(a: &SearchDocument, b: &SearchDocument) -> usize {
    fn pages(d: &SearchDocument) -> impl Iterator<Item = &sections::Section> {
        d.visible.as_ref().into_iter().flat_map(|s| s.pages.iter())
    }
    pages(a)
        .filter(|x| pages(b).any(|y| Arc::ptr_eq(&x.data, &y.data)))
        .count()
}

fn check(state: &EditorState<Document>, fresh: &SearchDocument, terms: &[&str]) {
    let whole = SearchDocument::build(state.index(), None, || false).unwrap();
    assert!(
        fresh == &whole,
        "incremental text or source map differs from a full render"
    );
    for &term in terms {
        let mut a = fresh.search(term, || false).unwrap();
        let mut b = whole.search(term, || false).unwrap();
        assert!(
            a.matches == b.matches,
            "source or partial hits differ for {term:?}"
        );
        if a.match_count() != 0 {
            let rank = a.match_count() / 2;
            assert_eq!(a.set_active(rank), b.set_active(rank));
            for (text, all) in [(term, true), ("기록", true), ("", false)] {
                assert!(
                    fresh.replacement(&a, text, all) == whole.replacement(&b, text, all),
                    "replacement differs for {term:?}, {text:?}, all={all}"
                );
            }
        }
    }
}

#[test]
fn coalesced_typing_and_undo_reuse_both_ends_with_rebased_formula_matches() {
    let text = book();
    let mut state = editor(&text);
    let mut doc = state.search_snapshot().project(|| false).unwrap();
    let first = doc.search("x", || false).unwrap();
    assert!(first.match_count() > 800);
    let stale = state.search_snapshot();
    insert(&mut state, text.find("middle").unwrap() + 2, "z");
    for letter in ["x", "é", "a", "한"] {
        state.apply(Command::Insert(letter.into()));
    }
    assert!(stale.project_reusing(Some(&doc), || false).is_none());
    assert!(state.index().cached_definitions().is_none());
    for cmd in [None, Some(Command::Undo), Some(Command::Redo)] {
        if let Some(cmd) = cmd {
            state.apply(cmd);
        }
        let resolved_before = state.index().cached_definitions().is_some();
        let fresh = state
            .search_snapshot()
            .project_reusing(Some(&doc), || false)
            .unwrap();
        assert_eq!(
            state.index().cached_definitions().is_some(),
            resolved_before,
            "reparsed the whole file for one link"
        );
        assert!(shared(&doc, &fresh) >= 2);
        assert_eq!(
            fresh.search("x", || false).unwrap().match_count(),
            first.match_count() + usize::from(fresh.source().to_string().contains("zxéa한"))
        );
        check(
            &state,
            &fresh,
            &["x", "end\n\ncafé", "Café", "shown", "", "x/x"],
        );
        doc = fresh;
    }
}

#[test]
fn inserting_at_section_edges_and_gaps_never_keeps_a_stale_neighbor() {
    let text = book();
    let mut state = editor(&text);
    let mut doc = state.search_snapshot().project(|| false).unwrap();
    for edit in 0..5 {
        let pages = &doc.visible.as_ref().unwrap().pages;
        let (at, value) = match edit {
            0 => (pages[1].source.end, "\n\n**extra**\n"),
            1 => (pages[2].source.start + 1, "  \n"),
            2 => (0, "## 새 제목\n\n"),
            3 => (doc.source().len_bytes(), "\n\n**tail**\n\n"),
            _ => (pages[1].source.start, "\n\n> quote\n> **nested**\n\n"),
        };
        insert(&mut state, at, value);
        assert!(state
            .search_snapshot()
            .project_reusing(Some(&doc), || true)
            .is_none());
        let fresh = state
            .search_snapshot()
            .project_reusing(Some(&doc), || false)
            .unwrap();
        check(&state, &fresh, &["x", "end\n\ncafe", "extra", "tail"]);
        doc = fresh;
    }
}

#[test]
fn modes_options_definitions_and_other_documents_invalidate_match_pages() {
    let text = book();
    let mut state = editor(&text);
    let doc = state.search_snapshot().project(|| false).unwrap();
    let verify = |s: &mut EditorState<Document>| {
        let next = s
            .search_snapshot()
            .project_reusing(Some(&doc), || false)
            .unwrap();
        assert_eq!(shared(&doc, &next), 0);
        check(s, &next, &["[ref]", "shown", "first", "x"]);
        next
    };
    let mut other = editor(&text.replace("shown", "never"));
    insert(&mut other, text.find("middle").unwrap(), "a");
    verify(&mut other);

    state.set_source_mode(true);
    assert!(verify(&mut state).visible.is_none());
    state.set_source_mode(false);
    insert(&mut state, text.find("middle").unwrap(), "b");
    let doc = verify(&mut state);
    let mut options = state.index().options();
    options.heading_checkboxes = false;
    state.set_document_options(options);
    insert(&mut state, text.find("middle").unwrap(), "c");
    let changed = state
        .search_snapshot()
        .project_reusing(Some(&doc), || false)
        .unwrap();
    assert_eq!(shared(&doc, &changed), 0);
    check(&state, &changed, &["[x]"]);
    insert(
        &mut state,
        changed.source().to_string().rfind("[ref]:").unwrap() + 1,
        "other",
    );
    let next = state
        .search_snapshot()
        .project_reusing(Some(&changed), || false)
        .unwrap();
    assert_eq!(shared(&changed, &next), 0);
    check(&state, &next, &["[ref]", "shown"]);
    assert!(next.search("[ref]", || false).unwrap().match_count() > 400);
}

#[test]
fn missing_edit_history_and_single_block_documents_fall_back_to_a_complete_scan() {
    let mut state = editor("**match**\n");
    let doc = state.search_snapshot().project(|| false).unwrap();
    insert(&mut state, 0, "first\n\n");
    let next = state
        .search_snapshot()
        .project_reusing(Some(&doc), || false)
        .unwrap();
    check(&state, &next, &["first", "match"]);
    let text = book();
    let mut state = editor(&text);
    let doc = state.search_snapshot().project(|| false).unwrap();
    state.set_caret(Caret::before(text.find("middle").unwrap()));
    for _ in 0..129 {
        state.apply(Command::Insert("a".into()));
    }
    let next = state
        .search_snapshot()
        .project_reusing(Some(&doc), || false)
        .unwrap();
    assert_eq!(shared(&doc, &next), 0);
    check(&state, &next, &["aaa", "x"]);
}
