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

    /// Measure Windows' horizontal wheel preference in character widths.
    /// A modal picker above a table owns its own wheel input.
    #[cfg(any(windows, test))]
    pub(crate) fn table_wheel_distance(&self, x: f32, y: f32, chars: u32) -> Option<f32> {
        if self.modal_open() {
            return None;
        }
        let (_, _, viewport) = self.table_row(x, y)?;
        let width = self.state.metrics().advance('0').max(1.);
        Some((width * chars as f32).min(viewport.width))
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

#[cfg(test)]
mod wheel_tests {
    use super::*;
    use crate::metrics::TabbedMetrics;
    use kern_view::MockMetrics;

    #[test]
    fn vertical_lines_and_pages_track_editor_and_picker_sizes() {
        let mut app = App::from_text(MockMetrics::monospace(), &"word\n".repeat(500), 450., 390.);
        let line = app.state.metrics().line_height();
        assert_eq!(app.wheel_distance(0), 0.);
        assert_eq!(app.wheel_distance(3), 3. * line);
        let jump = app.wheel_distance(u32::MAX);
        assert_eq!(app.wheel_distance(1000), jump);
        app.handle(Event::ScrollBar(ScrollBarEvent::PageDown));
        assert_eq!(app.state.scroll(), jump);
        app.handle(Event::FindOpen);
        assert!(app.wheel_distance(u32::MAX) < jump);
        app.handle(Event::FindClose);
        app.handle(Event::CommandPaletteRequested);
        let visible = app.overlay_layout().capacity;
        let step = app.wheel_distance(u32::MAX);
        assert_eq!(step, line * visible as f32);
        let offset = app.state.scroll();
        for part in [0.25, 0.5, 0.25] {
            app.handle(Event::Wheel(step * part));
        }
        assert_eq!(app.command_palette().unwrap().selected(), Some(visible));
        assert_eq!(app.state.scroll(), offset);
    }

    #[test]
    fn horizontal_wheel_respects_characters_and_the_table_viewport() {
        let text = format!(
            "Intro\n\n| A | B |\n|---|---|\n| {} | tail |\n\nEnd",
            "words ".repeat(30)
        );
        let metrics = TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout();
        let mut app = App::from_text(metrics, &text, 380., 550.);
        let at = text.find("tail").unwrap();
        let mut config = app.config().clone();
        config.horizontal_tables = true;
        app.handle(Event::SettingsChanged(config));
        let layout = app.state.layout();
        let view = layout
            .table_viewport(layout.block_at_source(at).unwrap())
            .unwrap();
        let x = view.left + 3.;
        let y = app.state.line_y(layout.caret_rect(at).unwrap().y) + 2.;
        assert_eq!(app.table_wheel_distance(x, y, 0), Some(0.));
        assert_eq!(
            app.table_wheel_distance(x, y, 3),
            Some(app.state.metrics().advance('0') * 3.)
        );
        assert_eq!(app.table_wheel_distance(x, y, u32::MAX), Some(view.width));
        assert_eq!(app.table_wheel_distance(x, 0., 3), None);
        app.handle(Event::CommandPaletteRequested);
        assert_eq!(app.table_wheel_distance(x, y, 3), None);
    }
}
