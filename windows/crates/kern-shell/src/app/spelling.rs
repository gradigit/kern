//! Only visible prose enters the system spelling service. Keep the
//! document generation as well as its revision: opening the next file
//! can reset the revision while a menu or a provider call is in flight.
use super::{App, Effect};
use crate::paint::SelectionSpan;
use kern_core::{Affinity, BlockKind};
#[cfg(any(windows, test))]
use kern_core::{DisplayKind, StyleSet};
use kern_view::{Command, LineStops, TextMetrics};
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    generation: u64,
    revision: u64,
    options: kern_core::DocumentOptions,
    visible: Range<usize>,
    blocks: Range<usize>,
}

/// A native spelling suggestion selected from a particular menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    key: Key,
    issue: Issue,
    choice: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Issue {
    anchor: Anchor,
    pub source: Range<usize>,
    pub word: String,
    pub choices: Arc<[String]>,
    #[cfg(windows)]
    pub dictionary: Option<Arc<str>>,
}

/// A slot's generation changes on every re-layout, including changes in
/// reference definitions. A shifted, otherwise untouched paragraph keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    id: u64,
    slot: u64,
    start: usize,
}

impl<M: TextMetrics + Clone> App<M> {
    pub(crate) fn spelling_key(&self) -> Option<Key> {
        let state = &self.state;
        let index = state.index();
        if !self.config.spellcheck
            || !self.desktop
            || index.is_source()
            || state.composition().is_some()
        {
            return None;
        }
        if state
            .block_at_source(state.selection().range().start)
            .is_some_and(|i| {
                matches!(
                    index.blocks()[i].semantic_leaf(),
                    BlockKind::FencedCode | BlockKind::IndentedCode
                )
            })
        {
            return None;
        }
        let viewport = state.viewport();
        let layout = state.layout();
        let first = layout.line(viewport.lines.start)?;
        let last = layout.line(viewport.lines.end.checked_sub(1)?)?;
        Some(Key {
            generation: self.generation(),
            revision: index.revision(),
            options: index.options(),
            visible: first.source.start..last.source.end,
            blocks: viewport.blocks,
        })
    }

    pub(super) fn correct_spelling(&mut self, pick: Correction, effects: &mut Vec<Effect>) {
        if self.modal_open()
            || self.find_focused()
            || self.spelling_key().as_ref() != Some(&pick.key)
        {
            return;
        }
        let issue = pick.issue;
        let Some(replacement) = issue.choices.get(pick.choice) else {
            return;
        };
        if self
            .state
            .index()
            .text_buffer()
            .slice_bytes(issue.source.clone())
            .as_deref()
            != Some(&issue.word)
        {
            return;
        }
        let outcome = self.apply_edit(
            Command::ReplaceRange {
                range: issue.source,
                text: replacement.clone(),
            },
            "spelling",
        );
        self.note_outcome(outcome, effects);
    }

    pub(super) fn spelling_spans(
        &self,
        line: &kern_layout::LineBox,
        stops: Option<&LineStops>,
        issues: &[Issue],
    ) -> Vec<SelectionSpan> {
        let mut spans = Vec::new();
        let Some(stops) = stops else {
            return spans;
        };
        let first = issues.partition_point(|i| i.source.end <= line.content_source.start);
        let issues = &issues[first..];
        if issues
            .first()
            .is_none_or(|i| i.source.start >= line.content_source.end)
        {
            return spans;
        }
        let layout = self.state.layout();
        let Some(map) = layout.block_display_map(line.block) else {
            return spans;
        };
        for issue in issues
            .iter()
            .take_while(|i| i.source.start < line.content_source.end)
        {
            let clipped = issue.source.start.max(line.content_source.start)
                ..issue.source.end.min(line.content_source.end);
            if clipped.is_empty() {
                continue;
            }
            let range = map.source_range_to_display(clipped, Affinity::After);
            if stops.is_bidirectional() {
                for x in stops.display_spans(range) {
                    spans.push(SelectionSpan {
                        x: line.x + x.start,
                        width: x.end - x.start,
                    });
                }
            } else {
                let x = stops.x_at(range.start);
                let width = stops.x_at_with(range.end, Affinity::After) - x;
                if width > 0. {
                    spans.push(SelectionSpan {
                        x: line.x + x,
                        width,
                    });
                }
            }
        }
        spans
    }
}

#[cfg(any(windows, test))]
#[derive(Debug)]
struct Part {
    anchor: Anchor,
    visible: Range<usize>,
    source: usize,
}

/// Consecutive runs separated by newlines. The provider can check a
/// viewport in one call without ever receiving hidden Markdown syntax.
#[cfg(any(windows, test))]
#[derive(Debug)]
pub(crate) struct Request {
    pub key: Key,
    pub text: String,
    parts: Vec<Part>,
}

#[cfg(any(windows, test))]
impl Request {
    fn append(&mut self, anchor: Anchor, source: usize, text: &str, join: bool) {
        if text.is_empty() {
            return;
        }
        if !join && !self.text.is_empty() {
            self.text.push('\n');
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.parts.push(Part {
            anchor,
            visible: start..self.text.len(),
            source,
        });
    }

    pub(crate) fn issue(
        &self,
        range: Range<usize>,
        choices: impl Into<Arc<[String]>>,
    ) -> Option<Issue> {
        let part = self.parts.get(
            self.parts
                .partition_point(|part| part.visible.end <= range.start),
        )?;
        if range.is_empty() || range.start < part.visible.start || range.end > part.visible.end {
            return None;
        }
        let word = self.text.get(range.clone())?;
        let at = part.source + (range.start - part.visible.start);
        Some(Issue {
            anchor: part.anchor,
            source: at..at + word.len(),
            word: word.to_owned(),
            choices: choices.into(),
            #[cfg(windows)]
            dictionary: None,
        })
    }
}

#[cfg(any(windows, test))]
impl<M: TextMetrics + Clone> App<M> {
    /// During the pause after a keystroke or scroll, leave existing waves
    /// on untouched paragraphs. Re-check the new viewport in the worker.
    pub(crate) fn retain_spelling(&self, old: &Key, key: &Key, issues: &mut Vec<Issue>) {
        if old.generation != key.generation || old.options != key.options {
            issues.clear();
            return;
        }
        let layout = self.state.layout();
        let blocks = self.state.index().blocks();
        let mut last = None;
        issues.retain_mut(|issue| {
            if old.revision != key.revision {
                let a = issue.anchor;
                let base = match last {
                    Some((prior, start)) if prior == a => start,
                    _ => {
                        let Some(i) = key.blocks.clone().find(|&i| {
                            blocks[i].id == a.id && layout.block_generation(i) == Some(a.slot)
                        }) else {
                            return false;
                        };
                        let Some(map) = layout.block_display_map(i) else {
                            return false;
                        };
                        let start = map.block().start;
                        last = Some((a, start));
                        start
                    }
                };
                let start = issue.source.start - a.start + base;
                issue.source = start..start + issue.word.len();
                issue.anchor.start = base;
            }
            issue.source.start >= key.visible.start && issue.source.end <= key.visible.end
        });
    }

    /// Mouse hits require an actual glyph. A keyboard popup also accepts
    /// the insertion point just after a word.
    pub(crate) fn spelling_target<'a>(
        &self,
        issues: &'a [Issue],
        mouse: Option<(f32, f32)>,
    ) -> Option<&'a Issue> {
        if issues.is_empty() {
            return None;
        }
        let Some((x, y)) = mouse else {
            let at = self.state.caret().offset;
            let i = issues.partition_point(|i| i.source.end < at);
            return issues.get(i).filter(|i| i.source.start <= at);
        };
        let y = self.state.layout_y(y + self.state.scroll())?;
        let layout = self.state.layout();
        let n = layout.line_at_y(y)?;
        let row = layout.line(n)?;
        if layout
            .table_viewport(row.block)
            .is_some_and(|v| x < v.left || x >= v.right())
        {
            return None;
        }
        let probe = |line: &kern_layout::LineBox, stops: &LineStops| {
            if y < line.y || y >= line.bottom() {
                return None;
            }
            let dx = x - line.x;
            let segment = stops
                .segment_iter()
                .find(|s| s.x <= dx && dx < s.x + s.advance)?;
            let at = segment.source.start;
            let i = issues.partition_point(|i| i.source.end <= at);
            issues.get(i).filter(|i| i.source.start <= at)
        };
        if let Some(mut cells) = layout.cell_lines(n) {
            return cells.find_map(|c| probe(&c.line, &c.stops));
        }
        probe(&row, &layout.line_stops(n)?)
    }

    pub(crate) fn correction(&self, issue: &Issue, choice: usize) -> Option<Correction> {
        issue.choices.get(choice)?;
        Some(Correction {
            key: self.spelling_key()?,
            issue: issue.clone(),
            choice,
        })
    }

    pub(crate) fn spelling_request(&self) -> Option<Request> {
        let key = self.spelling_key()?;
        let layout = self.state.layout();
        let index = self.state.index();
        let mut req = Request {
            key,
            text: String::new(),
            parts: Vec::new(),
        };
        for i in req.key.blocks.clone() {
            let block = &index.blocks()[i];
            if !matches!(
                block.semantic_leaf(),
                BlockKind::Paragraph
                    | BlockKind::AtxHeading(_)
                    | BlockKind::SetextHeading(_)
                    | BlockKind::Table
            ) {
                continue;
            }
            let Some(map) = layout.block_display_map(i) else {
                continue;
            };
            let source = map.source_text();
            let base = map.block().start;
            let anchor = Anchor {
                id: block.id,
                slot: layout.block_generation(i)?,
                start: base,
            };
            let visible = req.key.visible.start.saturating_sub(base)
                ..req.key.visible.end.saturating_sub(base).min(source.len());
            if visible.is_empty() {
                continue;
            }
            // Revealing an image or a formula exposes raw source to the
            // editor. Only that block needs a fresh semantic projection.
            let fresh = self
                .state
                .reveal()
                .caret
                .filter(|&pos| base <= pos && pos <= map.block().end)
                .and_then(|_| self.state.block_map(i, kern_core::Reveal::NONE));
            // Standalone display maps store absolute source coordinates.
            let (entries, origin) = match fresh.as_ref() {
                Some(m) => (m.entries(), base),
                None => (map.entries(), 0),
            };
            let first = entries.partition_point(|e| e.source.end <= visible.start + origin);
            let mut join = false;
            for entry in entries[first..]
                .iter()
                .take_while(|e| e.source.start < visible.end + origin)
            {
                // Keep a word together across emphasis, but retain separate
                // source ranges so a correction can never erase syntax.
                if matches!(entry.kind, DisplayKind::Hidden(None)) {
                    continue;
                }
                let DisplayKind::Text { styles } = entry.kind else {
                    join = false;
                    continue;
                };
                if styles.contains(StyleSet::CODE)
                    || styles.contains(StyleSet::MATH)
                    || styles.contains(StyleSet::AUTOLINK)
                    || styles.contains(StyleSet::MARKER)
                {
                    join = false;
                    continue;
                }
                let run = entry.source.start - origin..entry.source.end - origin;
                let start = run.start.max(visible.start);
                let end = run.end.min(visible.end);
                // Never ask the dictionary to diagnose a partial word
                // just because a wrap or a large-block page clipped it.
                let word = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '_');
                let mut text = &source[start..end];
                if (start > run.start && source[..start].ends_with(word))
                    || (start == 0 && !block.starts_line())
                {
                    text = text.trim_start_matches(word);
                }
                let at = end - text.len();
                if (end < run.end && source[end..].starts_with(word))
                    || (end == source.len() && !block.ends_block() && !text.ends_with('\n'))
                {
                    text = text.trim_end_matches(word);
                }
                // The COM API accepts a nul-terminated string. Keep data
                // after an embedded nul, with its own source coordinate.
                let mut from = base + at;
                for (n, part) in text.split('\0').enumerate() {
                    req.append(anchor, from, part, join && n == 0);
                    join = !part.is_empty();
                    from += part.len() + 1;
                }
            }
        }
        req.text.chars().any(char::is_alphabetic).then_some(req)
    }
}

#[cfg(test)]
mod tests;
