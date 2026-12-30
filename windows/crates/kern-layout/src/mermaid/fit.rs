//! Spend horizontal space on the longest words before reducing label height.

use super::*;

/// A straight arrowhead extends just over six pixels. A bent route
/// approaches the destination from halfway across the gap.
const SHORT_GAP: f32 = 8.0;
const NARROW_PAD: f32 = 2.0;
const NARROW_MIN: f32 = 16.0;

pub(super) struct Fit<'a, M: ?Sized> {
    pub(super) diagram: &'a Diagram,
    pub(super) metrics: &'a M,
    pub(super) sizes: &'a mut [(f32, f32)],
    pub(super) lines: &'a mut [Vec<String>],
    pub(super) line_height: f32,
    pub(super) width: f32,
}

impl<M: TextMetrics + ?Sized> Fit<'_, M> {
    /// A horizontal flow shares a width limit across all nodes in a column.
    pub(super) fn columns(&mut self, layers: &[Vec<usize>], gaps: &mut [f32]) {
        let natural: f32 = layers
            .iter()
            .map(|layer| layer.iter().map(|&i| self.sizes[i].0).fold(0., f32::max))
            .sum();
        let available = self.width - gaps.iter().sum::<f32>();
        if natural <= available {
            return;
        }
        let count = layers.len() as f32;
        let narrow = available + (RANK_GAP - 24.) * (gaps.len() as f32) < MIN_NODE_WIDTH * count;
        let saving = |(i, &gap): (usize, &f32)| {
            let clearance = if !narrow || gap > RANK_GAP {
                24.
            } else if layers[i].len() == 1 && layers[i + 1].len() == 1 {
                SHORT_GAP
            } else {
                2. * SHORT_GAP
            };
            RANK_GAP - clearance
        };
        let available = available + gaps.iter().enumerate().map(saving).sum::<f32>();
        if available < NARROW_MIN * count {
            return;
        }
        let mut widths: Vec<_> = layers
            .iter()
            .map(|layer| {
                layer
                    .iter()
                    .map(|&i| self.preferred(i, narrow))
                    .fold(0., f32::max)
            })
            .collect();
        // Put up to half the unused space back into the connectors.
        let spare = (available - widths.iter().sum::<f32>()).max(0.);
        let extra = if narrow && !gaps.is_empty() {
            (spare * 0.5 / gaps.len() as f32).min(6.)
        } else {
            0.
        };
        for (i, gap) in gaps.iter_mut().enumerate() {
            *gap += extra - saving((i, gap));
        }
        distribute(&mut widths, available - extra * gaps.len() as f32);
        for (layer, width) in layers.iter().zip(widths) {
            for &i in layer {
                self.reflow(i, width, narrow);
            }
        }
    }

    /// A vertical flow fits sibling rows independently. Each connector
    /// label keeps the slot beside its own node even when that node wraps.
    pub(super) fn row(&mut self, layer: &[usize], slots: &mut [f32]) {
        let available = self.width - NODE_GAP * layer.len().saturating_sub(1) as f32;
        let natural: f32 = layer.iter().map(|&i| slots[i].max(self.sizes[i].0)).sum();
        if natural > available && available >= NARROW_MIN * layer.len() as f32 {
            let narrow = available < MIN_NODE_WIDTH * layer.len() as f32;
            let mut widths: Vec<_> = layer
                .iter()
                .map(|&i| self.preferred(i, narrow).max(slots[i]))
                .collect();
            distribute(&mut widths, available);
            for (&i, width) in layer.iter().zip(widths) {
                self.reflow(i, width.max(slots[i]), narrow);
            }
        }
        for &i in layer {
            slots[i] = slots[i].max(self.sizes[i].0);
        }
    }

    fn preferred(&self, i: usize, narrow: bool) -> f32 {
        let node = &self.diagram.nodes[i];
        let widest = node
            .label
            .split_whitespace()
            .flat_map(|word| word.split_inclusive('-'))
            .map(|part| text_advance(self.metrics, part))
            .fold(0., f32::max);
        let minimum = if narrow { NARROW_MIN } else { MIN_NODE_WIDTH };
        (widest + 2. * padding(node.shape, narrow)).max(minimum)
    }

    fn reflow(&mut self, i: usize, width: f32, narrow: bool) {
        if self.sizes[i].0 <= width {
            return;
        }
        let node = &self.diagram.nodes[i];
        let budget = (width - 2. * padding(node.shape, narrow)).max(1.);
        let lines = wrap_label(self.metrics, &node.label, budget);
        let factor = if node.shape == NodeShape::Diamond {
            2.5
        } else {
            1.
        };
        let height = lines.len() as f32 * self.line_height * factor + 2. * NODE_PAD_Y;
        self.sizes[i] = (width, height.max(MIN_NODE_HEIGHT));
        self.lines[i] = lines;
    }
}

fn padding(shape: NodeShape, narrow: bool) -> f32 {
    match (shape, narrow) {
        (NodeShape::Diamond, false) => NODE_PAD_X,
        (NodeShape::Diamond, true) | (_, false) => 6.,
        (_, true) => NARROW_PAD,
    }
}

/// Split spare space evenly. If some words must wrap, keep short labels
/// whole and give their unused space to longer labels.
fn distribute(widths: &mut [f32], available: f32) {
    let count = widths.len() as f32;
    let spare = available - widths.iter().sum::<f32>();
    if spare >= 0. {
        for w in widths {
            *w += spare / count;
        }
        return;
    }
    let share = available / count;
    let mut excess = 0.;
    let mut unused = 0.;
    for &w in widths.iter() {
        excess += (w - share).max(0.);
        unused += (share - w).max(0.);
    }
    let ratio = if excess > 0. { unused / excess } else { 0. };
    for w in widths {
        if *w > share {
            *w = share + (*w - share) * ratio;
        }
    }
}
