//! CommonMark 2.2. Structural tabs stop at columns 4, 8, ... even
//! inside a list or quote. Never slice the source at a visual column.
//! A single tab can pay for part of a container and part of its child.

use super::{parse_list_marker, Container, ContainerKind, ListMarker};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Prefix {
    /// First byte after the consumed prefix, including any split tab.
    pub byte: usize,
    pub column: usize,
    /// Columns left from the tab immediately before byte.
    pub extra: usize,
}

impl Prefix {
    /// Consume up to limit indentation columns. Marker bytes themselves
    /// are ASCII, so advancing over those needs no Unicode conversion.
    #[inline]
    pub fn indent(mut self, bytes: &[u8], limit: usize) -> Self {
        let end = self.column + limit;
        if self.extra != 0 {
            let used = limit.min(self.extra);
            self.column += used;
            self.extra -= used;
        }
        while self.column < end {
            match bytes.get(self.byte) {
                Some(b' ') => self.column += 1,
                Some(b'\t') => {
                    let after = (self.column | 3) + 1;
                    self.column = after.min(end);
                    self.extra = after - self.column;
                }
                _ => break,
            }
            self.byte += 1;
        }
        self
    }

    /// A fourth column belongs to indented code or paragraph text.
    #[inline]
    pub fn marker(self, bytes: &[u8]) -> Option<Self> {
        let start = self.indent(bytes, 4);
        (start.column < self.column + 4).then_some(start)
    }

    /// Offset after the matching prefix when no marker spans are needed.
    pub fn content(line: &str, path: &[Container]) -> Self {
        Self::walk(line, path, |_, _, _, _| {})
    }

    /// Walk an indexed line without allocating a marker list. Continuations
    /// advance the cursor, but only explicit quotes and items have markers.
    pub fn walk(
        line: &str,
        path: &[Container],
        mut visit: impl FnMut(usize, Prefix, Prefix, Option<ListMarker>),
    ) -> Self {
        let mut pos = Self::default();
        let bytes = line.as_bytes();
        for (level, c) in path.iter().enumerate() {
            match c.kind {
                ContainerKind::BlockQuote => {
                    let Some((at, next)) = pos.quote(bytes) else {
                        break;
                    };
                    pos = next;
                    visit(level, at, pos, None);
                }
                ContainerKind::List { .. } => {
                    if let Some(next) = pos.continuation(bytes, *c) {
                        pos = next;
                        continue;
                    }
                    let Some(at) = pos.marker(bytes) else { break };
                    let Some(marker) = parse_list_marker(line, at) else {
                        break;
                    };
                    pos = marker.content;
                    visit(level, at, pos, Some(marker));
                }
            }
        }
        pos
    }

    #[inline]
    pub fn ascii(self, count: usize) -> Self {
        debug_assert_eq!(self.extra, 0);
        Self {
            byte: self.byte + count,
            column: self.column + count,
            extra: 0,
        }
    }

    #[inline]
    pub fn quote(self, bytes: &[u8]) -> Option<(Self, Self)> {
        let marker = self.marker(bytes)?;
        if bytes.get(marker.byte) != Some(&b'>') {
            return None;
        }
        Some((marker, marker.ascii(1).indent(bytes, 1)))
    }

    #[inline]
    pub fn continuation(self, bytes: &[u8], container: Container) -> Option<Self> {
        let width = usize::from(container.width);
        let content = self.indent(bytes, width);
        (content.column == self.column + width).then_some(content)
    }
}

impl Container {
    pub(crate) fn at(kind: ContainerKind, parent: Prefix, marker: Prefix, content: Prefix) -> Self {
        // At most three columns before a nine-digit ordered marker and
        // its punctuation, followed by at most four padding columns.
        let width = content.column - parent.column;
        debug_assert!((1..=17).contains(&width));
        Self {
            kind,
            marker_indent: marker.byte,
            content_indent: content.byte,
            width: width as u8,
            leading: (marker.column - parent.column) as u8,
        }
    }
}
