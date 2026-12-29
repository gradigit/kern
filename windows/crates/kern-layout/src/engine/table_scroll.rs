use super::{BlockIndex, BlockSlot, EditorLayout, LayoutView, TextMetrics};
use crate::TableViewport;

impl<M: TextMetrics> LayoutView<'_, M> {
    pub(super) fn table_at(&self, slot: &BlockSlot, left: f32) -> Option<TableViewport> {
        if !self.engine.document_options.horizontal_tables {
            return None;
        }
        let grid = slot.atoms.grid()?;
        let h = grid.horizontal.as_ref()?;
        let available = (self.engine.width - self.engine.inset - left).max(1.);
        if grid.width <= available || !grid.width.is_finite() {
            return None;
        }
        Some(TableViewport {
            key: h.key,
            left,
            width: available,
            content_width: grid.width,
            offset: self
                .engine
                .table_offsets
                .get(&h.key)
                .copied()
                .unwrap_or(0.)
                .min(grid.width - available),
            bar_height: if h.last {
                crate::table::overflow::bar_height(&self.engine.metrics)
            } else {
                0.
            },
        })
    }

    /// The table's independent viewport, only for rows with actual overflow.
    pub fn table_viewport(&self, block: usize) -> Option<TableViewport> {
        let slot = self.slot(block)?;
        let left = self.engine.inset
            + self
                .engine
                .metrics
                .block_indent(slot.containers.len(), self.content_width());
        self.table_at(slot, left)
    }

    /// Geometry of the track, if this line ends a wide table.
    pub fn table_bar(&self, line: usize) -> Option<TableViewport> {
        let (block, local) = self.locate(line)?;
        let viewport = self.table_viewport(block)?;
        (viewport.bar_height > 0. && local + 1 == self.slot(block)?.lines.len()).then_some(viewport)
    }
}

impl<M: TextMetrics> EditorLayout<M> {
    /// Pan one table. Never reshape text or alter the vertical scroll position.
    pub fn pan_table(&mut self, index: &BlockIndex, block: usize, delta: f32) -> bool {
        if !delta.is_finite() {
            return false;
        }
        let Some(v) = self.layout(index).table_viewport(block) else {
            return false;
        };
        let next = (v.offset + delta).clamp(0., v.extent());
        if next == v.offset {
            return false;
        }
        if next == 0. {
            self.engine.table_offsets.remove(&v.key);
        } else {
            self.engine.table_offsets.insert(v.key, next);
        }
        true
    }
}
