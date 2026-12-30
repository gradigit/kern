//! Search, highlight and replace walk the Markdown in order. Most offsets
//! differ by a few bytes. Record the distances without narrowing document
//! positions, with an independent cursor per reader. Each section retains
//! its original absolute source positions until a cursor consumes them.
use super::super::index::{decode, encode};
use super::{replacement::Markup, Part};

#[derive(Debug, Default, PartialEq)]
pub(super) struct Parts {
    last: Option<Part>,
    pub bytes: Vec<u8>,
}

impl Parts {
    pub fn last(&self) -> Option<Part> {
        self.last
    }

    pub fn push(&mut self, p: Part) {
        let previous = self.last.unwrap_or_default();
        // A display string cannot exceed isize::MAX, so this extra bit fits.
        encode(
            &mut self.bytes,
            ((p.offset - previous.offset) << 1) | usize::from(p.atom_end != 0),
        );
        encode(&mut self.bytes, p.source - previous.source);
        if p.atom_end != 0 {
            encode(&mut self.bytes, p.atom_end - p.source);
        }
        self.last = Some(p);
    }
    pub fn iter(&self) -> Offsets<'_> {
        Offsets {
            bytes: &self.bytes,
            last: Part::default(),
        }
    }
}

pub(super) struct Offsets<'a> {
    bytes: &'a [u8],
    last: Part,
}
impl Iterator for Offsets<'_> {
    type Item = Part;
    fn next(&mut self) -> Option<Part> {
        if self.bytes.is_empty() {
            return None;
        }
        let tag = decode(&mut self.bytes);
        self.last.offset += tag >> 1;
        self.last.source += decode(&mut self.bytes);
        self.last.atom_end = if tag & 1 != 0 {
            self.last.source + decode(&mut self.bytes)
        } else {
            0
        };
        Some(self.last)
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Markers {
    last: usize,
    pub bytes: Vec<u8>,
}

impl Markers {
    pub fn push(&mut self, p: &Markup) {
        encode(&mut self.bytes, p.outer.start - self.last);
        encode(&mut self.bytes, p.body.start - p.outer.start);
        encode(&mut self.bytes, p.body.len());
        encode(&mut self.bytes, p.outer.end - p.body.end);
        self.bytes
            .push(u8::from(p.flanking) << 1 | u8::from(p.escape));
        self.last = p.outer.start;
    }

    pub fn iter(&self) -> MarkersIter<'_> {
        MarkersIter {
            bytes: &self.bytes,
            last: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct MarkersIter<'a> {
    bytes: &'a [u8],
    last: usize,
}

impl Iterator for MarkersIter<'_> {
    type Item = Markup;
    fn next(&mut self) -> Option<Markup> {
        if self.bytes.is_empty() {
            return None;
        }
        self.last += decode(&mut self.bytes);
        let start = self.last + decode(&mut self.bytes);
        let end = start + decode(&mut self.bytes);
        let outer = self.last..end + decode(&mut self.bytes);
        let (&flags, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(Markup {
            outer,
            body: start..end,
            escape: flags & 1 != 0,
            flanking: flags & 2 != 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offsets_keep_long_runs_arbitrary_width_commands_and_continuity() {
        use super::super::{sections::Section, Projection, Sections};
        let mut out = Parts::default();
        out.push(Part {
            offset: 0,
            source: 3,
            atom_end: 0,
        });
        let mut next = Parts::default();
        next.push(Part {
            offset: 0,
            source: 200_003,
            atom_end: 0,
        });
        next.push(Part {
            offset: 33_000,
            source: 240_000,
            atom_end: 300_000,
        });
        next.push(Part {
            offset: 33_004,
            source: 300_008,
            atom_end: 0,
        });
        let mut pages = Sections::default();
        pages.push(Section::new(
            0..1,
            0..200_003,
            Projection {
                text: "a".repeat(200_000),
                parts: out,
                ..Projection::default()
            },
        ));
        pages.push(Section::new(
            1..2,
            200_003..300_010,
            Projection {
                text: "b".repeat(33_006),
                parts: next,
                ..Projection::default()
            },
        ));
        assert_eq!(
            pages.parts().collect::<Vec<_>>(),
            [
                Part {
                    offset: 0,
                    source: 3,
                    atom_end: 0
                },
                Part {
                    offset: 233_000,
                    source: 240_000,
                    atom_end: 300_000
                },
                Part {
                    offset: 233_004,
                    source: 300_008,
                    atom_end: 0
                },
            ]
        );
        let mut runs = Markers::default();
        let mut expected = vec![];
        for n in [0, 1, 127, 128, 65535, 65536, usize::MAX / 4] {
            for (i, flags) in (0..4).enumerate() {
                let m = Markup {
                    outer: n..n + 80000 - i,
                    body: n + 1..n + 2345 - i,
                    flanking: flags & 2 != 0,
                    escape: flags & 1 != 0,
                };
                runs.push(&m);
                expected.push(m);
            }
        }
        assert_eq!(runs.iter().collect::<Vec<_>>(), expected);
    }
}
