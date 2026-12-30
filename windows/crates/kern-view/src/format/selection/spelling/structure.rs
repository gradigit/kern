//! Removing an inline delimiter can expose block syntax. For example,
//! unbolding "**# title**" needs a backslash to keep the visible '#'.
use super::*;

pub(super) fn candidate(
    plan: &Plan,
    ops: &mut Vec<Change>,
    source: &str,
    base: usize,
) -> Option<String> {
    let changed = apply(ops, source, base)?;
    // Wrapping cannot create a block prefix unless the new fence adjoins
    // a literal tilde or backtick. Plain words after removal are safe too.
    if ops.iter().all(|op| op.range.is_empty())
        && !changed.contains("~~~")
        && !changed.contains("```")
    {
        return Some(changed);
    }
    if plan.markers.is_empty()
        && !changed.lines().any(|s| {
            s.starts_with([' ', '\t'])
                || s.as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_punctuation() || b.is_ascii_digit())
        })
    {
        return Some(changed);
    }
    let offsets = new_markers(plan, &changed, source, base)?;
    if offsets.is_empty() {
        return Some(changed);
    }

    // Map additional escapes from candidate coordinates to unchanged
    // bytes of the original. Never escape an inserted style delimiter.
    let mut edits = ops.iter().peekable();
    let mut original = base;
    let mut proposed = 0;
    let mut escapes = Vec::with_capacity(offsets.len());
    for at in offsets {
        while let Some(op) = edits.next_if(|op| proposed + (op.range.start - original) <= at) {
            proposed += (op.range.start - original) + op.text.len();
            original = op.range.end;
        }
        let p = original + at.checked_sub(proposed)?;
        escapes.push(Change {
            range: p..p,
            text: Cow::Borrowed("\\"),
        });
    }
    ops.extend(escapes);
    order(ops);
    let escaped = apply(ops, source, base)?;
    new_markers(plan, &escaped, source, base)?
        .is_empty()
        .then_some(escaped)
}

fn apply(ops: &[Change], source: &str, base: usize) -> Option<String> {
    let mut changed = String::with_capacity(source.len() + ops.len() * 2);
    let mut pos = 0;
    for change in ops {
        let at = change.range.start.checked_sub(base)?;
        changed.push_str(source.get(pos..at)?);
        changed.push_str(&change.text);
        pos = change.range.end - base;
    }
    changed.push_str(source.get(pos..)?);
    Some(changed)
}

// Compare actual block decorations, including the editor's task and
// callout extensions. Inline parsing alone treats block markers as text.
fn new_markers(plan: &Plan, changed: &str, source: &str, base: usize) -> Option<Vec<usize>> {
    let mut index = BlockIndex::interactive_for_layout(changed, false);
    index.set_options(plan.options);
    let mut decorator = DocumentDecorator::default();
    let mut pieces = Vec::new();
    let mut old = plan.markers.iter().peekable();
    let mut extra = Vec::new();
    index.visit_block_sources(0..index.blocks().len(), |i, start, _, text| {
        let kind = index.blocks()[i].semantic_leaf();
        if kind == BlockKind::IndentedCode || (kind == BlockKind::Table) != plan.table {
            return false;
        }
        decorator.block(&index, i, start, text, index.definitions(), &mut pieces);
        for (role, span) in pieces.iter().filter_map(marker) {
            let raw = &changed[span.clone()];
            if old
                .next_if(|(expected, r)| {
                    role == *expected && raw == &source[r.start - base..r.end - base]
                })
                .is_none()
            {
                let Some(punctuation) = raw.find(|c: char| c.is_ascii_punctuation()) else {
                    return false;
                };
                extra.push(span.start + punctuation);
            }
        }
        true
    })?;
    old.next().is_none().then_some(extra)
}
