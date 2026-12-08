//! Caret and selection positions.

use std::ops::Range;

use kern_core::Affinity;

/// A caret position: an absolute source byte offset plus the affinity that
/// disambiguates collapsed display runs.
///
/// The offset is always a char boundary of the document (edits and setters
/// normalize it). The affinity is the display map's: at a hidden run (or the
/// line a source offset has no display offset of its own) [`Affinity::Before`]
/// means the caret is on the small side of the collapsed run and
/// [`Affinity::After`] on the large one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Caret {
    /// Absolute UTF-8 byte offset into the document.
    pub offset: usize,
    /// Which side of a collapsed display run the caret is on.
    pub affinity: Affinity,
}

impl Caret {
    /// A caret at `offset` with `affinity`.
    pub fn new(offset: usize, affinity: Affinity) -> Self {
        Self { offset, affinity }
    }

    /// A caret at `offset` with [`Affinity::Before`].
    pub fn before(offset: usize) -> Self {
        Self::new(offset, Affinity::Before)
    }

    /// A caret at `offset` with [`Affinity::After`].
    pub fn after(offset: usize) -> Self {
        Self::new(offset, Affinity::After)
    }
}

/// A selection: the fixed anchor and the moving head.
///
/// The caret the user edits at is always the head; the anchor only remembers
/// where the selection started. Both ends keep their own affinity, so a
/// selection can cover a hidden run exactly ([`Selection::range`] orders by
/// source offset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Selection {
    /// Where the selection started.
    pub anchor: Caret,
    /// Where the selection currently ends (the caret).
    pub head: Caret,
}

impl Selection {
    /// A collapsed selection at `caret`.
    pub fn caret(caret: Caret) -> Self {
        Self {
            anchor: caret,
            head: caret,
        }
    }

    /// A selection from `anchor` to `head`.
    pub fn new(anchor: Caret, head: Caret) -> Self {
        Self { anchor, head }
    }

    /// Whether both ends are at the same source offset.
    ///
    /// Affinity is ignored: it only decides which side of a collapsed display
    /// run the caret is on, not whether source is selected.
    pub fn is_collapsed(&self) -> bool {
        self.anchor.offset == self.head.offset
    }

    /// The selected source range, ordered (empty when collapsed).
    pub fn range(&self) -> Range<usize> {
        let (start, end) = if self.anchor.offset <= self.head.offset {
            (self.anchor.offset, self.head.offset)
        } else {
            (self.head.offset, self.anchor.offset)
        };
        start..end
    }

    /// The caret at the start of the selected range (with its affinity).
    pub fn start(&self) -> Caret {
        if self.anchor.offset <= self.head.offset {
            self.anchor
        } else {
            self.head
        }
    }

    /// The caret at the end of the selected range (with its affinity).
    pub fn end(&self) -> Caret {
        if self.anchor.offset <= self.head.offset {
            self.head
        } else {
            self.anchor
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_orders_its_ends() {
        let selection = Selection::new(Caret::after(7), Caret::before(3));
        assert_eq!(selection.range(), 3..7);
        assert_eq!(selection.start(), Caret::before(3));
        assert_eq!(selection.end(), Caret::after(7));
        assert!(!selection.is_collapsed());

        let selection = Selection::new(Caret::before(3), Caret::after(3));
        assert!(selection.is_collapsed(), "affinity does not make a range");
        assert_eq!(selection.range(), 3..3);
    }
}
