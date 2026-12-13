//! DirectWrite cluster maps: the shaped metrics and painter backend's data
//! converted to the core's UTF-8 clusters.
//!
//! This module is platform-neutral: it converts the values DirectWrite
//! reports (`DWRITE_CLUSTER_METRICS`: a UTF-16 length and an advance per
//! cluster) into a [`ShapedRun`] through [`clusters_from_utf16`], so the
//! UTF-16/UTF-8 mapping, merging and tiling rules live in exactly one place.
//! The COM backend (factory, text formats, layouts, the bitmap render target)
//! lives in [`crate::dwrite_com`] on Windows only; everything here runs and is
//! tested on every host, including replayed cluster maps recorded on Windows.

use kern_layout::{clusters_from_utf16, ClusterError, ShapedRun, Utf16Cluster};

/// One entry of a DirectWrite cluster map, as `DWRITE_CLUSTER_METRICS`
/// reports it: the cluster's length in UTF-16 code units and its advance
/// width in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DwriteCluster {
    /// Cluster length in UTF-16 code units (never zero in a real map).
    pub length: u16,
    /// Cluster advance in pixels.
    pub width: f32,
}

impl DwriteCluster {
    /// An entry of `length` UTF-16 units advancing `width` pixels.
    pub const fn new(length: u16, width: f32) -> Self {
        Self { length, width }
    }
}

impl From<(u16, f32)> for DwriteCluster {
    fn from((length, width): (u16, f32)) -> Self {
        Self { length, width }
    }
}

/// Convert a DirectWrite cluster map into the core's shaped run.
///
/// DirectWrite reports one entry per cluster, in logical order, with the
/// cluster's UTF-16 length and advance; this turns the lengths into start
/// offsets and hands them to [`clusters_from_utf16`], which owns the
/// UTF-16-to-UTF-8 mapping (surrogate pairs, equal-offset merging, tiling and
/// advance validation). The run total is the left-to-right sum of the
/// converted cluster advances, the same total DirectWrite's layout width is
/// built from.
///
/// Returns `Err` when the map does not tile `text` (lengths not covering it, a
/// length overrunning it, a surrogate interior, a non-finite advance): the
/// caller can then fall back to per-char measurement instead of trusting a
/// corrupt map.
pub fn shaped_run_from_clusters(
    clusters: &[DwriteCluster],
    text: &str,
) -> Result<ShapedRun, ClusterError> {
    let mut offset = 0u32;
    let mut map = Vec::with_capacity(clusters.len());
    for cluster in clusters {
        map.push(Utf16Cluster::new(offset, cluster.width));
        offset = offset.saturating_add(u32::from(cluster.length));
    }
    // A real DirectWrite map covers the whole run. A truncated one would make
    // the converter stretch its last cluster to the end of the text with only
    // the recorded advance, so reject it here instead of trusting it.
    let utf16_len: usize = text.chars().map(char::len_utf16).sum();
    if offset as usize != utf16_len {
        return Err(ClusterError::IncompleteTiling {
            first: Some(0),
            utf16_len,
        });
    }
    let converted = clusters_from_utf16(&map, text)?;
    Ok(ShapedRun::from_clusters(
        converted
            .into_iter()
            .map(|cluster| (cluster.range, cluster.advance)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One recorded cluster map: the run text and the entries DirectWrite
    /// reported for it, with where the recording came from.
    ///
    /// The maps are recorded from a Windows 11 host by the `record_cluster_maps`
    /// probe in `dwrite_com` (Segoe UI and Consolas at 16 px, 96 DPI) and
    /// replayed here without COM, so the conversion is tested against real
    /// shape data on every platform. Each `width` is the layout's own
    /// `widthIncludingTrailingWhitespace`; the recorded cluster sum equals it
    /// exactly.
    struct Recorded {
        text: &'static str,
        clusters: &'static [(u16, f32)],
        /// The layout's `widthIncludingTrailingWhitespace`, in pixels.
        width: f32,
        /// What the map exercises.
        what: &'static str,
    }

    const RECORDED: &[Recorded] = &[
        Recorded {
            text: "Hello, world",
            clusters: &[
                (1, 11.359375),
                (1, 8.3671875),
                (1, 3.875),
                (1, 3.875),
                (1, 9.375),
                (1, 3.46875),
                (1, 4.3828125),
                (1, 11.5625),
                (1, 9.375),
                (1, 5.5625),
                (1, 3.875),
                (1, 9.421875),
            ],
            width: 84.5,
            what: "one cluster per ASCII char, proportional advances",
        },
        Recorded {
            text: "e\u{301}x",
            clusters: &[(2, 8.3671875), (1, 7.34375)],
            width: 15.7109375,
            what: "a base plus combining mark is one two-unit cluster",
        },
        Recorded {
            text: "a🙂b",
            clusters: &[(1, 8.140625), (2, 21.96875), (1, 9.40625)],
            width: 39.515625,
            what: "an astral char is a two-unit cluster between one-unit ones",
        },
        Recorded {
            text: "fi fl AV",
            clusters: &[
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
                (1, 8.796875),
            ],
            width: 70.375,
            what: "monospace code face: no ligatures, uniform cells",
        },
    ];

    fn clusters(recorded: &Recorded) -> Vec<DwriteCluster> {
        recorded
            .clusters
            .iter()
            .copied()
            .map(DwriteCluster::from)
            .collect()
    }

    #[test]
    fn recorded_maps_convert_to_valid_runs() {
        for recorded in RECORDED {
            let run = shaped_run_from_clusters(&clusters(recorded), recorded.text)
                .unwrap_or_else(|error| panic!("{}: {error}", recorded.what));
            assert!(
                run.is_valid_for(recorded.text),
                "{}: {run:?}",
                recorded.what
            );
            // The run total is the recorded layout width.
            assert!(
                (run.advance - recorded.width).abs() < 1.0e-3,
                "{}: {} != {}",
                recorded.what,
                run.advance,
                recorded.width
            );
        }
    }

    #[test]
    fn clusters_tile_the_text_and_prefixes_are_monotone() {
        for recorded in RECORDED {
            let run = shaped_run_from_clusters(&clusters(recorded), recorded.text).unwrap();
            let mut offset = 0;
            let mut x = 0.0f32;
            for cluster in &run.clusters {
                assert_eq!(cluster.range.start, offset, "{}", recorded.what);
                assert!(cluster.range.end > cluster.range.start, "{}", recorded.what);
                assert!(
                    recorded.text.is_char_boundary(cluster.range.start)
                        && recorded.text.is_char_boundary(cluster.range.end)
                );
                offset = cluster.range.end;
                // Pen x never moves backwards and ends at the run total.
                let next = x + cluster.advance;
                assert!(next >= x, "{}", recorded.what);
                x = next;
            }
            assert_eq!(offset, recorded.text.len(), "{}", recorded.what);
            assert!(
                (x - run.advance).abs() < 1.0e-3,
                "{}: cluster sum {x} != total {}",
                recorded.what,
                run.advance
            );
        }
    }

    #[test]
    fn a_recorded_astral_map_keeps_the_pair_in_one_cluster() {
        let recorded = &RECORDED[2];
        let run = shaped_run_from_clusters(&clusters(recorded), recorded.text).unwrap();
        // "a", the emoji (4 UTF-8 bytes), "b".
        assert_eq!(run.clusters.len(), 3);
        assert_eq!(run.clusters[1].range, 1..5);
        assert_eq!(run.clusters[1].advance, 21.96875);
    }

    #[test]
    fn a_map_that_does_not_tile_is_an_error() {
        // A truncated map: the lengths do not cover the text.
        assert_eq!(
            shaped_run_from_clusters(&[DwriteCluster::new(1, 8.0)], "ab"),
            Err(ClusterError::IncompleteTiling {
                first: Some(0),
                utf16_len: 2
            })
        );
        // An offset past the text: reported, never trusted.
        assert!(shaped_run_from_clusters(
            &[DwriteCluster::new(2, 8.0), DwriteCluster::new(1, 8.0)],
            "a"
        )
        .is_err());
        // Empty map for non-empty text.
        assert!(shaped_run_from_clusters(&[], "a").is_err());
        // A surrogate interior (length 1 inside an astral char).
        assert!(shaped_run_from_clusters(
            &[DwriteCluster::new(1, 8.0), DwriteCluster::new(1, 8.0)],
            "🙂"
        )
        .is_err());
        // A non-finite advance.
        assert!(shaped_run_from_clusters(&[DwriteCluster::new(1, f32::NAN)], "a").is_err());
    }

    #[test]
    fn empty_text_converts_to_an_empty_run() {
        let run = shaped_run_from_clusters(&[], "").expect("valid");
        assert!(run.clusters.is_empty());
        assert_eq!(run.advance, 0.0);
        assert!(run.is_valid_for(""));
    }

    #[test]
    fn zero_length_clusters_merge_like_equal_offsets() {
        // A shaper may report several glyphs at one cluster start; a zero
        // length entry shares the next cluster's start offset.
        let run = shaped_run_from_clusters(
            &[
                DwriteCluster::new(1, 5.0),
                DwriteCluster::new(0, 3.0),
                DwriteCluster::new(1, 8.0),
            ],
            "ab",
        )
        .expect("valid");
        assert_eq!(run.clusters.len(), 2);
        assert_eq!(run.clusters[0].range, 0..1);
        assert_eq!(run.clusters[0].advance, 5.0);
        assert_eq!(run.clusters[1].range, 1..2);
        assert_eq!(run.clusters[1].advance, 11.0);
        assert_eq!(run.advance, 16.0);
    }
}
