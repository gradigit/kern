//! Full-document match navigation without a range allocation per hit.
//!
//! A group of 128 equally spaced matches needs only a start and a stride.
//! When the pattern changes within a group we store byte gaps, and explicit
//! lengths only where the matched text differs in width from the query.
//! Group boundaries let a viewport jump in by source offset or result rank.

use std::{ops::Range, sync::OnceLock};

const GROUP: usize = 128;

#[derive(Clone, Debug)]
struct Group {
    start: usize,
    data: Data,
}

#[derive(Clone, Copy, Debug)]
enum Data {
    Stride(usize),
    Packed(usize),
}

#[derive(Clone, Debug)]
pub(super) struct Matches {
    width: usize,
    count: usize,
    end: usize,
    groups: Vec<Group>,
    deltas: Vec<u8>,
    // For API clients that explicitly request the entire contiguous slice.
    // The editor navigates and paints using indexed iterators.
    flat: OnceLock<Vec<Range<usize>>>,
}

impl PartialEq for Matches {
    fn eq(&self, other: &Self) -> bool {
        self.count == other.count && self.iter_from(0).eq(other.iter_from(0))
    }
}
impl Eq for Matches {}

impl Matches {
    pub(super) fn new(width: usize) -> Self {
        Self {
            width,
            count: 0,
            end: 0,
            groups: Vec::new(),
            deltas: Vec::new(),
            flat: OnceLock::new(),
        }
    }

    pub(super) fn push(&mut self, range: Range<usize>) {
        debug_assert!(self.flat.get().is_none());
        debug_assert!(range.start >= self.end && range.start < range.end);
        let index = self.count % GROUP;
        let width = range.len();
        let gap = range.start - self.end;
        self.count += 1;
        self.end = range.end;
        if index == 0 {
            let data = if width == self.width {
                Data::Stride(width)
            } else {
                let offset = self.deltas.len();
                encode_range(&mut self.deltas, 0, width, self.width);
                Data::Packed(offset)
            };
            self.groups.push(Group {
                start: range.start,
                data,
            });
            return;
        }
        let group = self.groups.last_mut().expect("group started");
        if let Data::Stride(stride) = group.data {
            if width == self.width {
                if index == 1 {
                    group.data = Data::Stride(gap + width);
                    return;
                }
                if gap == stride - self.width {
                    return;
                }
            }
            // Convert once. The prefix has constant spacing and width.
            group.data = Data::Packed(self.deltas.len());
            self.deltas.push(0);
            for _ in 1..index {
                encode(&mut self.deltas, (stride - self.width) << 1);
            }
        }
        encode_range(&mut self.deltas, gap, width, self.width);
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }
    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub(super) fn heap_bytes(&self) -> usize {
        self.groups.capacity() * std::mem::size_of::<Group>()
            + self.deltas.capacity()
            + self
                .flat
                .get()
                .map_or(0, |v| v.capacity() * std::mem::size_of::<Range<usize>>())
    }
    pub(super) fn as_slice(&self) -> &[Range<usize>] {
        self.flat.get_or_init(|| self.iter_from(0).collect())
    }

    pub(super) fn get(&self, index: usize) -> Option<Range<usize>> {
        self.iter_from(index).next()
    }

    pub(super) fn iter_from(&self, rank: usize) -> Iter<'_> {
        let rank = rank.min(self.count);
        let mut iter = Iter {
            matches: self,
            rank: rank - rank % GROUP,
            previous: 0,
            deltas: &[],
        };
        if rank != iter.rank {
            if matches!(self.groups[rank / GROUP].data, Data::Stride(_)) {
                iter.rank = rank;
            } else {
                for _ in 0..rank % GROUP {
                    iter.next();
                }
            }
        }
        iter
    }

    /// Return the rank of the first match whose start is at or past
    /// `offset`, or whose end is past `offset` for viewport clipping.
    pub(super) fn seek(&self, offset: usize, by_end: bool) -> usize {
        let group = self.groups.partition_point(|g| g.start < offset);
        if group == 0 {
            return 0;
        }
        let group = group - 1;
        let first = group * GROUP;
        let stop = (first + GROUP).min(self.count);
        let page = &self.groups[group];
        if let Data::Stride(stride) = page.data {
            let delta = offset - page.start;
            let skipped = if by_end {
                if delta < self.width {
                    0
                } else {
                    1 + (delta - self.width) / stride
                }
            } else {
                1 + (delta - 1) / stride
            };
            return first + skipped.min(stop - first);
        }
        first
            + self
                .iter_from(first)
                .take(stop - first)
                .take_while(|r| {
                    if by_end {
                        r.end <= offset
                    } else {
                        r.start < offset
                    }
                })
                .count()
    }
    pub(super) fn position(&self, range: Range<usize>) -> Option<usize> {
        let rank = self.seek(range.start, false);
        (self.get(rank) == Some(range)).then_some(rank)
    }
}

impl From<Vec<Range<usize>>> for Matches {
    fn from(list: Vec<Range<usize>>) -> Self {
        let mut matches = Self::new(list.first().map_or(0, Range::len));
        for item in list {
            matches.push(item);
        }
        matches
    }
}

pub(super) struct Iter<'a> {
    matches: &'a Matches,
    rank: usize,
    previous: usize,
    deltas: &'a [u8],
}

impl Iterator for Iter<'_> {
    type Item = Range<usize>;
    fn next(&mut self) -> Option<Self::Item> {
        let m = self.matches;
        if self.rank >= m.count {
            return None;
        }
        let page = &m.groups[self.rank / GROUP];
        let relative = self.rank % GROUP;
        self.rank += 1;
        match page.data {
            Data::Stride(step) => {
                let start = page.start + relative * step;
                Some(start..start + m.width)
            }
            Data::Packed(offset) => {
                if relative == 0 {
                    self.deltas = &m.deltas[offset..];
                    self.previous = page.start;
                }
                let value = decode(&mut self.deltas);
                let start = self.previous + (value >> 1);
                let width = if value & 1 == 0 {
                    m.width
                } else {
                    decode(&mut self.deltas)
                };
                self.previous = start + width;
                Some(start..self.previous)
            }
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.matches.count - self.rank;
        (n, Some(n))
    }
}
impl ExactSizeIterator for Iter<'_> {}

fn encode_range(dest: &mut Vec<u8>, gap: usize, width: usize, default: usize) {
    // Gaps are bounded by the source allocation, at most isize::MAX.
    let explicit = width != default;
    encode(dest, (gap << 1) | usize::from(explicit));
    if explicit {
        encode(dest, width);
    }
}
fn encode(dest: &mut Vec<u8>, mut value: usize) {
    while value >= 128 {
        dest.push((value as u8) | 128);
        value >>= 7;
    }
    dest.push(value as u8);
}
fn decode(input: &mut &[u8]) -> usize {
    let mut value = 0;
    let mut shift = 0;
    loop {
        let byte = input[0];
        *input = &input[1..];
        value |= usize::from(byte & 127) << shift;
        if byte < 128 {
            return value;
        }
        shift += 7;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_results_equal_the_full_slice_at_every_group_boundary() {
        for count in [0, 1, 2, 3, 126, 127, 128, 129, 255, 256, 257, 2048] {
            for mode in 0..6 {
                let mut index = Matches::new(3);
                let mut simple = Vec::new();
                let mut at = 0;
                for n in 0..count {
                    let (gap, width) = match mode {
                        0 => (0, 3),
                        1 => (1234, 3),
                        2 => (n % 16, if n % GROUP == 127 { 20000 } else { 3 }),
                        3 => (n % 9, if n % GROUP == 0 { 4 } else { 3 }),
                        4 => (if n % GROUP == 122 { 1 << 28 } else { 5 }, 3),
                        _ => (n * 139 % 1447, n * 47 % 12 + 1),
                    };
                    let start = at + gap;
                    at = start + width;
                    index.push(start..at);
                    simple.push(start..at);
                }
                assert_eq!(index.len(), count);
                assert_eq!(index.get(count), None);
                assert_eq!(index.get(usize::MAX), None);
                assert_eq!(index.seek(usize::MAX, true), count);
                assert_eq!(index.seek(usize::MAX, false), count);
                for (rank, r) in simple.iter().enumerate() {
                    assert_eq!(index.get(rank).as_ref(), Some(r));
                    assert_eq!(index.position(r.clone()), Some(rank));
                    for offset in [
                        r.start.saturating_sub(1),
                        r.start,
                        r.start + 1,
                        r.end - 1,
                        r.end,
                        r.end + 1,
                    ] {
                        assert_eq!(
                            index.seek(offset, true),
                            simple.partition_point(|m| m.end <= offset)
                        );
                        assert_eq!(
                            index.seek(offset, false),
                            simple.partition_point(|m| m.start < offset)
                        );
                    }
                }
                let before = index.clone();
                assert_eq!(index.as_slice(), simple);
                assert_eq!(before, index);
            }
        }
    }

    #[test]
    fn a_million_hits_stay_compact_during_random_access() {
        let mut index = Matches::new(1);
        for n in 0..1_000_000 {
            index.push(n..n + 1);
        }
        assert_eq!(index.get(998_765), Some(998_765..998_766));
        assert_eq!(index.seek(999_990, false), 999_990);
        assert!(index.heap_bytes() < 256 * 1024, "{}", index.heap_bytes());
        assert!(index.flat.get().is_none());
    }
}
