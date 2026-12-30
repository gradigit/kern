//! Resolve directions once per hard line, before wrapping. Source and
//! display offsets stay logical. Only positions change in visual order.
use crate::layout::{Atom, AtomKind};
use crate::{LineStop, StopAffinity};
use unicode_bidi::{bidi_class, BidiClass, Level, ParagraphBidiInfo};

/// A left-to-right paragraph with embedded RTL runs must still reorder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Flow {
    #[default]
    Plain,
    Mixed,
    Rtl,
}

impl Flow {
    pub(crate) fn offset(self, column: f32, width: f32) -> f32 {
        if self == Self::Rtl && column.is_finite() {
            (column - width).max(0.)
        } else {
            0.
        }
    }
}

// Fits in the atom's alignment padding on x64.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Embedding {
    pub(crate) flow: Flow,
    level: u8,
    reset_at_end: bool,
}

pub(crate) fn needs_resolution(text: &str) -> bool {
    use BidiClass::*;
    text.chars().any(|ch| {
        ch >= '\u{590}'
            && matches!(
                bidi_class(ch),
                R | AL | AN | RLE | RLO | RLI | LRO | LRE | LRI | FSI
            )
    })
}

/// Omit hidden Markdown and represent atomic objects by one neutral.
/// Called again per cell for a table row with directional text.
pub(crate) fn resolve(atoms: &mut [Atom], source: &str, base: usize) {
    use BidiClass::*;
    let mut text = String::with_capacity(atoms.len());
    for atom in atoms.iter() {
        match atom.kind {
            AtomKind::Hidden => {}
            AtomKind::Math | AtomKind::Widget => text.push('\u{fffc}'),
            AtomKind::CellBreak => text.push('\t'),
            AtomKind::Text | AtomKind::Tab => {
                text.push_str(&source[atom.source.start - base..atom.source.end - base]);
            }
        }
    }
    let paragraph = ParagraphBidiInfo::new(&text, None);
    if paragraph.is_pure_ltr {
        for atom in atoms {
            atom.bidi = Embedding::default();
        }
        return;
    }
    let flow = if paragraph.paragraph_level.is_rtl() {
        Flow::Rtl
    } else {
        Flow::Mixed
    };
    // Handle segment separators and explicit formatting in a single walk.
    // Calling reordered_levels per wrap would copy the whole paragraph.
    let levels = paragraph.reordered_levels(0..text.len());
    let mut i = 0;
    for atom in atoms {
        if atom.kind == AtomKind::Hidden {
            atom.bidi = Embedding {
                flow,
                ..Embedding::default()
            };
            continue;
        }
        atom.bidi = Embedding {
            flow,
            level: levels[i].number(),
            reset_at_end: matches!(
                paragraph.original_classes[i],
                WS | FSI | LRI | RLI | PDI | RLE | LRE | RLO | LRO | PDF | BN
            ),
        };
        i += match atom.kind {
            AtomKind::CellBreak => 1,
            AtomKind::Math | AtomKind::Widget => '\u{fffc}'.len_utf8(),
            _ => atom.source.len(),
        };
    }
    debug_assert_eq!(i, text.len());
}

/// UAX #9 L1 and L2 on whole shaped clusters. Give a logical junction
/// two caret edges when its preceding and following runs do not touch.
pub(crate) fn position(
    stops: Vec<LineStop>,
    atoms: &[Atom],
    flow: Flow,
    content_end: usize,
) -> Vec<LineStop> {
    let visible = atoms.iter().filter(|a| !a.display.is_empty());
    let mut levels: Vec<_> = visible
        .clone()
        .map(|a| Level::new(a.bidi.level).unwrap())
        .collect();
    if levels.is_empty() {
        return stops;
    }
    let rtl = flow == Flow::Rtl;
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    for (atom, level) in visible.rev().zip(levels.iter_mut().rev()) {
        if !atom.bidi.reset_at_end {
            break;
        }
        *level = base;
    }

    // Advances were measured in logical order, including tab stops.
    let mut edges: Vec<_> = stops
        .windows(2)
        .filter(|s| s[0].display != s[1].display && s[0].display < content_end)
        .map(|s| (s[1].x - s[0].x, 0.0))
        .collect();
    debug_assert_eq!(levels.len(), edges.len());
    let mut width = 0.;
    for i in ParagraphBidiInfo::reorder_visual(&levels) {
        let left = width;
        width += edges[i].0;
        edges[i] = if levels[i].is_rtl() {
            (width, left)
        } else {
            (left, width)
        };
    }
    let (start, end) = if rtl { (width, 0.) } else { (0., width) };
    let mut result = Vec::with_capacity(stops.len() + 4);
    let mut prev = start;
    let mut i = 0;
    let mut edges = edges.into_iter();
    while i < stops.len() {
        let first = stops[i];
        let (next, trailing) = edges.next().unwrap_or((end, end));
        i += 1;
        let last = if stops.get(i).is_some_and(|s| s.display == first.display) {
            i += 1;
            stops[i - 1]
        } else {
            first
        };
        if prev == next && first.source == last.source {
            result.push(LineStop { x: prev, ..first });
        } else {
            result.push(LineStop {
                x: prev,
                affinity: StopAffinity::Before,
                ..first
            });
            result.push(LineStop {
                x: next,
                affinity: StopAffinity::After,
                ..last
            });
        }
        prev = trailing;
    }
    result
}
