//! Chunk boundaries are between complete logical blocks. Unchanged chunks
//! share the visible bytes and both compressed maps across editor revisions.
//! Rebase their coordinates as each iterator reads them.
use super::{Markup, Part, Projection};
use std::{borrow::Cow, ops::Range, sync::Arc};

#[derive(Debug, Default)]
pub(super) struct Sections {
    pub pages: Vec<Section>,
    pub len: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Section {
    pub blocks: Range<usize>,
    pub source: Range<usize>,
    pub offset: usize,
    // The packed map contains the original absolute source coordinates.
    pub origin: usize,
    pub data: Arc<Projection>,
}

impl Section {
    pub fn new(blocks: Range<usize>, source: Range<usize>, mut data: Projection) -> Self {
        data.text.shrink_to_fit();
        data.parts.bytes.shrink_to_fit();
        data.markup.bytes.shrink_to_fit();
        Self {
            blocks,
            offset: 0,
            origin: source.start,
            source,
            data: Arc::new(data),
        }
    }

    pub fn byte(&self, at: usize) -> usize {
        (at - self.origin) + self.source.start
    }

    fn part(&self, mut part: Part) -> Part {
        part.offset += self.offset;
        part.source = self.byte(part.source);
        if part.atom_end != 0 {
            part.atom_end = self.byte(part.atom_end);
        }
        part
    }

    fn markers(&self) -> impl Iterator<Item = Markup> + '_ {
        self.data.markup.iter().map(|mut m| {
            m.outer = self.byte(m.outer.start)..self.byte(m.outer.end);
            m.body = self.byte(m.body.start)..self.byte(m.body.end);
            m
        })
    }
}

impl Projection {
    pub fn identity(&self, source: &Range<usize>) -> bool {
        self.text.len() == source.len()
            && self.parts.last().map_or(true, |last| {
                last.offset == 0 && last.source == source.start && last.atom_end == 0
            })
    }

    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        let mut text = self.text.as_str();
        std::iter::from_fn(move || {
            if text.is_empty() {
                return None;
            }
            let mut n = text.len().min(8192);
            while !text.is_char_boundary(n) {
                n -= 1;
            }
            let (chunk, rest) = text.split_at(n);
            text = rest;
            Some(chunk)
        })
    }
}

impl Sections {
    pub fn push(&mut self, mut section: Section) {
        section.offset = self.len;
        self.len += section.data.text.len();
        self.pages.push(section);
    }

    pub fn identity(&self) -> bool {
        self.pages.iter().all(|page| {
            page.data
                .identity(&(page.origin..page.origin + page.source.len()))
        })
    }

    pub fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        // Restore the single continuous run across an artificial split.
        // A literal match crossing a split must not become a partial token.
        let mut last: Option<Part> = None;
        self.pages
            .iter()
            .flat_map(|s| s.data.parts.iter().map(move |p| s.part(p)))
            .filter(move |p| {
                if last.is_some_and(|prev| {
                    prev.atom_end == 0
                        && p.atom_end == 0
                        && prev.source + (p.offset - prev.offset) == p.source
                }) {
                    return false;
                }
                last = Some(*p);
                true
            })
    }

    pub fn markup(&self) -> impl Iterator<Item = Markup> + '_ {
        self.pages.iter().flat_map(Section::markers)
    }

    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.pages.iter().flat_map(|s| s.data.chunks())
    }

    pub fn text(&self, range: Range<usize>) -> Option<Cow<'_, str>> {
        if range.is_empty() {
            return Some(Cow::Borrowed(""));
        }
        let start = self
            .pages
            .partition_point(|s| s.offset + s.data.text.len() <= range.start);
        let first = self.pages.get(start)?;
        if let Some(text) = first
            .data
            .text
            .get(range.start - first.offset..range.end - first.offset)
        {
            return Some(Cow::Borrowed(text));
        }
        let mut out = String::with_capacity(range.len());
        for s in &self.pages[start..] {
            let a = range.start.saturating_sub(s.offset);
            let b = (range.end - s.offset).min(s.data.text.len());
            out.push_str(s.data.text.get(a..b)?);
            if s.offset + b == range.end {
                return Some(Cow::Owned(out));
            }
        }
        None
    }

    pub fn bytes(&self) -> usize {
        self.pages.capacity() * std::mem::size_of::<Section>()
            + self
                .pages
                .iter()
                .map(|s| {
                    let v = &s.data;
                    std::mem::size_of::<Projection>()
                        + v.text.capacity()
                        + v.parts.bytes.capacity()
                        + v.markup.bytes.capacity()
                        + v.last_query.bytes()
                })
                .sum::<usize>()
    }
}

impl PartialEq for Sections {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .chunks()
                .flat_map(str::bytes)
                .eq(other.chunks().flat_map(str::bytes))
            && self.parts().eq(other.parts())
            && self.markup().eq(other.markup())
    }
}
