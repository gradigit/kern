//! Check proposed delimiters against the same Markdown parser used for
//! display. Keep unrelated styles, every visible character and link target.
//! Nothing is committed until every selected block has passed.
use super::*;
use kern_core::{
    block_index::table_pipes, decorate, inline::parse_inline_tree_in_table_with,
    parse_inline_tree_in_block_with,
};

mod structure;

pub(super) fn choose(
    plan: &Plan,
    changes: &mut Vec<Change>,
    source: &str,
    base: usize,
    tree: &InlineParse,
    runs: &[Run],
    definitions: &DefinitionMap,
) -> bool {
    if tree.nodes.is_empty()
        && !source.contains(['*', '_', '~', '`', '[', ']', '\\', '<', '$'])
        && changes.iter().all(|c| {
            let at = c.range.start - base;
            let left = source[..at].chars().next_back();
            let right = source[at..].chars().next();
            left.map_or(true, char::is_whitespace) || right.map_or(true, char::is_whitespace)
        })
    {
        // A complete word or phrase in plain prose has no ambiguity.
        return true;
    }
    if plan.literal_backticks && !plan.table {
        // In Source and reveal views the user explicitly selected literal
        // backticks. A surrounding code fence makes those backticks visible.
        return true;
    }
    let before = decorate(tree, base..base + source.len(), None);
    let target = StyleSet::of_kind(plan.format.marker().1);
    let fits = |ops: &mut Vec<Change>| {
        let Some(changed) = structure::candidate(plan, ops, source, base) else {
            return false;
        };
        let next = if plan.table {
            // A literal pipe in a code span must stay in that cell. Inline
            // text alone cannot distinguish it from a column separator.
            if plan.format == InlineFormat::Code && pipe_roles(source) != pipe_roles(&changed) {
                return false;
            }
            parse_inline_tree_in_table_with(&changed, 0, definitions)
        } else {
            parse_inline_tree_in_block_with(&changed, 0, definitions)
        };
        if !tree
            .links
            .iter()
            .map(|l| &l.target)
            .eq(next.links.iter().map(|l| &l.target))
        {
            return false;
        }
        let after = decorate(&next, 0..changed.len(), None);
        let mut actual = visible(&changed, 0, &after);
        let mut remaining = runs;
        for (at, ch, flags) in visible(source, base, &before) {
            let Some((_, other, now)) = actual.next() else {
                return false;
            };
            if ch != other || (flags ^ now) & !target.bits() != 0 {
                return false;
            }
            if ch.is_whitespace() {
                continue;
            }
            while remaining.first().is_some_and(|r| r.range.end <= at) {
                remaining = &remaining[1..];
            }
            let inside = plan.selected.contains(&at)
                && remaining.first().is_some_and(|r| {
                    r.range.contains(&at)
                        && (plan.format == InlineFormat::Code || !r.styles.contains(StyleSet::CODE))
                });
            let expected = if inside {
                plan.remove == Some(false)
            } else {
                flags & target.bits() != 0
            };
            if expected != (now & target.bits() != 0) {
                return false;
            }
        }
        actual.next().is_none()
    };
    if fits(changes) {
        return true;
    }
    let alternate = match plan.format {
        InlineFormat::Bold => "__",
        InlineFormat::Italic => "_",
        InlineFormat::Strike => "~",
        InlineFormat::Code => return false,
    };
    let (normal, kind) = plan.format.marker();
    let retry = |ops: &mut Vec<Change>, from: &str, to: &'static str| {
        let mut any = false;
        for op in ops
            .iter_mut()
            .filter(|c| c.range.is_empty() && c.text == from)
        {
            op.text = Cow::Borrowed(to);
            any = true;
        }
        any && fits(ops)
    };
    if retry(changes, normal, alternate) {
        return true;
    }

    // An adjacent underscore can lose its meaning inside a word, and two
    // neighboring italic runs can meet in a single unmatched run of stars.
    // Only retry the relevant neighboring wrappers, with the same strict
    // visible text and style comparison as the original spelling.
    let before = changes.len();
    let start = plan.selected.start.min(changes[0].range.start);
    let end = plan.selected.end.max(changes[before - 1].range.end);
    let mut joined = vec![false; tree.nodes.len()];
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.range.end < start || node.range.start > end || node.kind == kind {
            continue;
        }
        let stars = match node.kind {
            InlineKind::Strong => "**",
            InlineKind::Emphasis => "*",
            _ => continue,
        };
        let Some(body) = node.body_range(&tree.nodes) else {
            continue;
        };
        let next = tree
            .nodes
            .partition_point(|n| n.range.start < node.range.end);
        let join = node.range.end < end
            && tree.nodes.get(next).is_some_and(|n| {
                n.range.start == node.range.end && n.kind == node.kind && n.parent == node.parent
            });
        if join {
            joined[next] = true;
        }
        for (range, omit) in [
            (node.range.start..body.start, joined[i]),
            (body.end..node.range.end, join),
        ] {
            let text = if omit { "" } else { stars };
            if source[range.start - base..range.end - base] != *text {
                changes.push(Change {
                    range,
                    text: Cow::Borrowed(text),
                });
            }
        }
    }
    if changes.len() == before {
        return false;
    }
    order(changes);
    fits(changes) || retry(changes, alternate, normal)
}

fn pipe_roles(source: &str) -> Vec<bool> {
    let mut roles = Vec::new();
    for line in source.lines() {
        table_pipes(line, |_, inside_code| roles.push(inside_code));
    }
    roles
}

// A widget is atomic. Include its original spelling to distinguish it from
// ordinary text even if the two display the same label.
fn visible<'a>(
    source: &'a str,
    base: usize,
    pieces: &'a [DecorationPiece],
) -> impl Iterator<Item = (usize, char, u16)> + 'a {
    pieces
        .iter()
        .filter_map(move |piece| {
            let flags = match piece.kind {
                PieceKind::Text { styles } => styles.bits(),
                PieceKind::Widget { .. } => u16::MAX,
                _ => return None,
            };
            let start = piece.range.start;
            Some(
                source[start - base..piece.range.end - base]
                    .char_indices()
                    .map(move |(i, ch)| (start + i, ch, flags)),
            )
        })
        .flatten()
}
