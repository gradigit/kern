//! A wide table owns its own horizontal viewport. Its natural width
//! never enters the wrapping calculation for neighboring paragraphs.
use super::Grid;
use crate::{Rect, TextMetrics};

#[derive(Debug)]
pub(crate) struct Horizontal {
    pub key: u64,
    pub paged: bool,
    pub last: bool,
    pub align: Vec<f32>,
}

/// A horizontally scrollable table's geometry, in document pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableViewport {
    /// Stable identity shared by the pages of one table.
    pub key: u64,
    /// Start of the visible column, including any list or quote indent.
    pub left: f32,
    /// Unobscured width on screen.
    pub width: f32,
    /// Full width of the table.
    pub content_width: f32,
    /// Distance hidden at the leading edge.
    pub offset: f32,
    /// Reserved height of the track at the bottom of the last page.
    pub bar_height: f32,
}

pub(crate) fn bar_height(metrics: &impl TextMetrics) -> f32 {
    (metrics.line_height() * 0.65).clamp(10., 28.)
}

impl TableViewport {
    /// Right edge, independent of the current horizontal offset.
    pub fn right(self) -> f32 {
        self.left + self.width
    }
    /// Largest possible offset.
    pub fn extent(self) -> f32 {
        (self.content_width - self.width).max(0.)
    }
    /// Scrollbar bounds and draggable thumb for the table's bottom row.
    pub fn scrollbar(self, bottom: f32) -> (Rect, Rect) {
        let track = Rect::new(
            self.left,
            bottom - self.bar_height,
            self.width,
            self.bar_height,
        );
        let size = (self.width * self.width / self.content_width)
            .max(2. * self.bar_height)
            .min(self.width * 0.9);
        let travel = self.width - size;
        let fraction = if self.extent() > 0. {
            self.offset / self.extent()
        } else {
            0.
        };
        let thumb = Rect::new(track.x + fraction * travel, track.y, size, track.height);
        (track, thumb)
    }
}

impl Grid {
    pub(crate) fn paged_key(&self) -> Option<u64> {
        self.horizontal.as_ref().filter(|h| h.paged).map(|h| h.key)
    }

    fn boundaries(&self) -> impl Iterator<Item = f32> + '_ {
        self.dividers
            .iter()
            .copied()
            .chain(std::iter::once(self.width))
    }

    /// A page is measured only when it becomes resident. Use the widest
    /// value seen in each column across resident pages. Only horizontal
    /// positions change, so text shaping and the height index stay intact.
    pub(crate) fn widen_to(&mut self, other: &Self) -> bool {
        let Some(horizontal) = &self.horizontal else {
            return false;
        };
        if self.dividers.len() != other.dividers.len()
            || self.dividers.len() + 1 != horizontal.align.len()
        {
            return false;
        }
        if self.width == other.width && self.dividers == other.dividers {
            return false;
        }
        let mut widths = Vec::with_capacity(self.dividers.len() + 1);
        let (mut prev, mut other_prev) = (0., 0.);
        let mut raised = false;
        for (a, b) in self.boundaries().zip(other.boundaries()) {
            let width = a - prev;
            let incoming = b - other_prev;
            let extra = (incoming - width).max(0.);
            raised |= extra > 0.001;
            widths.push((width + extra, extra));
            prev = a;
            other_prev = b;
        }
        if !raised {
            return false;
        }
        let mut sum = 0.;
        let mut delta = 0.;
        for ((width, extra), align) in widths.iter_mut().zip(&horizontal.align) {
            sum += *width;
            *width = sum;
            let shift = delta + *extra * align;
            delta += *extra;
            *extra = shift;
        }
        for cell in self.wrapped.iter_mut().flatten() {
            cell.line.x += widths[cell.column].1;
        }
        self.width = sum;
        widths.pop();
        self.dividers = widths.into_iter().map(|(x, _)| x).collect();
        true
    }
}
