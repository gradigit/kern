//! Resolve Mac anchors first and earlier Windows aliases on a miss.
use super::{heading_slug, rendered_heading, BlockIndex, BlockKind, EMPTY_HEADING};
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// Only remember fragments that were actually followed in this document.
/// The sidebar remains virtual even for files with thousands of headings.
#[derive(Default)]
pub(crate) struct Anchors {
    revision: u64,
    options: kern_core::DocumentOptions,
    targets: HashMap<Box<str>, Option<usize>>,
}

impl Anchors {
    pub fn target(
        &mut self,
        index: &BlockIndex,
        definitions: Option<&kern_core::DefinitionMap>,
        fragment: &str,
    ) -> Option<usize> {
        if fragment.is_empty() {
            return Some(0);
        }
        if self.revision != index.revision() || self.options != index.options() {
            self.targets.clear();
            self.revision = index.revision();
            self.options = index.options();
        }
        if let Some(&target) = self.targets.get(fragment) {
            return target;
        }
        let decoded = crate::image::percent_decode(fragment);
        let wanted = decoded.to_lowercase().replace(' ', "-");
        let target = resolve(index, definitions, &wanted, true);
        self.targets.insert(fragment.into(), target);
        target
    }
}

// Removing Markdown can only drop letters, never reorder them. Ignore
// numeric suffixes because earlier duplicates and literal names can force
// the allocation of a later suffix. Math may introduce new characters.
// Never eliminate a heading based on Unicode casing or composition.
fn required_letters(mut name: &str) -> Vec<u8> {
    while let Some((prefix, n)) = name.rsplit_once('-') {
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        name = prefix;
    }
    if name == "empty-heading" {
        return Vec::new();
    }
    name.bytes().filter(u8::is_ascii_alphanumeric).collect()
}

// A literal alphanumeric prefix directly after opening hashes cannot
// be hidden by inline punctuation later in that line. Leave all decorated
// prefixes, containers and Unicode names to the regular matcher.
fn prefix_matches(raw: &str, wanted: &str) -> bool {
    if !wanted.is_ascii() || !raw.starts_with('#') {
        return true;
    }
    let body = raw.trim_start_matches('#').trim_start_matches([' ', '\t']);
    body.bytes()
        .take_while(u8::is_ascii_alphanumeric)
        .zip(wanted.bytes())
        .all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

fn possible(raw: &str, letters: &[u8]) -> bool {
    let Some((&first, mut rest)) = letters.split_first() else {
        return true;
    };
    let mut next = first;
    for c in raw.chars() {
        if c == '$' || c == '\\' || (!c.is_ascii() && c.is_alphanumeric()) {
            return true;
        }
        if c.to_ascii_lowercase() == char::from(next) {
            let Some((&letter, tail)) = rest.split_first() else {
                return true;
            };
            next = letter;
            rest = tail;
        }
    }
    false
}

fn resolve(
    index: &BlockIndex,
    definitions: Option<&kern_core::DefinitionMap>,
    wanted: &str,
    filter: bool,
) -> Option<usize> {
    let canonical = wanted.nfc().collect::<String>();
    // Only one base can generate this numbered suffix. Count that base
    // alone. An explicit heading with the same name wins if it comes first.
    let duplicate = canonical.rsplit_once('-').and_then(|(base, suffix)| {
        if base.is_empty() || !matches!(suffix.as_bytes().first(), Some(b'1'..=b'9')) {
            return None;
        }
        Some((base, suffix.parse::<usize>().ok()?))
    });
    let mut seen = 0;
    let mut legacy = None;
    let mut ids = HashMap::<String, usize>::new();
    let mut cache = kern_core::InlineCache::with_capacity(1);
    let letters = required_letters(wanted);
    let unicode = !wanted.is_ascii();
    let mut found = None;
    index.visit_matching_sources(
        |block| {
            block.starts_block()
                && matches!(
                    block.semantic_leaf(),
                    BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_)
                )
        },
        |pos, _, raw| {
            let block = &index.blocks()[pos];
            if filter
                && block.ends_block()
                && (matches!(block.semantic_leaf(), BlockKind::AtxHeading(_))
                    && !prefix_matches(raw, wanted)
                    || unicode && raw.is_ascii() && !raw.contains(['$', '\\'])
                    || !possible(raw, &letters))
            {
                return true;
            }
            let Some(heading) = rendered_heading(&mut cache, index, pos, definitions) else {
                return true;
            };
            let lower = heading.text.to_lowercase();
            let key = heading_slug(&lower);
            if !key.is_empty() {
                if key == canonical {
                    found = Some(heading.source);
                    return false;
                }
                if let Some((base, ordinal)) = duplicate {
                    if base == key {
                        if seen == ordinal {
                            found = Some(heading.source);
                            return false;
                        }
                        seen += 1;
                    }
                }
            }

            // A later Mac spelling outranks an earlier Windows alias. Remember
            // the alias during this same walk so a miss never parses twice.
            if legacy.is_some() {
                return true;
            }
            let old = if lower.is_empty() {
                EMPTY_HEADING
            } else {
                &lower
            };
            let spelling = old
                .chars()
                .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace() || matches!(ch, '-' | '_'))
                .map(|ch| if ch.is_whitespace() { '-' } else { ch });
            if duplicate.is_none() {
                if spelling.eq(wanted.chars()) {
                    legacy = Some(heading.source);
                }
                return true;
            }

            // Earlier Windows builds assigned the next *unused* number even
            // when the matching name was already taken by a literal heading.
            let base: String = spelling.collect();
            if base.is_empty() {
                return true;
            }
            let id = if let Some(&last) = ids.get(&base) {
                let mut next = last;
                loop {
                    next += 1;
                    let candidate = format!("{base}-{next}");
                    if !ids.contains_key(&candidate) {
                        ids.insert(base, next);
                        break candidate;
                    }
                }
            } else {
                base
            };
            if id == wanted {
                legacy = Some(heading.source);
            }
            ids.insert(id, 0);
            true
        },
    );
    found.or(legacy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipping_impossible_headings_agrees_with_rendering_every_heading() {
        let labels = [
            "Name",
            "Name-1",
            "N_ame!",
            "Na*me*",
            "N**am**e",
            "Name-2",
            "[Name](url)",
            "Name-1-1",
            "Name-1",
            "Name-1-2",
            "name-01",
            "Na---me",
            "_name_",
            "Name 😀",
            "Name\u{301}",
            "NA\u{2002}ME",
            "Kern",
            "KERN",
            "İTEM",
            "글",
            "끝 -- 계획",
            "देव",
            "αβγ",
            "🌕",
            "",
            "(empty heading)",
            "[x] First",
            "1. Item",
            "First &amp; Last",
            "First $\\alpha$ Next",
            "Price $x^2$",
            "![alt](img.png) final",
            "🖌️한글 42",
            "a_b_c",
        ];
        let mut doc = String::new();
        for label in labels {
            doc.push_str(&format!("## {label}\n\n> # {label}\n\n{label}\n---\n\n"));
        }
        let mut index = BlockIndex::new(&doc);
        for edit in [false, true] {
            if edit {
                index.apply_edit(1..6, " 한글\n\n# A\n\n");
            }
            let mut probes: std::collections::BTreeSet<String> = [
                "empty-heading",
                "α",
                "first-α-next",
                "name-1-2",
                "na--me",
                "name-0",
                "name-01",
                "name-100",
                "name-1-1-1",
                "not-present",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            for item in crate::outline::outline_items(&index) {
                let lower = item.text.to_lowercase();
                let mac = heading_slug(&lower);
                let legacy: String = lower
                    .chars()
                    .filter(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_'))
                    .map(|c| if c.is_whitespace() { '-' } else { c })
                    .collect();
                for base in [mac, legacy] {
                    if !base.is_empty() {
                        for suffix in ["", "-1", "-2", "-3", "-8"] {
                            probes.insert(format!("{base}{suffix}"));
                        }
                    }
                }
            }
            for name in probes {
                assert_eq!(
                    resolve(&index, None, &name, true),
                    resolve(&index, None, &name, false),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn a_match_after_a_page_boundary_cannot_be_skipped() {
        let doc = format!("{}jump\n===\n", "!".repeat(50_000));
        let index = BlockIndex::interactive_for_layout(&doc, false);
        assert!(!index.blocks()[0].ends_block());
        assert_eq!(resolve(&index, None, "jump", true), Some(0));
    }

    #[test]
    fn hits_and_misses_only_belong_to_the_index_revision() {
        let mut anchors = Anchors::default();
        let mut index = BlockIndex::new("# A\n\n## B");
        for _ in 0..2 {
            assert_eq!(anchors.target(&index, None, "a"), Some(2));
            assert_eq!(anchors.target(&index, None, "c"), None);
        }
        index.apply_edit(2..3, "C");
        assert_eq!(anchors.target(&index, None, "a"), None);
        assert_eq!(anchors.target(&index, None, "c"), Some(2));
        index.apply_edit(0..0, "# A\n\n");
        assert_eq!(anchors.target(&index, None, "a"), Some(2));
        assert_eq!(anchors.target(&index, None, "c"), Some(7));
    }
}
