//! Composition belongs to the active filter until the IME commits or cancels.

use super::*;
use kern_view::Rect;

impl<M: TextMetrics + Clone> App<M> {
    pub(super) fn drop_picker_input(&mut self) -> bool {
        if self.picker.preedit.take().is_some() {
            self.dropped_composition = true;
            return true;
        }
        false
    }

    pub(super) fn picker_composition(
        &mut self,
        event: CompositionEvent,
        effects: &mut Vec<Effect>,
    ) {
        self.picker.press = None;
        match event {
            CompositionEvent::Start => self.picker.preedit = Some(String::new()),
            CompositionEvent::Update(mut text) => {
                text.retain(|c| !c.is_control());
                self.picker.preedit = Some(text);
            }
            CompositionEvent::Commit(text) => {
                self.picker.preedit = None;
                self.picker.overlay.append_query(&text);
            }
            CompositionEvent::Cancel => self.picker.preedit = None,
        }
        effects.push(Effect::Repaint);
    }

    /// Reserve room for the count and prompt, then the pending input. Even
    /// when the prefix is elided the user can see what they are composing.
    pub(super) fn picker_header(
        &self,
        layout: &OverlayLayout,
        count: &str,
        height: f32,
        measure: impl Fn(&str) -> f32 + Copy,
    ) -> (String, Option<Rect>) {
        let marker = measure("> ");
        let available =
            (layout.rect.width - 2. * OVERLAY_TEXT_MARGIN - marker - measure(" ") - measure(count))
                .max(0.);
        let query = self.picker.overlay.query();
        let Some(pending) = &self.picker.preedit else {
            return (elide_measured(query, available, measure).0, None);
        };
        let (suffix, width) = elide_measured(pending, available, measure);
        let (mut rendered, prefix) = elide_measured(query, available - width, measure);
        let left = layout.rect.x + OVERLAY_TEXT_MARGIN + marker + prefix;
        let top = layout.rect.y + OVERLAY_PADDING;
        let cell = Rect::new(left, top, width, height);
        rendered.push_str(&suffix);
        (rendered, Some(cell))
    }

    /// The native header uses the UI face regardless of editor zoom. Both
    /// the underline and IMM candidate exclusion must use that same face.
    #[cfg(windows)]
    pub(crate) fn native_picker_input(&self, font: &crate::gdi::GdiFont) -> Option<(String, Rect)> {
        self.picker.preedit.as_ref()?;
        let overlay = &self.picker.overlay;
        let count = format!("{}/{}", overlay.len(), overlay.items().len());
        let (query, cell) = self.native_picker_header(font, &count);
        Some((query, cell?))
    }

    #[cfg(windows)]
    pub(crate) fn native_picker_header(
        &self,
        font: &crate::gdi::GdiFont,
        count: &str,
    ) -> (String, Option<Rect>) {
        let (query, cell) =
            self.picker_header(&self.overlay_layout(), count, font.ui_height(), |s| {
                font.ui_width(s)
            });
        // The GDI panel rounds its origin before it draws the prefix.
        (
            query,
            cell.map(|c| Rect::new(c.x.round(), c.y.round(), c.width, c.height)),
        )
    }

    #[cfg(windows)]
    pub(crate) fn composition_abandoned(&self) -> bool {
        self.dropped_composition
    }
}
