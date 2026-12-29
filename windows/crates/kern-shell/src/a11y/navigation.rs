//! UIA offsets count UTF-16 units. Locate the endpoints via the rope's
//! summary tree, then walk only the words or search range the client needs.
//! The string model in a11y.rs is the differential oracle.
use super::{visible::AccessibleText, RangeEndpoint, TextSpan, TextUnitKind as Unit};

impl AccessibleText {
    /// Character index of the beginning of the unit containing `at`.
    fn unit_start(&self, at: usize, unit: Unit) -> usize {
        let buffer = &self.buffer;
        match unit {
            Unit::Character => at,
            Unit::Line | Unit::Paragraph => {
                buffer.line_to_char(buffer.char_to_line(at)).unwrap_or(0)
            }
            Unit::Word | Unit::Format => {
                at - buffer
                    .snapshot()
                    .chars_at(at)
                    .reversed()
                    .take_while(|c| !c.is_whitespace())
                    .count()
            }
            Unit::Page | Unit::Document => 0,
        }
    }

    pub(crate) fn expand(&self, span: TextSpan, unit: Unit) -> TextSpan {
        let buffer = &self.buffer;
        let start = self.unit_start(buffer.utf16_to_char(span.start), unit);
        let end = match unit {
            Unit::Character => (start + 1).min(buffer.len_chars()),
            Unit::Line | Unit::Paragraph => buffer
                .line_to_char(buffer.char_to_line(start) + 1)
                .map_or(buffer.len_chars(), |next| next - 1),
            Unit::Word | Unit::Format => {
                start
                    + buffer
                        .snapshot()
                        .chars_at(start)
                        .take_while(|c| !c.is_whitespace())
                        .count()
            }
            Unit::Page | Unit::Document => buffer.len_chars(),
        };
        TextSpan::new(buffer.char_to_utf16(start), buffer.char_to_utf16(end))
    }

    pub(crate) fn move_span(&self, span: &mut TextSpan, unit: Unit, count: i32) -> i32 {
        span.move_with(
            count,
            |offset| {
                self.buffer
                    .char_to_utf16(self.unit_start(self.buffer.utf16_to_char(offset), unit))
            },
            |point, n| self.step(point, unit, n),
        )
    }

    pub(crate) fn move_endpoint(
        &self,
        span: &mut TextSpan,
        endpoint: RangeEndpoint,
        unit: Unit,
        count: i32,
    ) -> i32 {
        let (offset, moved) = self.step(span.endpoint(endpoint), unit, count);
        span.set_endpoint(endpoint, offset);
        moved
    }

    fn step(&self, offset: usize, unit: Unit, count: i32) -> (usize, i32) {
        let buffer = &self.buffer;
        let at = buffer.utf16_to_char(offset);
        let len = buffer.len_chars();
        let n = count.unsigned_abs() as usize;
        let forward = count > 0;
        let (to, steps) = if n == 0 || (if forward { at == len } else { at == 0 }) {
            (at, 0)
        } else {
            match unit {
                Unit::Character if forward => {
                    let steps = (len - at).min(n);
                    (at + steps, steps)
                }
                Unit::Character => {
                    let steps = at.min(n);
                    (at - steps, steps)
                }
                Unit::Line | Unit::Paragraph => {
                    let line = buffer.char_to_line(at);
                    if forward {
                        // EOF is an extra stop on a final unterminated line.
                        if let Some(pos) = buffer.line_to_char(line + n) {
                            (pos, n)
                        } else {
                            let last = buffer.len_lines() - 1;
                            let extra = usize::from(buffer.line_to_char(last) != Some(len));
                            (len, last - line + extra)
                        }
                    } else {
                        let stops = line + usize::from(buffer.line_to_char(line) != Some(at));
                        let steps = stops.min(n);
                        (buffer.line_to_char(stops - steps).unwrap_or(0), steps)
                    }
                }
                Unit::Page | Unit::Document => (if forward { len } else { 0 }, 1),
                Unit::Word | Unit::Format => {
                    let rope = buffer.snapshot();
                    let mut iter = rope.chars_at(at);
                    if !forward {
                        iter.reverse();
                    }
                    let mut chars = iter.peekable();
                    let mut distance = 0;
                    let mut steps = 0;
                    // Forward consumes the word and following whitespace.
                    // Reverse consumes the whitespace and preceding word.
                    while steps < n && chars.peek().is_some() {
                        for space in [!forward, forward] {
                            while chars.next_if(|c| c.is_whitespace() == space).is_some() {
                                distance += 1;
                            }
                        }
                        steps += 1;
                    }
                    (
                        if forward {
                            at + distance
                        } else {
                            at - distance
                        },
                        steps,
                    )
                }
            }
        };
        // Only a negative count can request 2^31 steps.
        let moved = if forward {
            steps as i32
        } else {
            -(steps as i64) as i32
        };
        (buffer.char_to_utf16(to), moved)
    }

    /// Search bytewise because ASCII folding leaves UTF-8 boundaries intact.
    /// Walk the rope from the requested end, including overlapping matches.
    pub(crate) fn find(
        &self,
        within: TextSpan,
        needle: &str,
        backward: bool,
        ignore_case: bool,
    ) -> Option<TextSpan> {
        let within = within.normalized();
        let buffer = &self.buffer;
        let start = buffer.utf16_to_char(within.start);
        let end = buffer.utf16_to_char(within.end);
        let rope = buffer.snapshot();
        let hay = rope.slice(start..end);
        if needle.is_empty() || needle.len() > hay.len_bytes() {
            return None;
        }
        let mut pattern = needle.as_bytes().to_vec();
        if ignore_case {
            pattern.make_ascii_lowercase();
        }
        let mut bytes = if backward {
            pattern.reverse();
            hay.bytes_at(hay.len_bytes()).reversed()
        } else {
            hay.bytes()
        };
        // A failure table sized by the query prevents repeated partial
        // matches from turning a search for e.g. aaaaab into a rescan.
        let mut prefix = vec![0; pattern.len()];
        let mut matched = 0;
        for i in 1..pattern.len() {
            while matched > 0 && pattern[matched] != pattern[i] {
                matched = prefix[matched - 1];
            }
            matched += usize::from(pattern[matched] == pattern[i]);
            prefix[i] = matched;
        }
        let mut matched = 0;
        let last = bytes.position(|c| {
            let c = if ignore_case {
                c.to_ascii_lowercase()
            } else {
                c
            };
            while matched > 0 && pattern[matched] != c {
                matched = prefix[matched - 1];
            }
            matched += usize::from(pattern[matched] == c);
            matched == pattern.len()
        })?;
        let byte = if backward {
            hay.len_bytes() - last - 1
        } else {
            last + 1 - needle.len()
        };
        let delta = hay.char_to_utf16_cu(hay.byte_to_char(byte));
        let from = within.start + delta;
        Some(TextSpan::new(from, from + needle.encode_utf16().count()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::find_text;
    use kern_core::TextBuffer;

    #[test]
    fn range_movement_and_expansion_match_the_flat_model() {
        let units = [
            Unit::Character,
            Unit::Format,
            Unit::Word,
            Unit::Line,
            Unit::Paragraph,
            Unit::Page,
            Unit::Document,
        ];
        for raw in [
            "",
            "\n",
            "a",
            "\n\n\n",
            "\r\n \t🙂élan 한👨‍👧\u{3000}.\n\néç\n",
            "🙂a\t🙂\ng hi   끝",
        ] {
            let text = AccessibleText::new(&TextBuffer::from_text(raw));
            let len = text.document().end;
            for i in 0..=len + 1 {
                for j in [0, i, len + 1] {
                    let span = TextSpan::new(i, j);
                    for unit in units {
                        let mut expected = span;
                        expected.expand_to_unit(raw, unit);
                        assert_eq!(
                            text.expand(span, unit),
                            expected,
                            "{raw:?} {unit:?} {span:?}"
                        );
                        for n in [i32::MIN, -3, -1, 0, 1, 2, i32::MAX] {
                            let (mut a, mut b) = (span, span);
                            let x = a.move_by_unit(raw, unit, n);
                            let y = text.move_span(&mut b, unit, n);
                            assert_eq!((b, y), (a, x), "{raw:?} {unit:?} {span:?} {n}");
                            for endpoint in [RangeEndpoint::Start, RangeEndpoint::End] {
                                let (mut a, mut b) = (span, span);
                                let x = a.move_endpoint_by_unit(raw, endpoint, unit, n);
                                let y = text.move_endpoint(&mut b, endpoint, unit, n);
                                assert_eq!(
                                    (b, y),
                                    (a, x),
                                    "{raw:?} {endpoint:?} {unit:?} {span:?} {n}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn find_from_either_end_matches_across_leaves_within_utf16_bounds() {
        let repeated = "a".repeat(2048);
        let raw = format!("aB🙂Áá {repeated}B 한 {repeated}b🙂ab");
        let text = AccessibleText::new(&TextBuffer::from_text(&raw));
        let len = text.document().end;
        for i in [0, 1, 3, 130, 2048, len - 3, len + 10] {
            for j in [1, len - 4, len, len + 10] {
                let span = TextSpan::new(i, j);
                for needle in ["", "aa", "aB", "🙂", "á", "한 a", "b🙂A", "ABC", &repeated] {
                    for (back, fold) in [(false, false), (true, false), (true, true), (false, true)]
                    {
                        assert_eq!(
                            text.find(span, needle, back, fold),
                            find_text(&raw, span, needle, back, fold),
                            "{span:?} {needle:?} {back} {fold}"
                        );
                    }
                }
            }
        }
    }
}
