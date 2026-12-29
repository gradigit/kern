//! Extra baselines inside a single formula. Display offsets still describe
//! one atomic span, so copying, undo and caret navigation retain the entire
//! LaTeX source even when the formula occupies several visual rows.
use crate::layout::{merge_graphemes, push_text_atoms, Atom};
use crate::{Cluster, ShapeStyle, TextMetrics};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
};

/// One rendered row of the normalized text. Byte ranges are relative to
/// the display entry's normalized string.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaLine {
    /// Range in the normalized string.
    pub text: Range<usize>,
    /// Width of this row in device pixels.
    pub width: f32,
}

/// Shared layout and paint geometry in device pixels. A standalone
/// equation reserves a centered inset and room for the attachment label.
/// Inline equations have neither. Scaling follows document zoom and DPI.
#[derive(Debug, Clone, Copy)]
pub struct FormulaGeometry {
    /// Available width including horizontal padding.
    pub width: f32,
    /// Distance between successive row tops.
    pub leading: f32,
    /// Space above the first text row.
    pub top: f32,
    /// Space below the last text row.
    pub bottom: f32,
    /// Width available to the actual text.
    pub content: f32,
}

impl FormulaGeometry {
    /// Convert the available line width to the attachment's own size.
    pub fn new(width: f32, em: f32, style: ShapeStyle) -> Self {
        let width = width.max(1.);
        let leading = em * style.scale();
        if !style.math_panel {
            return Self {
                width,
                leading,
                top: 0.,
                bottom: 0.,
                content: width,
            };
        }
        let width = (width - em * 0.36).max(1.).min(em * 42.);
        Self {
            width,
            leading,
            top: em * 1.02,
            bottom: em * 0.6,
            content: (width - (em * 2.4).min(width * 0.35)).max(1.),
        }
    }
}

type Rows = Rc<[FormulaLine]>;
type Entries = HashMap<usize, Rows>;

/// One pointer per block. No allocation for ordinary one-line math.
#[derive(Debug, Default)]
pub(crate) struct Formulas(OnceCell<Box<RefCell<Entries>>>);

// Avoid an unbounded UTF-16 run in the platform shaper. A batch boundary
// never forces a visual break.
pub(crate) const BATCH: usize = 4096;

impl Formulas {
    pub fn clear(&mut self) {
        self.0.take();
    }
    pub fn rows(&self, source: usize) -> Option<Rows> {
        self.0.get()?.borrow().get(&source).cloned()
    }
    pub fn heap_bytes(&self) -> usize {
        self.0.get().map_or(0, |cache| {
            let entries = cache.borrow();
            std::mem::size_of::<Entries>()
                + entries.capacity() * std::mem::size_of::<(usize, Rows)>()
                + entries
                    .values()
                    .map(|rows| std::mem::size_of_val(rows.as_ref()))
                    .sum::<usize>()
        })
    }

    pub fn fit<M: TextMetrics>(
        &self,
        atom: &mut Atom,
        text: &str,
        style: ShapeStyle,
        width: f32,
        metrics: &M,
    ) -> bool {
        if !style.math_panel && text.len() <= BATCH && atom.advance <= width && !text.contains('\n')
        {
            return false;
        }
        let geometry = FormulaGeometry::new(width, metrics.line_height(), style);
        let width = geometry.content;
        let mut rows = Vec::new();
        let mut atoms = Vec::new();
        let mut clusters = Vec::new();
        let mut at = 0;
        for line in text.split('\n') {
            wrap(
                line,
                at,
                metrics,
                style,
                width,
                &mut atoms,
                &mut clusters,
                &mut rows,
            );
            at += line.len() + 1;
        }
        atom.advance = if style.math_panel {
            geometry.width
        } else {
            rows.iter().map(|r| r.width).fold(0., f32::max)
        };
        atom.widget_height = geometry.top + rows.len() as f32 * geometry.leading + geometry.bottom;
        self.0
            .get_or_init(Box::default)
            .borrow_mut()
            .insert(atom.source.start, rows.into());
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn wrap<M: TextMetrics>(
    text: &str,
    base: usize,
    metrics: &M,
    style: ShapeStyle,
    width: f32,
    atoms: &mut Vec<Atom>,
    clusters: &mut Vec<Cluster>,
    rows: &mut Vec<FormulaLine>,
) {
    let mut start = base;
    let mut x = 0.;
    let mut preferred = None;
    let mut offset = 0;
    let mut batch = |end: usize| {
        let slice = &text[offset..end];
        atoms.clear();
        push_text_atoms(atoms, slice, base + offset, 0, metrics, style, clusters);
        if !slice.is_ascii() {
            merge_graphemes(slice, base + offset, atoms, 0);
        }
        for atom in atoms.iter() {
            let pos = atom.source.start;
            if x + atom.advance > width && start < pos {
                if let Some((stop, advance)) = preferred.take() {
                    rows.push(FormulaLine {
                        text: start..stop,
                        width: advance,
                    });
                    x = (x - advance).max(0.);
                    start = stop;
                }
                if x + atom.advance > width && start < pos {
                    rows.push(FormulaLine {
                        text: start..pos,
                        width: x,
                    });
                    start = pos;
                    x = 0.;
                }
            }
            x += atom.advance;
            if matches!(
                text.as_bytes()[atom.source.end - base - 1],
                b' ' | b'+' | b'-' | b'=' | b',' | b';'
            ) {
                preferred = Some((atom.source.end, x));
            }
        }
        offset = end;
    };
    if text.len() > BATCH {
        if text.is_ascii() {
            for i in (BATCH..text.len()).step_by(BATCH) {
                batch(i);
            }
        } else {
            let mut next = BATCH;
            for i in kern_core::buffer::grapheme_starts(text) {
                if i >= next {
                    batch(i);
                    next = i + BATCH;
                }
            }
        }
    }
    batch(text.len());
    rows.push(FormulaLine {
        text: start..base + text.len(),
        width: x,
    });
}
