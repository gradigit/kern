//! Controls belong to logical code blocks. Mouse movement and feedback
//! only change paint, never the layout, selection or document history.
use super::{App, BlockKind, BlockPaint, Effect, TextMetrics};
use kern_core::{block_index::fence_language, BlockMarkerRole, DisplayKind, WidgetKind};
use kern_view::Rect;
use std::time::{Duration, Instant};

/// An immutable target for a mouse click or an open context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeTarget {
    pub(crate) generation: u64,
    pub(crate) revision: u64,
    pub(crate) first: usize,
}

#[derive(Default)]
pub(super) struct Controls {
    hover: Option<CodeTarget>,
    copied: Vec<(CodeTarget, Instant)>,
}

impl<M: TextMetrics + Clone> App<M> {
    pub(crate) fn code_target(&self, block: usize) -> Option<CodeTarget> {
        let index = self.state.index();
        if !matches!(
            index.blocks().get(block)?.semantic_leaf(),
            BlockKind::FencedCode | BlockKind::IndentedCode
        ) || index.is_source()
            || !self.state.metrics().document_layout()
        {
            return None;
        }
        let first = index.logical_blocks(block).start;
        if self
            .state
            .layout()
            .block_display_map(first)
            .is_some_and(|map| {
                map.entries().first().is_some_and(|e| {
                    matches!(&e.kind,DisplayKind::Widget{widget,..}
                if matches!(widget.as_ref(),WidgetKind::Mermaid{..}))
                })
            })
        {
            return None;
        }
        Some(CodeTarget {
            generation: self.generation,
            revision: index.revision(),
            first,
        })
    }

    /// Code containing a collapsed caret. A selection retains the normal
    /// clipboard actions without activating a second code header.
    pub fn caret_code(&self) -> Option<CodeTarget> {
        if !self.state.selection().is_collapsed() || self.modal_open() || self.find_focused() {
            return None;
        }
        self.code_containing(self.state.caret().offset)
            .and_then(|block| self.code_target(block))
    }

    /// The layout maps blank paragraphs into the preceding block for
    /// navigation. Controls and spell checking need actual membership.
    pub(super) fn code_containing(&self, offset: usize) -> Option<usize> {
        let block = self.state.block_at_source(offset)?;
        let index = self.state.index();
        if !matches!(
            index.blocks()[block].semantic_leaf(),
            BlockKind::IndentedCode | BlockKind::FencedCode
        ) {
            return None;
        }
        let source = index.block_byte_range(block)?;
        (source.contains(&offset)
            || (offset == source.end
                && offset == self.state.byte_len()
                && self.state.blank_caret().is_none()))
        .then_some(block)
    }

    /// Use the entire card width, including the reserved header band.
    pub fn code_at_point(&self, x: f32, y: f32) -> Option<CodeTarget> {
        if self.modal_open()
            || !(0.0..self.state.viewport_height()).contains(&y)
            || !(0.0..self.state.width()).contains(&x)
        {
            return None;
        }
        let layout = self.state.layout();
        let y = self.state.layout_y(y + self.state.scroll())?;
        let line = layout.line(layout.line_at_y(y)?)?;
        let target = self.code_target(line.block)?;
        let pad = (self.state.metrics().line_height() * 0.5).min(self.state.inset());
        let first = line.line == 0 && self.state.index().blocks()[line.block].starts_block();
        let top = if first
            && self.state.index().blocks()[line.block]
                .container_path()
                .is_empty()
        {
            line.y + self.state.metrics().line_height() * 0.35
        } else {
            line.y
        };
        (x >= line.x - pad
            && x < self.state.width() - self.state.inset() + pad
            && y >= top
            && y < line.bottom())
        .then_some(target)
    }

    /// Returns true when the set of visible buttons may have changed.
    pub fn set_code_hover(&mut self, hover: Option<CodeTarget>) -> bool {
        let old = std::mem::replace(&mut self.code.hover, hover);
        old != hover
    }

    /// Resolve the language from the actual opening line, including when
    /// the clicked page and the opening fence are far apart.
    pub fn code_language(&self, target: CodeTarget) -> Option<String> {
        if self.code_target(target.first)? != target {
            return None;
        }
        let index = self.state.index();
        let block = &index.blocks()[target.first];
        if block.semantic_leaf() != BlockKind::FencedCode {
            return None;
        }
        let path = block.container_path();
        if let Some(map) = self.state.layout().block_display_map(target.first) {
            let source = map.source_text();
            if block.ends_block() || source.contains('\n') {
                return fence_language(source.lines().next()?, path).map(str::to_owned);
            }
        }
        let buffer = index.text_buffer();
        let line = buffer.line(buffer.char_to_line(block.range.start))?;
        fence_language(&line, path).map(str::to_owned)
    }

    pub(super) fn copy_code(&self, target: CodeTarget, effects: &mut Vec<Effect>) {
        if self.code_target(target.first) != Some(target) || self.modal_open() {
            return;
        }
        if let Some(text) = self
            .state
            .index()
            .code_block_text(target.first)
            .filter(|s| !s.is_empty())
        {
            effects.push(Effect::SetCodeClipboard { text, target });
        }
    }

    /// Only the host can report success after actually publishing text.
    pub fn code_copied(&mut self, target: CodeTarget, now: Instant) -> bool {
        if self.code_target(target.first) != Some(target) {
            return false;
        }
        self.code
            .copied
            .retain(|(other, until)| *other != target && *until > now);
        self.code
            .copied
            .push((target, now + Duration::from_secs(1)));
        true
    }

    /// Clear expired feedback. The return value schedules the next change.
    pub fn expire_code_feedback(&mut self, now: Instant) -> Option<Duration> {
        self.code.copied.retain(|(_, until)| *until > now);
        self.code.copied.iter().map(|(_, until)| *until - now).min()
    }

    #[cfg(all(windows, feature = "uia"))]
    pub(crate) fn has_code_controls(&self) -> bool {
        !self.modal_open() && (self.code.hover.is_some() || self.caret_code().is_some())
    }

    pub(crate) fn code_header(&self, line: &kern_layout::LineBox, y: f32) -> Option<BlockPaint> {
        let target = self.code_target(line.block)?;
        if self.code.hover != Some(target) && self.caret_code() != Some(target) {
            return None;
        }
        let index = self.state.index();
        let indented = index.blocks()[line.block].semantic_leaf() == BlockKind::IndentedCode;
        if !indented {
            // When the user is editing the opening syntax there is text
            // in this row. Do not paint a button over it.
            let layout = self.state.layout();
            let map = layout.block_display_map(line.block)?;
            let end = line.source.end - map.block().start;
            if !map
                .entries()
                .iter()
                .take_while(|e| e.source.start < end)
                .any(|e| e.kind.block_marker() == Some(BlockMarkerRole::CodeFence))
            {
                return None;
            }
        }
        let metrics = self.state.metrics();
        let em = metrics.line_height();
        let right = self.state.width() - self.state.inset();
        let width = (right - line.x).min(64. * self.dpi as f32 / 96.);
        if width <= 0. {
            return None;
        }
        let mut top = y + line.baseline - metrics.ascent();
        if indented {
            top -= metrics.indented_code_header_height();
        }
        let copy = Rect::new(right - width, top, width, em);
        let language = self.code_language(target).unwrap_or_default();
        let copied = self.code.copied.iter().any(|(k, _)| *k == target);
        Some(BlockPaint::CodeHeader {
            language,
            copy,
            copied,
        })
    }
}
