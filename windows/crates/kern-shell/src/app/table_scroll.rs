//! Input for a table's local horizontal scrollbar. Coordinates are client
//! pixels throughout, including a negative origin on a secondary monitor.
use super::*;
use kern_layout::{LineBox, TableViewport};

#[derive(Clone, Copy)]
pub(super) struct Drag {
    block: usize,
    key: u64,
    x: f32,
    offset: f32,
    scale: f32,
}

impl<M: TextMetrics + Clone> App<M> {
    fn table_row(&self, x: f32, y: f32) -> Option<(usize, LineBox, TableViewport)> {
        if !self.config.horizontal_tables || y < 0. || y >= self.state.viewport_height() {
            return None;
        }
        let layout = self.state.layout();
        let doc_y = self.state.layout_y(y + self.state.scroll())?;
        let index = layout.line_at_y(doc_y)?;
        let line = layout.line(index)?;
        if doc_y < line.y || doc_y >= line.bottom() {
            return None;
        }
        let t = layout.table_viewport(line.block)?;
        (x >= t.left && x < t.right()).then_some((index, line, t))
    }

    /// Whether the pointing device is over an overflowing table.
    pub fn over_wide_table(&self, x: f32, y: f32) -> bool {
        self.table_row(x, y).is_some()
    }

    pub(super) fn pan_at(&mut self, x: f32, y: f32, delta: f32, effects: &mut Vec<Effect>) {
        if let Some((_, line, _)) = self.table_row(x, y) {
            if self.state.pan_table(line.block, delta) {
                effects.push(Effect::Repaint);
            }
        }
    }

    pub(super) fn table_mouse(&mut self, mouse: MouseEvent, effects: &mut Vec<Effect>) -> bool {
        if matches!(mouse.kind, MouseKind::Drag | MouseKind::Up) {
            let Some(drag) = self.table_drag else {
                return false;
            };
            if mouse.kind == MouseKind::Up {
                self.table_drag = None;
            }
            if let Some(t) = self
                .state
                .layout()
                .table_viewport(drag.block)
                .filter(|t| t.key == drag.key)
            {
                let delta = drag.offset + (mouse.x - drag.x) * drag.scale - t.offset;
                if self.state.pan_table(drag.block, delta) {
                    effects.push(Effect::Repaint);
                }
            }
            return true;
        }
        self.table_drag = None;
        let Some((idx, line, t)) = self.table_row(mouse.x, mouse.y) else {
            return false;
        };
        if self.state.layout().table_bar(idx).is_none() {
            return false;
        }
        let bottom = self.state.line_y(line.y) + line.height - self.state.scroll();
        let (track, thumb) = t.scrollbar(bottom);
        if mouse.y < track.y || mouse.y >= bottom {
            return false;
        }
        self.drag_anchor = None;
        if mouse.kind == MouseKind::Context {
            return true;
        }
        if mouse.x >= thumb.x && mouse.x < thumb.right() {
            self.table_drag = Some(Drag {
                block: line.block,
                key: t.key,
                x: mouse.x,
                offset: t.offset,
                scale: t.extent() / (track.width - thumb.width).max(1.),
            });
        } else {
            let delta = if mouse.x < thumb.x { -t.width } else { t.width };
            if self.state.pan_table(line.block, delta) {
                effects.push(Effect::Repaint);
            }
        }
        true
    }
}
