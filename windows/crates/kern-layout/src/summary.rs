//! Height summary: prefix sums of line heights with O(log n) queries.
//!
//! The summary backs scroll mapping ([`HeightSummary::line_at_y`]), viewport
//! assembly and the `y` of every line box. It is a Fenwick tree over `f64`
//! sums: heights are `f32` on the API, accumulated exactly in `f64`, and
//! rounded once when read back.
//!
//! # One numeric model
//!
//! Every prefix the API exposes is `f32(prefix)` (one rounding of the exact
//! `f64` sum), and every prefix *comparison* rounds the running sum to `f32`
//! before testing it. The two surfaces therefore agree exactly:
//! `line_at_y(y_for_line(k)) == k` for every line of positive height, and
//! `y` comparisons never straddle the gap between an exact `f64` sum and its
//! `f32` image. For integral heights this is the exact arithmetic; for
//! fractional ones it is the consistent quantization of the API's own `f32`.
//!
//! The tree is private: the API is the stable surface and can be swapped for
//! a different prefix structure without touching callers.

/// Prefix-sum index over line heights.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeightSummary {
    len: usize,
    /// Fenwick tree, 1-based; `tree[0]` is unused.
    tree: Vec<f64>,
    /// Backing heights, so [`HeightSummary::update`] can compute its delta.
    heights: Vec<f64>,
}

impl HeightSummary {
    /// An empty summary.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace every height, in O(n).
    pub fn rebuild(&mut self, heights: &[f32]) {
        self.len = heights.len();
        self.heights = heights.iter().map(|&height| f64::from(height)).collect();
        self.tree = vec![0.0; self.len + 1];
        for i in 1..=self.len {
            self.tree[i] += self.heights[i - 1];
            let parent = i + (i & i.wrapping_neg());
            if parent <= self.len {
                self.tree[parent] += self.tree[i];
            }
        }
    }

    /// Change one line's height in O(log n).
    ///
    /// # Panics
    ///
    /// Panics when `line` is out of range: a summary is always indexed by a
    /// line that exists.
    pub fn update(&mut self, line: usize, height: f32) {
        assert!(
            line < self.len,
            "line {line} out of range (len {})",
            self.len
        );
        let value = f64::from(height);
        let delta = value - self.heights[line];
        self.heights[line] = value;
        let mut i = line + 1;
        while i <= self.len {
            self.tree[i] += delta;
            i += i & i.wrapping_neg();
        }
    }

    /// Number of lines in the summary.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the summary has no lines.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Sum of every height.
    pub fn total(&self) -> f32 {
        self.prefix(self.len) as f32
    }

    /// Height of one line, or `None` when out of range.
    pub fn height_of(&self, line: usize) -> Option<f32> {
        self.heights.get(line).map(|&height| height as f32)
    }

    /// Top of `line`: the sum of every height before it.
    ///
    /// `line == len()` returns the total. A line past the end clamps to the
    /// total. Because the value is the `f32` image of the exact sum,
    /// `y_for_line(i + 1) - y_for_line(i)` can differ from height `i` by one
    /// `f32` rounding step; [`HeightSummary::height_of`] is the exact height.
    pub fn y_for_line(&self, line: usize) -> f32 {
        self.prefix(line.min(self.len)) as f32
    }

    /// Line containing `y`.
    ///
    /// A line contains `y` when `top <= y < top + height`; zero-height lines
    /// contain nothing, so they are skipped. `y` below zero gives the first
    /// line and `y` at or past the total gives the last one. `None` when the
    /// summary is empty.
    ///
    /// Comparisons use the same `f32` rounding as [`y_for_line`](Self::y_for_line),
    /// so `line_at_y(y_for_line(k)) == Some(k)` for a line of positive height.
    pub fn line_at_y(&self, y: f32) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        if y < 0.0 || y.is_nan() {
            return Some(0);
        }
        Some(self.prefix_le(y).min(self.len - 1))
    }

    /// Number of lines that end at or before `y` (the first line intersecting
    /// `y` when it exists).
    pub(crate) fn lines_before(&self, y: f32) -> usize {
        self.prefix_le(y).min(self.len)
    }

    /// Number of lines that start before `y` (the end of the lines
    /// intersecting `y`).
    pub(crate) fn lines_starting_before(&self, y: f32) -> usize {
        if y <= 0.0 || y.is_nan() {
            return 0;
        }
        (self.prefix_lt(y) + 1).min(self.len)
    }

    /// Sum of heights of lines `0..count` (clamped).
    fn prefix(&self, count: usize) -> f64 {
        let mut i = count.min(self.len);
        let mut sum = 0.0;
        while i > 0 {
            sum += self.tree[i];
            i -= i & i.wrapping_neg();
        }
        sum
    }

    /// Largest `k` with `f32(prefix(k)) <= y`.
    fn prefix_le(&self, y: f32) -> usize {
        self.descent(|accumulated, next| ((accumulated + next) as f32) <= y)
    }

    /// Largest `k` with `f32(prefix(k)) < y`.
    fn prefix_lt(&self, y: f32) -> usize {
        self.descent(|accumulated, next| ((accumulated + next) as f32) < y)
    }

    /// Fenwick descent: walk powers of two, taking a node when `take` accepts
    /// its running sum. Returns the largest index reached.
    fn descent(&self, take: impl Fn(f64, f64) -> bool) -> usize {
        if self.len == 0 {
            return 0;
        }
        let mut index = 0;
        let mut accumulated = 0.0;
        let mut bit = 1usize << (usize::BITS - 1 - self.len.leading_zeros());
        while bit > 0 {
            let next = index + bit;
            if next <= self.len && take(accumulated, self.tree[next]) {
                index = next;
                accumulated += self.tree[next];
            }
            bit >>= 1;
        }
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::rng::SplitMix64;

    /// Naive oracle: prefix sums recomputed by linear scan.
    fn naive_prefix(heights: &[f32], count: usize) -> f64 {
        heights
            .iter()
            .take(count)
            .map(|&height| f64::from(height))
            .sum()
    }

    fn naive_line_at_y(heights: &[f32], y: f32) -> Option<usize> {
        if heights.is_empty() {
            return None;
        }
        let mut best = None;
        for (line, _) in heights.iter().enumerate() {
            let top = naive_prefix(heights, line) as f32;
            let bottom = naive_prefix(heights, line + 1) as f32;
            if top <= y && y < bottom {
                best = Some(line);
            }
        }
        // Clamp like the summary: below zero is the first line, at or past the
        // total is the last one.
        if best.is_none() {
            if y < 0.0 {
                best = Some(0);
            } else {
                best = heights.len().checked_sub(1);
            }
        }
        best
    }

    #[test]
    fn empty_summary() {
        let summary = HeightSummary::new();
        assert_eq!(summary.len(), 0);
        assert!(summary.is_empty());
        assert_eq!(summary.total(), 0.0);
        assert_eq!(summary.y_for_line(0), 0.0);
        assert_eq!(summary.line_at_y(0.0), None);
        assert_eq!(summary.height_of(0), None);
    }

    #[test]
    fn exact_for_integral_heights() {
        let heights: Vec<f32> = (0..100).map(|i| 20.0 * (i % 3 + 1) as f32).collect();
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        let total: f32 = heights.iter().sum();
        assert_eq!(summary.total(), total);
        let mut expected = 0.0f32;
        for (line, &height) in heights.iter().enumerate() {
            assert_eq!(summary.y_for_line(line), expected, "line {line}");
            expected += height;
        }
        assert_eq!(summary.y_for_line(heights.len()), total);
        assert_eq!(summary.line_at_y(total), Some(heights.len() - 1));
        assert_eq!(summary.line_at_y(0.0), Some(0));
    }

    #[test]
    fn line_at_y_matches_the_naive_oracle() {
        let mut rng = SplitMix64::new(0x5EED);
        for _ in 0..20 {
            let count = rng.below(40);
            let heights: Vec<f32> = (0..count)
                .map(|_| match rng.below(5) {
                    0 => 0.0,
                    1 => 0.5,
                    2 => 20.0,
                    _ => rng.below(100) as f32,
                })
                .collect();
            let mut summary = HeightSummary::new();
            summary.rebuild(&heights);
            let total = naive_prefix(&heights, heights.len()) as f32;
            for _ in 0..50 {
                let y = match rng.below(5) {
                    0 => -1.0,
                    1 => total,
                    2 => 0.0,
                    _ => (rng.below(400) as f32) - 20.0,
                };
                assert_eq!(
                    summary.line_at_y(y),
                    naive_line_at_y(&heights, y),
                    "heights {heights:?} at y {y}"
                );
            }
        }
    }

    #[test]
    fn update_matches_rebuild() {
        let mut rng = SplitMix64::new(7);
        let heights: Vec<f32> = (0..50).map(|_| rng.below(40) as f32).collect();
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        let mut expected = heights.clone();
        for _ in 0..100 {
            let line = rng.below(expected.len());
            let height = rng.below(40) as f32;
            expected[line] = height;
            summary.update(line, height);
            let mut fresh = HeightSummary::new();
            fresh.rebuild(&expected);
            assert_eq!(summary, fresh, "after update {line} = {height}");
        }
    }

    #[test]
    fn insertion_and_removal_shift_mappings_exactly() {
        // Grow and shrink the document in the middle; every mapping must
        // equal a fresh summary over the new heights (the Fenwick structure
        // has no stale offsets).
        let mut rng = SplitMix64::new(11);
        let mut heights: Vec<f32> = vec![20.0; 8];
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        for round in 0..30 {
            let at = rng.below(heights.len() + 1);
            if rng.below(2) == 0 {
                heights.insert(at, rng.below(30) as f32);
            } else if !heights.is_empty() {
                let at = at.min(heights.len() - 1);
                heights.remove(at);
            }
            summary.rebuild(&heights);
            let mut fresh = HeightSummary::new();
            fresh.rebuild(&heights);
            assert_eq!(summary, fresh, "round {round}");
            let total = naive_prefix(&heights, heights.len()) as f32;
            assert_eq!(summary.total(), total, "round {round}");
            for line in 0..=heights.len() {
                assert_eq!(
                    summary.y_for_line(line),
                    naive_prefix(&heights, line) as f32,
                    "round {round} line {line}"
                );
            }
        }
    }

    #[test]
    fn fractional_heights_agree_between_y_for_line_and_line_at_y() {
        // 18.4 px is the reviewer's fractional case: the exact f64 prefix is
        // not an f32, so the comparison must use the same quantization the
        // getter exposes.
        let heights = vec![18.4f32; 200];
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        for line in 0..heights.len() {
            let y = summary.y_for_line(line);
            assert_eq!(summary.line_at_y(y), Some(line), "line {line} at {y}");
        }
        assert_eq!(summary.y_for_line(heights.len()), summary.total());
        // The review's 0.1 case: ten 0.1 heights round to 1.0.
        let mut summary = HeightSummary::new();
        summary.rebuild(&[0.1; 10]);
        assert_eq!(summary.y_for_line(10), 1.0);
        assert_eq!(summary.line_at_y(1.0), Some(9));
    }

    #[test]
    fn zero_height_lines_are_skipped_by_line_at_y() {
        let heights = [0.0, 20.0, 0.0, 10.0];
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        assert_eq!(summary.line_at_y(0.0), Some(1), "line 0 has no extent");
        assert_eq!(summary.line_at_y(19.9), Some(1));
        assert_eq!(summary.line_at_y(20.0), Some(3), "line 2 has no extent");
        assert_eq!(summary.line_at_y(29.9), Some(3));
        assert_eq!(summary.line_at_y(30.0), Some(3), "clamped to the last line");
        assert_eq!(summary.total(), 30.0);
        assert_eq!(summary.y_for_line(2), 20.0);
        assert_eq!(summary.y_for_line(3), 20.0);
        assert_eq!(summary.y_for_line(4), 30.0);
    }
}
