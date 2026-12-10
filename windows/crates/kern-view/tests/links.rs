//! Link queries on the editor state: the link, image or autolink under a
//! source offset, and the URL accessor every target kind shares.

mod common;

use common::state_with;
use kern_view::{link_url, EditorState, LinkInfo, LinkTarget};

/// The link under `offset`, as the URL a click would open.
fn url_at(state: &EditorState, offset: usize) -> Option<String> {
    state
        .link_at(offset)
        .map(|link| link_url(&link).to_string())
}

#[test]
fn inline_reference_autolink_and_image_spans_resolve() {
    let text = "go [label](https://a.example/x) and [ref][r] and <https://auto.example/y> \
                and ![alt](img.png)\n\n[r]: https://ref.example/z\n";
    let state = state_with(text, 400.0, 400.0);

    let inline = state
        .link_at(text.find("label").expect("label"))
        .expect("inline link");
    assert_eq!(link_url(&inline), "https://a.example/x");
    assert!(matches!(inline.target, LinkTarget::Inline { .. }));

    let reference = state
        .link_at(text.find("[ref]").expect("reference") + 1)
        .expect("reference link");
    assert_eq!(link_url(&reference), "https://ref.example/z");
    assert!(matches!(reference.target, LinkTarget::Reference { .. }));

    let autolink = state
        .link_at(text.find("https://auto").expect("autolink"))
        .expect("autolink");
    assert_eq!(link_url(&autolink), "https://auto.example/y");

    let image = state
        .link_at(text.find("alt").expect("alt text"))
        .expect("image");
    assert_eq!(link_url(&image), "img.png");
    assert!(matches!(image.target, LinkTarget::Inline { .. }));

    // Outside every link (plain prose).
    assert_eq!(
        state.link_at(text.find(" and ").expect("separator") + 1),
        None
    );
    // The range is half-open: its end is outside, its start is inside.
    assert_eq!(state.link_at(inline.range.end), None);
    assert_eq!(
        url_at(&state, inline.range.start),
        Some("https://a.example/x".to_string())
    );
}

#[test]
fn nested_constructs_resolve_to_the_nearest_enclosing_link() {
    // Emphasis inside a link's label: the link is the only enclosing link.
    let text = "a [**bold**](https://x.example) b\n";
    let state = state_with(text, 400.0, 400.0);
    let link = state
        .link_at(text.find("bold").expect("bold"))
        .expect("emphasis inside a link still resolves the link");
    assert_eq!(link_url(&link), "https://x.example");

    // An image inside a link's label is a smaller enclosing range, so it wins.
    let text = "[![alt](img.png)](https://outer.example)\n";
    let state = state_with(text, 400.0, 400.0);
    assert_eq!(
        url_at(&state, text.find("alt").expect("alt")),
        Some("img.png".to_string())
    );
    // Text outside the image but inside the link resolves the link.
    assert_eq!(
        url_at(
            &state,
            text.rfind("https://outer").expect("outer destination")
        ),
        Some("https://outer.example".to_string())
    );
}

#[test]
fn undefined_references_resolve_nothing() {
    let text = "[x][missing] and [nope] and [y](https://ok.example)\n";
    let state = state_with(text, 400.0, 400.0);
    assert_eq!(state.link_at(text.find('x').expect("x")), None);
    assert_eq!(state.link_at(text.find("nope").expect("nope")), None);
    assert_eq!(
        url_at(&state, text.find('y').expect("y")),
        Some("https://ok.example".to_string())
    );

    // Defining the reference later makes the same offset resolve - the query
    // reads the document's current definitions, not a snapshot.
    let text = "[x][r]\n\n[r]: https://late.example\n";
    let state = state_with(text, 400.0, 400.0);
    assert_eq!(
        url_at(&state, text.find('x').expect("x")),
        Some("https://late.example".to_string())
    );
}

#[test]
fn offsets_are_absolute_source_bytes() {
    // A multi-byte prefix and a multi-byte destination: every offset here is a
    // byte offset into the document, not a char or UTF-16 index.
    let text = "é中 [链接](https://x.example/é中)\n";
    let state = state_with(text, 400.0, 400.0);
    let start = text.find('[').expect("bracket");
    // The bracket is inside the link construct.
    assert!(state.link_at(start).is_some());
    // The label's first char is three bytes into the bracket.
    let label = start + 1;
    assert_eq!(text[label..].chars().next(), Some('链'));
    let link = state.link_at(label).expect("label offset");
    assert_eq!(link_url(&link), "https://x.example/é中");
    // A char boundary just before the link is outside.
    assert_eq!(state.link_at(start - 1), None);
}

#[test]
fn an_offset_in_a_gap_between_blocks_resolves_nothing() {
    let text = "[a](https://a.example)\n\n[b](https://b.example)\n";
    let state = state_with(text, 400.0, 400.0);
    let gap = text.find("\n\n").expect("gap") + 1;
    assert_eq!(state.link_at(gap), None);
    // The document end is outside the last link's half-open range.
    assert_eq!(state.link_at(text.len()), None);
}

#[test]
fn email_autolinks_carry_their_bare_address() {
    // pulldown-cmark reports an email autolink's destination as the address
    // itself; the shell adds the `mailto:` scheme when it opens it.
    let text = "<user@example.com>\n";
    let state = state_with(text, 400.0, 400.0);
    let link = state.link_at(2).expect("email autolink");
    assert_eq!(link_url(&link), "user@example.com");
}

#[test]
fn the_link_cache_follows_edits() {
    let mut state = state_with("[x][r]\n\n[r]: https://first.example\n", 400.0, 400.0);
    let offset = state.text().find('x').expect("label");
    assert_eq!(
        url_at(&state, offset).as_deref(),
        Some("https://first.example")
    );
    // Retarget the definition: the cached block links must not survive the
    // document revision change.
    let range = state.text().find("first").expect("destination");
    state.apply(kern_view::Command::ReplaceRange {
        range: range..range + 5,
        text: "second".to_string(),
    });
    assert_eq!(
        url_at(&state, offset).as_deref(),
        Some("https://second.example")
    );
}

#[test]
fn link_info_carries_its_label_text() {
    let text = "see [the label](https://x.example) end\n";
    let state = state_with(text, 400.0, 400.0);
    let link: LinkInfo = state
        .link_at(text.find("label").expect("label"))
        .expect("link");
    assert_eq!(link.text, "the label");
    assert_eq!(link.range.start, text.find('[').expect("bracket"));
}
