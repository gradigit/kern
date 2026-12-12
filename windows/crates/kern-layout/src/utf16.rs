//! UTF-16 cluster maps: a shaping backend's units converted to the core's
//! UTF-8 char ranges.
//!
//! A text-shaping backend reports clusters in its own units. DirectWrite (and
//! every UTF-16 API) reports one cluster start per glyph as a UTF-16 code unit
//! offset, with the glyph's advance next to it; the core addresses text in
//! UTF-8 bytes. [`clusters_from_utf16`] is the one place where the two unit
//! systems meet:
//!
//! - a UTF-16 offset that is a char boundary maps to the byte offset of that
//!   char;
//! - an offset strictly inside a surrogate pair is an error
//!   ([`ClusterError::InsideSurrogate`]): a cluster may not start between the
//!   halves of an astral char;
//! - offsets past the text, a map that does not start at 0, a decreasing map
//!   and a non-finite or negative advance are errors, each with its own
//!   variant;
//! - entries that share an offset are one cluster: they are merged and their
//!   advances summed, because a shaper emits one entry per glyph, not per
//!   cluster (a base and its mark, a ligature).

use crate::metrics::Cluster;

/// One entry of a shaping backend's UTF-16 cluster map: a glyph's cluster
/// start (a UTF-16 code unit offset into the run) and its advance in pixels.
///
/// Several entries may share one offset; [`clusters_from_utf16`] merges them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Utf16Cluster {
    /// UTF-16 code unit offset of the cluster this entry belongs to.
    pub offset: u32,
    /// Advance of this entry (one glyph) in pixels.
    pub advance: f32,
}

impl Utf16Cluster {
    /// An entry at `offset` with `advance`.
    pub const fn new(offset: u32, advance: f32) -> Self {
        Self { offset, advance }
    }
}

impl From<(u32, f32)> for Utf16Cluster {
    fn from((offset, advance): (u32, f32)) -> Self {
        Self { offset, advance }
    }
}

/// Why a UTF-16 cluster map could not be converted to UTF-8 char ranges.
///
/// One variant per failure, so a caller (or a test) can tell a corrupt map
/// from a bidi reorder from a backend bug.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClusterError {
    /// An offset lies strictly between the two code units of a surrogate
    /// pair (inside an astral char).
    InsideSurrogate {
        /// Entry index in the cluster map.
        index: usize,
        /// The offending UTF-16 offset.
        offset: u32,
    },
    /// An offset is not a char boundary of the text for a reason other than a
    /// surrogate interior.
    ///
    /// Unreachable for `&str` text (every in-range offset is a boundary or a
    /// surrogate interior); the variant exists so a future UTF-16-backed text
    /// cannot be silently mis-mapped.
    NotABoundary {
        /// Entry index in the cluster map.
        index: usize,
        /// The offending UTF-16 offset.
        offset: u32,
    },
    /// An offset is smaller than the previous entry's: not logical order.
    NotMonotonic {
        /// Entry index in the cluster map.
        index: usize,
        /// The previous entry's offset.
        previous: u32,
        /// The offending UTF-16 offset.
        offset: u32,
    },
    /// An offset is past the text's UTF-16 length.
    OutOfRange {
        /// Entry index in the cluster map.
        index: usize,
        /// The offending UTF-16 offset.
        offset: u32,
        /// UTF-16 length of the text.
        utf16_len: usize,
    },
    /// The map does not tile the text from its start: it is empty for
    /// non-empty text, or its first offset is not 0.
    IncompleteTiling {
        /// The first offset, `None` when the map is empty.
        first: Option<u32>,
        /// UTF-16 length of the text.
        utf16_len: usize,
    },
    /// The map decreases in right-to-left text: the backend reported visual
    /// order, which this converter does not reorder.
    RtlUnsupported {
        /// Entry index in the cluster map.
        index: usize,
        /// The offending UTF-16 offset.
        offset: u32,
    },
    /// An advance is not finite and non-negative, a merged sum or the running
    /// total overflowed, or an advance has no owning cluster (a non-zero
    /// advance on empty text).
    InvalidAdvance {
        /// Entry index in the cluster map (the last entry of a merged group
        /// for a sum overflow).
        index: usize,
        /// The offending advance (or the overflowing sum).
        advance: f32,
    },
}

impl std::fmt::Display for ClusterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InsideSurrogate { index, offset } => write!(
                f,
                "entry {index}: UTF-16 offset {offset} is inside a surrogate pair"
            ),
            Self::NotABoundary { index, offset } => write!(
                f,
                "entry {index}: UTF-16 offset {offset} is not a char boundary"
            ),
            Self::NotMonotonic {
                index,
                previous,
                offset,
            } => write!(
                f,
                "entry {index}: UTF-16 offset {offset} decreases from {previous}"
            ),
            Self::OutOfRange {
                index,
                offset,
                utf16_len,
            } => write!(
                f,
                "entry {index}: UTF-16 offset {offset} is past the text's {utf16_len} code units"
            ),
            Self::IncompleteTiling { first, utf16_len } => match first {
                Some(first) => write!(
                    f,
                    "the cluster map starts at {first}, not 0 (the text is {utf16_len} code units)"
                ),
                None => write!(
                    f,
                    "the cluster map is empty but the text is {utf16_len} code units"
                ),
            },
            Self::RtlUnsupported { index, offset } => write!(
                f,
                "entry {index}: UTF-16 offset {offset} decreases in right-to-left text \
                 (visual order is not reordered)"
            ),
            Self::InvalidAdvance { index, advance } => write!(
                f,
                "entry {index}: advance {advance} must be finite and non-negative"
            ),
        }
    }
}

impl std::error::Error for ClusterError {}

/// Convert a backend's UTF-16 cluster map to UTF-8 clusters tiling `text`.
///
/// `cluster_map` is one entry per glyph: its cluster start as a UTF-16 code
/// unit offset and its advance. The result is one [`Cluster`] per distinct
/// offset, in order: byte ranges tile `text`, and equal-offset entries are
/// merged with their advances summed. A trailing entry at the end of the text
/// (a zero-width mark recorded after the last char) owns no range, so its
/// advance joins the previous cluster. The returned advances' left-to-right
/// sum is finite: an overflowing map is an error, not a run no consumer can
/// add up.
///
/// This is the diagnostic entry point: it has no bidi information, so a
/// decreasing map in text containing right-to-left characters is
/// [`ClusterError::RtlUnsupported`] (the direction is guessed from the text).
/// A real adapter knows the run's direction and should call
/// [`clusters_from_utf16_with`].
///
/// Errors are reported per entry, in entry order. For each entry, in this
/// order: an offset past the text ([`ClusterError::OutOfRange`]), a surrogate
/// interior ([`ClusterError::InsideSurrogate`]) or other non-boundary
/// ([`ClusterError::NotABoundary`]), and a decrease
/// ([`ClusterError::NotMonotonic`], or [`ClusterError::RtlUnsupported`] here
/// when the text contains right-to-left characters). After all entries: the
/// tiling check ([`ClusterError::IncompleteTiling`]), then the advances
/// ([`ClusterError::InvalidAdvance`]). An earlier entry's error always wins
/// over a later entry's, whatever their kinds.
///
/// # Example
///
/// ```
/// use kern_layout::{clusters_from_utf16, Utf16Cluster};
///
/// // "e" + combining acute shaped as one two-glyph cluster, then "x".
/// let map = [
///     Utf16Cluster::new(0, 5.0),
///     Utf16Cluster::new(0, 3.0),
///     Utf16Cluster::new(2, 8.0),
/// ];
/// let clusters = clusters_from_utf16(&map, "e\u{301}x").expect("valid map");
/// assert_eq!(clusters.len(), 2);
/// assert_eq!(clusters[0].range, 0..3);
/// assert_eq!(clusters[0].advance, 8.0);
/// assert_eq!(clusters[1].range, 3..4);
/// ```
pub fn clusters_from_utf16(
    cluster_map: &[Utf16Cluster],
    text: &str,
) -> Result<Vec<Cluster>, ClusterError> {
    clusters_from_utf16_with(cluster_map, text, None)
}

/// [`clusters_from_utf16`] with the run's bidi level, when the backend knows
/// it.
///
/// `bidi_level` is the Unicode embedding level of the run (DirectWrite
/// reports it per run; an odd level means right-to-left):
///
/// - `None`: no direction information; the text-based heuristic of
///   [`clusters_from_utf16`] applies ([`ClusterError::RtlUnsupported`] for a
///   decreasing map in RTL text). Diagnostic only.
/// - `Some(level)`: the caller knows the direction, so
///   [`ClusterError::RtlUnsupported`] is never returned. A non-decreasing map
///   is logical order and converts as is. A decreasing map is the visual
///   glyph order of a right-to-left run: for an odd level the entries are
///   reversed into logical order first, and for an even level it is a corrupt
///   map ([`ClusterError::NotMonotonic`]). The reversed map must still be
///   non-decreasing.
///
/// The reversal is the entry-list reverse DirectWrite's visual order needs,
/// not a full bidi algorithm: a line mixing directions must be split into runs
/// by the caller and each run converted with its own level.
pub fn clusters_from_utf16_with(
    cluster_map: &[Utf16Cluster],
    text: &str,
    bidi_level: Option<u8>,
) -> Result<Vec<Cluster>, ClusterError> {
    if let Some(level) = bidi_level {
        if level % 2 == 1 && is_decreasing(cluster_map) {
            let reversed: Vec<Utf16Cluster> = cluster_map.iter().rev().copied().collect();
            return convert(&reversed, text, bidi_level);
        }
    }
    convert(cluster_map, text, bidi_level)
}

/// Whether any offset is smaller than the one before it.
fn is_decreasing(cluster_map: &[Utf16Cluster]) -> bool {
    cluster_map
        .windows(2)
        .any(|pair| pair[1].offset < pair[0].offset)
}

/// The conversion shared by both entry points; `bidi_level` decides how a
/// decrease is reported.
fn convert(
    cluster_map: &[Utf16Cluster],
    text: &str,
    bidi_level: Option<u8>,
) -> Result<Vec<Cluster>, ClusterError> {
    // (UTF-16 offset, byte offset) of every char boundary, in order. The
    // first is (0, 0) even for empty text; the last is (utf16_len, len).
    let mut boundaries: Vec<(usize, usize)> = Vec::with_capacity(text.chars().count() + 1);
    let mut utf16 = 0usize;
    for (byte, ch) in text.char_indices() {
        boundaries.push((utf16, byte));
        utf16 += ch.len_utf16();
    }
    boundaries.push((utf16, text.len()));
    let utf16_len = utf16;

    // 1. Every offset is in range, on a char boundary and non-decreasing.
    let mut starts: Vec<(u32, usize)> = Vec::with_capacity(cluster_map.len());
    let mut previous: Option<u32> = None;
    for (index, entry) in cluster_map.iter().enumerate() {
        let offset = entry.offset as usize;
        if offset > utf16_len {
            return Err(ClusterError::OutOfRange {
                index,
                offset: entry.offset,
                utf16_len,
            });
        }
        let byte = match boundary(&boundaries, offset) {
            Ok(byte) => byte,
            Err(BoundaryMiss::InsideSurrogate) => {
                return Err(ClusterError::InsideSurrogate {
                    index,
                    offset: entry.offset,
                })
            }
            Err(BoundaryMiss::NotABoundary) => {
                return Err(ClusterError::NotABoundary {
                    index,
                    offset: entry.offset,
                })
            }
        };
        if let Some(previous) = previous {
            if entry.offset < previous {
                return Err(match bidi_level {
                    // The caller knows the direction; a decrease after the
                    // visual-order reversal is corruption.
                    Some(_) => ClusterError::NotMonotonic {
                        index,
                        previous,
                        offset: entry.offset,
                    },
                    None if text.chars().any(is_right_to_left) => ClusterError::RtlUnsupported {
                        index,
                        offset: entry.offset,
                    },
                    None => ClusterError::NotMonotonic {
                        index,
                        previous,
                        offset: entry.offset,
                    },
                });
            }
        }
        previous = Some(entry.offset);
        starts.push((entry.offset, byte));
    }

    // 2. The map tiles the text from its start. Nothing needs tiling when the
    // text is empty, so an empty (or all-zero) map is fine there.
    match starts.first() {
        Some((0, _)) => {}
        Some(&(first, _)) => {
            return Err(ClusterError::IncompleteTiling {
                first: Some(first),
                utf16_len,
            })
        }
        None if text.is_empty() => {}
        None => {
            return Err(ClusterError::IncompleteTiling {
                first: None,
                utf16_len,
            })
        }
    }

    // 3. Every recorded advance is a usable width.
    for (index, entry) in cluster_map.iter().enumerate() {
        if !entry.advance.is_finite() || entry.advance < 0.0 {
            return Err(ClusterError::InvalidAdvance {
                index,
                advance: entry.advance,
            });
        }
    }

    // 4. Merge entries that share an offset and sum their advances. The
    // running total must stay finite: a caller adding the clusters up in f32
    // would otherwise get an infinite width.
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut total = 0.0f32;
    let mut index = 0;
    while index < starts.len() {
        let (offset, start_byte) = starts[index];
        let mut advance = 0.0f32;
        let mut next = index;
        while next < starts.len() && starts[next].0 == offset {
            advance += cluster_map[next].advance;
            next += 1;
        }
        if !advance.is_finite() {
            return Err(ClusterError::InvalidAdvance {
                index: next - 1,
                advance,
            });
        }
        total += advance;
        if !total.is_finite() {
            return Err(ClusterError::InvalidAdvance {
                index: next - 1,
                advance: total,
            });
        }
        let end_byte = starts.get(next).map_or(text.len(), |entry| entry.1);
        if start_byte == end_byte {
            // Only possible at the end of the text: fold into the previous
            // cluster so the run total is kept and no empty range is emitted.
            match clusters.last_mut() {
                Some(last) => {
                    last.advance += advance;
                    if !last.advance.is_finite() {
                        return Err(ClusterError::InvalidAdvance {
                            index: next - 1,
                            advance: last.advance,
                        });
                    }
                }
                // An advance no cluster owns (empty text): dropping it would
                // silently change the run width. A zero advance owns nothing
                // and is harmless.
                None if advance != 0.0 => {
                    return Err(ClusterError::InvalidAdvance {
                        index: next - 1,
                        advance,
                    })
                }
                None => {}
            }
        } else {
            clusters.push(Cluster {
                range: start_byte..end_byte,
                advance,
            });
        }
        index = next;
    }
    Ok(clusters)
}

/// Why a UTF-16 offset is not a char boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundaryMiss {
    /// The offset is between the two code units of a surrogate pair.
    InsideSurrogate,
    /// The offset is not a boundary for any other reason.
    NotABoundary,
}

/// Byte offset of UTF-16 `offset` given the `(utf16, byte)` boundary table.
fn boundary(boundaries: &[(usize, usize)], offset: usize) -> Result<usize, BoundaryMiss> {
    match boundaries.binary_search_by_key(&offset, |&(utf16, _)| utf16) {
        Ok(position) => Ok(boundaries[position].1),
        Err(position) => {
            // `position` is the insertion point: the offset lies strictly
            // inside the char starting at `position - 1` (offset 0 is always
            // the first boundary, so position >= 1).
            match boundaries.get(position) {
                Some(&(next_utf16, _)) if position > 0 => {
                    let (previous_utf16, _) = boundaries[position - 1];
                    if next_utf16 - previous_utf16 == 2 {
                        Err(BoundaryMiss::InsideSurrogate)
                    } else {
                        Err(BoundaryMiss::NotABoundary)
                    }
                }
                _ => Err(BoundaryMiss::NotABoundary),
            }
        }
    }
}

/// Whether `ch` belongs to a right-to-left script (Hebrew, Arabic, Syriac,
/// Thaana, NKo, Samaritan, Mandaic and their presentation forms) or is an
/// explicit right-to-left bidi control (RLM, RLE, RLO, RLI, FSI).
///
/// A heuristic on the text, not on the cluster map: a bidi backend reports
/// clusters in visual order for RTL runs (a decreasing map), and without the
/// run's direction a decrease cannot be told from a corrupt map. RTL text with
/// a decreasing map is [`ClusterError::RtlUnsupported`] in the diagnostic
/// entry point; any other text with a decreasing map is
/// [`ClusterError::NotMonotonic`]. Logical-order RTL maps (non-decreasing)
/// convert normally, and a caller that knows the run's bidi level passes it to
/// [`clusters_from_utf16_with`] instead of relying on this list.
fn is_right_to_left(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0590..=0x05FF   // Hebrew
            | 0x0600..=0x06FF // Arabic
            | 0x0700..=0x074F // Syriac
            | 0x0750..=0x077F // Arabic Supplement
            | 0x0780..=0x07BF // Thaana
            | 0x07C0..=0x07FF // NKo
            | 0x0800..=0x083F // Samaritan
            | 0x0840..=0x085F // Mandaic
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0x200F        // RIGHT-TO-LEFT MARK
            | 0x202B        // RIGHT-TO-LEFT EMBEDDING
            | 0x202E        // RIGHT-TO-LEFT OVERRIDE
            | 0x2067        // RIGHT-TO-LEFT ISOLATE
            | 0x2068        // FIRST STRONG ISOLATE (may open RTL)
            | 0xFB1D..=0xFB4F // Hebrew presentation forms
            | 0xFB50..=0xFDFF // Arabic presentation forms A
            | 0xFE70..=0xFEFF // Arabic presentation forms B
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::rng::SplitMix64;

    /// A map from `(offset, advance)` pairs.
    fn map(entries: &[(u32, f32)]) -> Vec<Utf16Cluster> {
        entries.iter().copied().map(Utf16Cluster::from).collect()
    }

    /// The clusters as `(byte range, advance bits)` for exact comparison.
    fn ranges(clusters: &[Cluster]) -> Vec<(std::ops::Range<usize>, u32)> {
        clusters
            .iter()
            .map(|cluster| (cluster.range.clone(), cluster.advance.to_bits()))
            .collect()
    }

    #[test]
    fn ascii_map_is_the_identity() {
        let text = "abc";
        let clusters = clusters_from_utf16(&map(&[(0, 8.0), (1, 4.0), (2, 8.0)]), text).unwrap();
        assert_eq!(
            ranges(&clusters),
            vec![
                (0..1, 8.0f32.to_bits()),
                (1..2, 4.0f32.to_bits()),
                (2..3, 8.0f32.to_bits())
            ]
        );
    }

    #[test]
    fn equal_offsets_merge_and_sum() {
        // "e" + combining acute is one two-glyph cluster.
        let text = "e\u{301}x";
        let clusters = clusters_from_utf16(&map(&[(0, 5.0), (0, 3.0), (2, 8.0)]), text).unwrap();
        assert_eq!(
            ranges(&clusters),
            vec![(0..3, 8.0f32.to_bits()), (3..4, 8.0f32.to_bits())]
        );
    }

    #[test]
    fn astral_chars_are_two_utf16_units() {
        // 'a' is unit 0, the emoji units 1..3, 'b' unit 3.
        let text = "a🙂b";
        let clusters = clusters_from_utf16(&map(&[(0, 8.0), (1, 16.0), (3, 8.0)]), text).unwrap();
        assert_eq!(
            ranges(&clusters),
            vec![
                (0..1, 8.0f32.to_bits()),
                (1..5, 16.0f32.to_bits()),
                (5..6, 8.0f32.to_bits())
            ]
        );
    }

    #[test]
    fn a_cluster_can_span_a_surrogate_pair() {
        // One cluster covering 'a' and the whole emoji.
        let clusters = clusters_from_utf16(&map(&[(0, 20.0)]), "a🙂").unwrap();
        assert_eq!(ranges(&clusters), vec![(0..5, 20.0f32.to_bits())]);
    }

    #[test]
    fn a_surrogate_interior_is_rejected() {
        assert_eq!(
            clusters_from_utf16(&map(&[(0, 8.0), (1, 8.0)]), "🙂"),
            Err(ClusterError::InsideSurrogate {
                index: 1,
                offset: 1
            })
        );
        // The low surrogate's other side is the boundary after the pair.
        assert!(clusters_from_utf16(&map(&[(0, 8.0), (2, 8.0)]), "🙂").is_ok());
    }

    #[test]
    fn out_of_range_is_rejected() {
        assert_eq!(
            clusters_from_utf16(&map(&[(0, 8.0), (3, 8.0)]), "ab"),
            Err(ClusterError::OutOfRange {
                index: 1,
                offset: 3,
                utf16_len: 2
            })
        );
        // One past the end of an astral text (4 code units for two emoji).
        assert!(matches!(
            clusters_from_utf16(&map(&[(0, 8.0), (5, 8.0)]), "🙂🙂"),
            Err(ClusterError::OutOfRange { utf16_len: 4, .. })
        ));
    }

    #[test]
    fn non_monotonic_is_rejected() {
        assert_eq!(
            clusters_from_utf16(&map(&[(0, 8.0), (2, 8.0), (1, 8.0)]), "abc"),
            Err(ClusterError::NotMonotonic {
                index: 2,
                previous: 2,
                offset: 1
            })
        );
    }

    #[test]
    fn rtl_visual_order_is_rejected_but_logical_order_converts() {
        // Two Hebrew letters, one code unit each.
        let text = "אב";
        assert_eq!(
            clusters_from_utf16(&map(&[(1, 8.0), (0, 8.0)]), text),
            Err(ClusterError::RtlUnsupported {
                index: 1,
                offset: 0
            })
        );
        // A logical-order (non-decreasing) RTL map is convertible.
        let clusters = clusters_from_utf16(&map(&[(0, 8.0), (1, 8.0)]), text).unwrap();
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].range, 0..2);
        assert_eq!(clusters[1].range, 2..4);
        // The same decrease on LTR text is a plain corruption error.
        assert!(matches!(
            clusters_from_utf16(&map(&[(1, 8.0), (0, 8.0)]), "ab"),
            Err(ClusterError::NotMonotonic { .. })
        ));
        // An explicit bidi override counts as RTL for the heuristic.
        assert!(matches!(
            clusters_from_utf16(&map(&[(1, 8.0), (0, 8.0)]), "a\u{202E}b"),
            Err(ClusterError::RtlUnsupported { .. })
        ));
    }

    #[test]
    fn a_known_bidi_level_orders_the_map() {
        // Two Hebrew letters, one code unit each, in visual (RTL) order.
        let text = "אב";
        let visual = map(&[(1, 8.0), (0, 16.0)]);
        // No level: the heuristic rejects it.
        assert!(matches!(
            clusters_from_utf16(&visual, text),
            Err(ClusterError::RtlUnsupported { .. })
        ));
        // An odd level says the entries are visual RTL: reversed into logical
        // order, the first glyph's 16 belongs to the first char.
        let logical = clusters_from_utf16_with(&visual, text, Some(1)).expect("reordered");
        assert_eq!(
            ranges(&logical),
            vec![(0..2, 16.0f32.to_bits()), (2..4, 8.0f32.to_bits())]
        );
        // An even level says logical order: a decrease is corruption.
        assert!(matches!(
            clusters_from_utf16_with(&visual, text, Some(0)),
            Err(ClusterError::NotMonotonic { .. })
        ));
        // Already logical with an odd level: left as is.
        let already = map(&[(0, 16.0), (1, 8.0)]);
        assert_eq!(
            clusters_from_utf16_with(&already, text, Some(1)),
            clusters_from_utf16(&already, text)
        );
        // Reversing does not rescue a map that still decreases.
        assert!(matches!(
            clusters_from_utf16_with(&map(&[(1, 8.0), (0, 8.0), (1, 8.0)]), text, Some(1)),
            Err(ClusterError::NotMonotonic { .. })
        ));
    }

    #[test]
    fn incomplete_tiling_is_rejected() {
        assert_eq!(
            clusters_from_utf16(&map(&[(1, 8.0)]), "ab"),
            Err(ClusterError::IncompleteTiling {
                first: Some(1),
                utf16_len: 2
            })
        );
        assert_eq!(
            clusters_from_utf16(&[], "ab"),
            Err(ClusterError::IncompleteTiling {
                first: None,
                utf16_len: 2
            })
        );
        // Empty text has nothing to tile.
        assert_eq!(clusters_from_utf16(&[], ""), Ok(Vec::new()));
        assert_eq!(clusters_from_utf16(&map(&[(0, 0.0)]), ""), Ok(Vec::new()));
        // A width no cluster owns would be silently lost.
        assert_eq!(
            clusters_from_utf16(&map(&[(0, 4.0)]), ""),
            Err(ClusterError::InvalidAdvance {
                index: 0,
                advance: 4.0
            })
        );
    }

    #[test]
    fn the_running_total_must_stay_finite() {
        // Each cluster is finite, their f32 sum is not.
        assert!(matches!(
            clusters_from_utf16(&map(&[(0, f32::MAX), (1, f32::MAX)]), "ab"),
            Err(ClusterError::InvalidAdvance { index: 1, .. })
        ));
    }

    #[test]
    fn errors_are_reported_per_entry_in_entry_order() {
        // Entry 0 is a surrogate interior, entry 1 is past the end: the
        // earlier entry wins, whatever the kinds.
        assert_eq!(
            clusters_from_utf16(&map(&[(1, 8.0), (3, 8.0)]), "🙂"),
            Err(ClusterError::InsideSurrogate {
                index: 0,
                offset: 1
            })
        );
        // Advances come last: a bad advance after a bad offset is not seen.
        assert_eq!(
            clusters_from_utf16(&map(&[(0, 8.0), (3, f32::NAN)]), "ab"),
            Err(ClusterError::OutOfRange {
                index: 1,
                offset: 3,
                utf16_len: 2
            })
        );
        // Tiling comes before advances too.
        assert_eq!(
            clusters_from_utf16(&map(&[(1, f32::NAN)]), "ab"),
            Err(ClusterError::IncompleteTiling {
                first: Some(1),
                utf16_len: 2
            })
        );
    }

    #[test]
    fn invalid_advances_are_rejected() {
        for advance in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(
                matches!(
                    clusters_from_utf16(&map(&[(0, advance)]), "a"),
                    Err(ClusterError::InvalidAdvance { index: 0, .. })
                ),
                "{advance}"
            );
        }
        // Individually finite but overflowing when merged.
        assert!(matches!(
            clusters_from_utf16(&map(&[(0, f32::MAX), (0, f32::MAX)]), "a"),
            Err(ClusterError::InvalidAdvance { index: 1, .. })
        ));
    }

    #[test]
    fn a_trailing_cluster_at_the_text_end_folds_back() {
        // A zero-width mark recorded after the last char has no range of its
        // own; its advance joins the previous cluster so the run total holds.
        let clusters = clusters_from_utf16(&map(&[(0, 8.0), (1, 2.0)]), "a").unwrap();
        assert_eq!(ranges(&clusters), vec![(0..1, 10.0f32.to_bits())]);
    }

    #[test]
    fn boundary_misses_are_classified() {
        // A synthetic table with a two-unit "char": a surrogate interior.
        assert_eq!(
            boundary(&[(0, 0), (2, 5)], 1),
            Err(BoundaryMiss::InsideSurrogate)
        );
        // A gap that is not a surrogate pair (impossible in UTF-16) is the
        // defensive non-boundary case.
        assert_eq!(
            boundary(&[(0, 0), (1, 3), (4, 5)], 2),
            Err(BoundaryMiss::NotABoundary)
        );
        assert_eq!(boundary(&[(0, 0), (2, 5)], 2), Ok(5));
        assert_eq!(boundary(&[(0, 0)], 0), Ok(0));
    }

    /// Independent reference for the randomized test: the documented
    /// first-error order and merged clusters, computed by walking chars
    /// instead of the converter's boundary table.
    ///
    /// It repeats the documented policy by construction (the policy is the
    /// spec), so it independently checks the boundary mapping (real UTF-16
    /// units vs the boundary table), merging, folding and tiling - not the
    /// policy itself; the deterministic tests above pin the policy.
    fn reference(cluster_map: &[Utf16Cluster], text: &str) -> Result<Vec<Cluster>, ClusterError> {
        let chars: Vec<(usize, usize, usize)> = text
            .char_indices()
            .scan(0usize, |utf16, (byte, ch)| {
                let entry = (*utf16, byte, ch.len_utf16());
                *utf16 += ch.len_utf16();
                Some(entry)
            })
            .collect();
        let utf16_len: usize = chars.iter().map(|entry| entry.2).sum();
        let byte_at = |offset: usize| -> Result<usize, BoundaryMiss> {
            if offset == utf16_len {
                return Ok(text.len());
            }
            for &(start, byte, len) in &chars {
                if offset == start {
                    return Ok(byte);
                }
                if offset > start && offset < start + len {
                    return Err(if len == 2 {
                        BoundaryMiss::InsideSurrogate
                    } else {
                        BoundaryMiss::NotABoundary
                    });
                }
            }
            Err(BoundaryMiss::NotABoundary)
        };
        let mut starts = Vec::new();
        let mut previous: Option<u32> = None;
        for (index, entry) in cluster_map.iter().enumerate() {
            let offset = entry.offset as usize;
            if offset > utf16_len {
                return Err(ClusterError::OutOfRange {
                    index,
                    offset: entry.offset,
                    utf16_len,
                });
            }
            let byte = match byte_at(offset) {
                Ok(byte) => byte,
                Err(BoundaryMiss::InsideSurrogate) => {
                    return Err(ClusterError::InsideSurrogate {
                        index,
                        offset: entry.offset,
                    })
                }
                Err(BoundaryMiss::NotABoundary) => {
                    return Err(ClusterError::NotABoundary {
                        index,
                        offset: entry.offset,
                    })
                }
            };
            if let Some(previous) = previous {
                if entry.offset < previous {
                    return Err(if text.chars().any(is_right_to_left) {
                        ClusterError::RtlUnsupported {
                            index,
                            offset: entry.offset,
                        }
                    } else {
                        ClusterError::NotMonotonic {
                            index,
                            previous,
                            offset: entry.offset,
                        }
                    });
                }
            }
            previous = Some(entry.offset);
            starts.push((entry.offset, byte));
        }
        match starts.first() {
            Some((0, _)) => {}
            Some(&(first, _)) => {
                return Err(ClusterError::IncompleteTiling {
                    first: Some(first),
                    utf16_len,
                })
            }
            None if text.is_empty() => {}
            None => {
                return Err(ClusterError::IncompleteTiling {
                    first: None,
                    utf16_len,
                })
            }
        }
        for (index, entry) in cluster_map.iter().enumerate() {
            if !entry.advance.is_finite() || entry.advance < 0.0 {
                return Err(ClusterError::InvalidAdvance {
                    index,
                    advance: entry.advance,
                });
            }
        }
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut total = 0.0f32;
        let mut index = 0;
        while index < starts.len() {
            let (offset, start) = starts[index];
            let mut end = index;
            let mut advance = 0.0f32;
            while end < starts.len() && starts[end].0 == offset {
                advance += cluster_map[end].advance;
                end += 1;
            }
            if !advance.is_finite() {
                return Err(ClusterError::InvalidAdvance {
                    index: end - 1,
                    advance,
                });
            }
            total += advance;
            if !total.is_finite() {
                return Err(ClusterError::InvalidAdvance {
                    index: end - 1,
                    advance: total,
                });
            }
            let end_byte = starts.get(end).map_or(text.len(), |entry| entry.1);
            if end_byte == start {
                match clusters.last_mut() {
                    Some(last) => {
                        last.advance += advance;
                        if !last.advance.is_finite() {
                            return Err(ClusterError::InvalidAdvance {
                                index: end - 1,
                                advance: last.advance,
                            });
                        }
                    }
                    None if advance != 0.0 => {
                        return Err(ClusterError::InvalidAdvance {
                            index: end - 1,
                            advance,
                        })
                    }
                    None => {}
                }
            } else {
                clusters.push(Cluster {
                    range: start..end_byte,
                    advance,
                });
            }
            index = end;
        }
        Ok(clusters)
    }

    /// A random text and a random UTF-16 cluster map, biased so every error
    /// variant is reachable.
    fn random_case(rng: &mut SplitMix64) -> (String, Vec<Utf16Cluster>) {
        const ALPHABET: &[char] = &[
            'a', 'b', ' ', 'é', '中', '🙂', 'e', '\u{0301}', 'א', 'ب', '\t', 'x',
        ];
        let length = rng.below(9);
        let text: String = (0..length)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let mut boundaries = vec![0usize];
        let mut interiors = Vec::new();
        let mut utf16 = 0usize;
        for ch in text.chars() {
            if ch.len_utf16() == 2 {
                interiors.push(utf16 + 1);
            }
            utf16 += ch.len_utf16();
            boundaries.push(utf16);
        }
        let utf16_len = utf16;
        // A valid sorted start list: 0 plus a random subset of the boundaries,
        // with repeated entries (multi-glyph clusters).
        let mut starts: Vec<usize> = std::iter::once(0)
            .chain(boundaries.iter().copied().filter(|_| rng.below(3) != 0))
            .collect();
        starts.sort_unstable();
        starts.dedup();
        let mut cluster_map: Vec<Utf16Cluster> = Vec::new();
        for start in starts {
            for _ in 0..=rng.below(3) {
                cluster_map.push(Utf16Cluster::new(start as u32, rng.below(5) as f32 * 4.0));
            }
        }
        match rng.below(8) {
            // A surrogate interior inserted in order.
            0 if !interiors.is_empty() => {
                let interior = interiors[rng.below(interiors.len())];
                let position =
                    cluster_map.partition_point(|entry| (entry.offset as usize) <= interior);
                cluster_map.insert(position, Utf16Cluster::new(interior as u32, 8.0));
            }
            // An offset past the text.
            1 => cluster_map.push(Utf16Cluster::new(
                (utf16_len + 1 + rng.below(3)) as u32,
                8.0,
            )),
            // A decrease at the end (RTL visual order on RTL text).
            2 if !cluster_map.is_empty() => {
                let last = cluster_map.last().unwrap().offset;
                cluster_map.push(Utf16Cluster::new(last.saturating_sub(1), 8.0));
            }
            // A bad advance.
            3 if !cluster_map.is_empty() => {
                let index = rng.below(cluster_map.len());
                cluster_map[index].advance = if rng.below(2) == 0 {
                    -1.0
                } else {
                    f32::INFINITY
                };
            }
            // An incomplete map: no leading zero.
            4 => cluster_map.retain(|entry| entry.offset != 0),
            _ => {}
        }
        (text, cluster_map)
    }

    fn error_name(error: ClusterError) -> &'static str {
        match error {
            ClusterError::InsideSurrogate { .. } => "inside surrogate",
            ClusterError::NotABoundary { .. } => "not a boundary",
            ClusterError::NotMonotonic { .. } => "not monotonic",
            ClusterError::OutOfRange { .. } => "out of range",
            ClusterError::IncompleteTiling { .. } => "incomplete",
            ClusterError::RtlUnsupported { .. } => "rtl unsupported",
            ClusterError::InvalidAdvance { .. } => "invalid advance",
        }
    }

    #[test]
    fn seeded_random_maps_convert_or_fail_precisely() {
        let mut seen: Vec<&'static str> = Vec::new();
        for seed in 0..8u64 {
            let mut rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(35));
            for _ in 0..200 {
                let (text, cluster_map) = random_case(&mut rng);
                let actual = clusters_from_utf16(&cluster_map, &text);
                let expected = reference(&cluster_map, &text);
                match &actual {
                    Ok(clusters) => {
                        // Independent invariants: the clusters tile the
                        // text with non-empty char-boundary ranges.
                        let mut offset = 0;
                        for cluster in clusters {
                            assert_eq!(cluster.range.start, offset, "{text:?}");
                            assert!(cluster.range.end > cluster.range.start, "{text:?}");
                            assert!(text.is_char_boundary(cluster.range.start), "{text:?}");
                            assert!(text.is_char_boundary(cluster.range.end), "{text:?}");
                            assert!(cluster.advance.is_finite(), "{text:?}");
                            assert!(cluster.advance >= 0.0, "{text:?}");
                            offset = cluster.range.end;
                        }
                        assert_eq!(offset, text.len(), "the clusters tile the text");
                        assert_eq!(actual, expected, "{text:?} {cluster_map:?}");
                        seen.push("ok");
                    }
                    Err(error) => {
                        assert_eq!(actual, expected, "{text:?} {cluster_map:?}");
                        seen.push(error_name(*error));
                    }
                }
            }
        }
        for name in [
            "ok",
            "out of range",
            "inside surrogate",
            "not monotonic",
            "rtl unsupported",
            "incomplete",
            "invalid advance",
        ] {
            assert!(seen.contains(&name), "{name} was not exercised: {seen:?}");
        }
    }
}
