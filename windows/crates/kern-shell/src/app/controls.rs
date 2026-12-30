//! Measure controls with the font the host draws them with. Get the
//! current family from the live metrics so a DPI or font change cannot
//! leave an old HFONT or a second cache in the application model.
use super::*;

pub(super) struct ControlFont<M> {
    height: fn(&M) -> f32,
    width: fn(&M, &str) -> f32,
}

impl<M: TextMetrics> Default for ControlFont<M> {
    fn default() -> Self {
        Self {
            height: M::line_height,
            width: M::run_advance,
        }
    }
}

impl<M: TextMetrics + Clone> App<M> {
    #[cfg(windows)]
    pub(crate) fn with_control_font(
        mut self,
        height: fn(&M) -> f32,
        width: fn(&M, &str) -> f32,
    ) -> Self {
        self.control_font = ControlFont { height, width };
        self.set_client_height(self.client_height);
        self
    }

    pub(super) fn control_height(&self) -> f32 {
        (self.control_font.height)(self.state.metrics()).max(0.)
    }

    pub(super) fn control_width(&self, value: &str) -> f32 {
        (self.control_font.width)(self.state.metrics(), value).max(0.)
    }

    pub(super) fn control_spacing(&self, logical: f32) -> f32 {
        (logical * self.dpi.max(1) as f32 / 96.).round()
    }
}
