//! Deterministic layered layout for parsed Mermaid flowcharts.
//!
//! [`layout_diagram`] turns a [`Diagram`](kern_core::mermaid::Diagram) into
//! drawable geometry: node boxes with wrapped label lines, edge polylines
//! between box borders, and a bounded diagram extent.
//!
//! # Algorithm
//!
//! 1. **Sizing.** Each node label is wrapped to the maximum node width with
//!    [`TextMetrics::advance`], and the node is the widest line plus
//!    horizontal padding by the line count times [`TextMetrics::line_height`]
//!    plus vertical padding (clamped to a minimum and a maximum).
//! 2. **Ranking.** Ranks are the longest path from a source, computed with a
//!    Kahn sweep over the parsed edges in declaration order. Nodes left in a
//!    cycle get a rank from their already-ranked predecessors (or rank 0), so
//!    cyclic and self-looping input terminates: the rank of every node is
//!    bounded by the node count.
//! 3. **Placement.** One rank is one row (TD/BT) or column (LR/RL); nodes in
//!    a rank are stacked in declaration order, centered across ranks. BT and
//!    RL mirror the rank axis of TD and LR. A labelled branch reserves space
//!    between the ranks and keeps its text by the split or join's outer node.
//! 4. **Routing.** Forward edges leave one box border and enter the next with
//!    an orthogonal three-segment route; backward (cycle) edges route on the
//!    other side; same-rank edges route sideways; a self-loop is a small hook
//!    on the right border. Every endpoint is exactly on a box border.
//! 5. **Bounding.** The extent is capped at [`MAX_DIAGRAM_WIDTH`] x
//!    [`MAX_DIAGRAM_HEIGHT`]: a pathological diagram is uniformly scaled down
//!    after wrapping wide columns. The painter elides text that no longer
//!    fits inside a scaled node or the space beside a connector.
//!
//! The layout is pure: same diagram, same metrics, same width cap - same
//! output. No hashing order, clock or environment is consulted.

mod sequence;
mod text;
pub use text::layout_text_diagram;

use kern_core::mermaid::{Diagram, DiagramKind, EdgeStyle, NodeShape};

use crate::geometry::{Point, Rect};
use crate::metrics::{TextMetrics, WidgetSize};

/// Widest diagram the layout produces; wider natural layouts are scaled down.
pub const MAX_DIAGRAM_WIDTH: f32 = 560.0;

/// Tallest diagram the layout produces; taller natural layouts are scaled
/// down.
pub const MAX_DIAGRAM_HEIGHT: f32 = 4096.0;

/// Gap between the diagram content and its cell edge.
const MARGIN: f32 = 6.0;
/// Gap between two ranks (rows for TD/BT, columns for LR/RL).
const RANK_GAP: f32 = 30.0;
/// Gap between two nodes inside one rank.
const NODE_GAP: f32 = 14.0;
/// Horizontal label padding inside a node.
const NODE_PAD_X: f32 = 10.0;
/// Vertical label padding inside a node.
const NODE_PAD_Y: f32 = 6.0;
/// Narrowest node.
const MIN_NODE_WIDTH: f32 = 48.0;
/// Widest node before its label wraps.
const MAX_NODE_WIDTH: f32 = 180.0;
/// Shortest node.
const MIN_NODE_HEIGHT: f32 = 24.0;
/// Offset of the self-loop hook from the node border.
const LOOP_REACH: f32 = 12.0;
/// Distance an edge label sits from its edge.
const LABEL_OFFSET: f32 = 3.0;
/// Keep the turn clear of the arrowhead and leave the long leg for the label.
const BRANCH_TURN: f32 = 8.0;

/// One painted line of a node or edge label: its text and top-left position in
/// diagram coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelLine {
    /// The text to draw.
    pub text: String,
    /// Left edge in diagram pixels.
    pub x: f32,
    /// Top edge in diagram pixels (the text cell's top).
    pub y: f32,
    /// Available width after fitting the diagram. Text stays at the editor's
    /// font size, so the painter elides the label to this budget.
    pub max_width: f32,
}

/// One node placed by the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidOutNode {
    /// Index into [`Diagram::nodes`](kern_core::mermaid::Diagram::nodes).
    pub node: usize,
    /// The node box in diagram coordinates.
    pub rect: Rect,
    /// The outline the paint draws.
    pub shape: NodeShape,
    /// Wrapped label lines with their positions.
    pub labels: Vec<LabelLine>,
}

/// One edge placed by the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidOutEdge {
    /// Index into [`Diagram::edges`](kern_core::mermaid::Diagram::edges).
    pub edge: usize,
    /// The polyline: first point on the tail box border, last on the head box
    /// border, in order.
    pub points: Vec<Point>,
    /// Stroke style.
    pub style: EdgeStyle,
    /// Whether the head end carries an arrowhead.
    pub arrow: bool,
    /// The `|label|` text and its position, if any.
    pub label: Option<LabelLine>,
}

/// The geometry of one diagram: its bounded extent, node boxes and edges.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramLayout {
    /// Extent width in pixels (at most [`MAX_DIAGRAM_WIDTH`]).
    pub width: f32,
    /// Extent height in pixels (at most [`MAX_DIAGRAM_HEIGHT`]).
    pub height: f32,
    /// Nodes in declaration order.
    pub nodes: Vec<LaidOutNode>,
    /// Edges in source order.
    pub edges: Vec<LaidOutEdge>,
    /// Sequence lifelines, drawn before the messages.
    pub guides: Vec<[Point; 2]>,
    /// Free-standing lines in a text diagram or source panel.
    pub text: Vec<LabelLine>,
}

impl DiagramLayout {
    /// The size a Mermaid widget reserves.
    pub fn size(&self) -> WidgetSize {
        WidgetSize::new(self.width, self.height)
    }
}

/// Lay out `diagram` for `metrics`.
///
/// `max_width` is the width cap: the natural layout is scaled down uniformly
/// when it is wider (or taller than [`MAX_DIAGRAM_HEIGHT`]). A non-finite or
/// non-positive `max_width` falls back to [`MAX_DIAGRAM_WIDTH`].
pub fn layout_diagram<M: TextMetrics + ?Sized>(
    diagram: &Diagram,
    metrics: &M,
    max_width: f32,
) -> DiagramLayout {
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        MAX_DIAGRAM_WIDTH
    };
    match diagram.kind {
        DiagramKind::Sequence => return sequence::layout(diagram, metrics, max_width),
        DiagramKind::Source => return layout_text_diagram(diagram, metrics, max_width),
        DiagramKind::Flowchart => {}
    }
    let line_height = sanitized(metrics.line_height(), 1.0);
    let vertical = diagram.direction.is_vertical();
    let node_count = diagram.nodes.len();

    // 1. Sizing: wrapped label lines, then the box around them.
    let mut label_lines: Vec<Vec<String>> = Vec::with_capacity(node_count);
    let mut sizes: Vec<(f32, f32)> = Vec::with_capacity(node_count);
    for node in &diagram.nodes {
        // Only the editor presentation adds space for the sloping edges.
        // Standalone parser clients keep the original fixed node metrics.
        let diamond = node.shape == NodeShape::Diamond
            && (metrics.document_layout() || !diagram.source.is_empty());
        let budget = (MAX_NODE_WIDTH - 2.0 * NODE_PAD_X) / if diamond { 1.8 } else { 1.0 };
        let lines = wrap_label(metrics, &node.label, budget);
        let text_width = lines
            .iter()
            .map(|line| text_advance(metrics, line))
            .fold(0.0f32, f32::max);
        // At a diamond's text corners both the horizontal and vertical
        // insets matter. Fit a full text cell inside the sloping sides.
        let width = if diamond {
            1.8 * text_width + 2.0 * NODE_PAD_X
        } else {
            text_width + 2.0 * NODE_PAD_X
        }
        .clamp(MIN_NODE_WIDTH, MAX_NODE_WIDTH);
        let height = (lines.len() as f32 * line_height * if diamond { 2.5 } else { 1.0 }
            + 2.0 * NODE_PAD_Y)
            .max(MIN_NODE_HEIGHT);
        label_lines.push(lines);
        sizes.push((width, height));
    }

    // 2. Ranking: longest path from a source, cycle-tolerant.
    let ranks = ranks(diagram);
    let max_rank = ranks.iter().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (node, &rank) in ranks.iter().enumerate() {
        layers[rank].push(node);
    }

    // At a split each destination gets a separate label, and at a join
    // each source does. Keep all connectors crossing that gap on the same
    // side of the text, including siblings with no label.
    let mut gaps = vec![RANK_GAP; layers.len()];
    let mut labelled = vec![false; layers.len()];
    let mut slot_widths: Vec<_> = sizes.iter().map(|&(width, _)| width).collect();
    let mut top_inset = 0.0;
    for edge in &diagram.edges {
        let (Some(text), Some(&a), Some(&b)) =
            (&edge.label, ranks.get(edge.from), ranks.get(edge.to))
        else {
            continue;
        };
        if a.abs_diff(b) != 1 {
            continue;
        }
        let gap = a.min(b);
        labelled[gap] = true;
        let label_width = text_advance(metrics, text).min(MAX_NODE_WIDTH);
        if vertical {
            // The label goes beside the long vertical leg. Widen its slot,
            // leaving the node box and its text at their measured size.
            let branch = if layers[a].len() > layers[b].len() {
                edge.from
            } else {
                edge.to
            };
            let min_width = 2.0 * (label_width + LABEL_OFFSET + 2.0);
            slot_widths[branch] = slot_widths[branch].max(min_width);
            gaps[gap] = gaps[gap].max(line_height + BRANCH_TURN + 2.0);
        } else {
            // A label above a horizontal leg must fit before the arrow and
            // above the center of even the topmost node.
            gaps[gap] = gaps[gap].max(label_width + RANK_GAP);
            top_inset = (line_height * 0.5 + LABEL_OFFSET - NODE_PAD_Y).max(0.0);
        }
    }

    if !vertical {
        if let Some(widths) = column_limits(
            diagram,
            metrics,
            &layers,
            &sizes,
            &mut gaps[..max_rank],
            max_width,
        ) {
            for (i, node) in diagram.nodes.iter().enumerate() {
                let cap = widths[ranks[i]];
                if sizes[i].0 <= cap {
                    continue;
                }
                let lines = wrap_label(
                    metrics,
                    &node.label,
                    cap - 2.0 * compact_padding(node.shape),
                );
                // A diamond narrows above and below its center. Its outer
                // lines need more space than the same text in a rectangle.
                let factor = if node.shape == NodeShape::Diamond {
                    2.5
                } else {
                    1.0
                };
                let height = lines.len() as f32 * line_height * factor + 2.0 * NODE_PAD_Y;
                sizes[i] = (cap, height.max(MIN_NODE_HEIGHT));
                label_lines[i] = lines;
            }
        }
    }

    // 3. Placement: rank extent along the flow axis, node stack across it.
    let mut rank_extent = vec![0.0f32; layers.len()];
    let mut cross_extent = vec![0.0f32; layers.len()];
    for (index, layer) in layers.iter().enumerate() {
        for &node in layer {
            let (width, height) = sizes[node];
            if vertical {
                rank_extent[index] = rank_extent[index].max(height);
                cross_extent[index] += slot_widths[node];
            } else {
                rank_extent[index] = rank_extent[index].max(width);
                cross_extent[index] += height;
            }
        }
        if layer.len() > 1 {
            cross_extent[index] += NODE_GAP * (layer.len() - 1) as f32;
        }
    }
    let cross_total = cross_extent.iter().copied().fold(0.0f32, f32::max);
    let mut rank_offset = vec![0.0f32; layers.len()];
    for index in 1..layers.len() {
        rank_offset[index] = rank_offset[index - 1] + rank_extent[index - 1] + gaps[index - 1];
    }
    let rank_total =
        rank_offset.last().copied().unwrap_or(0.0) + rank_extent.last().copied().unwrap_or(0.0);

    let mut rects = vec![Rect::new(0.0, 0.0, 0.0, 0.0); node_count];
    for (index, layer) in layers.iter().enumerate() {
        let mut cross = MARGIN + (cross_total - cross_extent[index]) / 2.0;
        for &node in layer {
            let (width, height) = sizes[node];
            let (x, y) = if vertical {
                (
                    cross + (slot_widths[node] - width) * 0.5,
                    MARGIN + rank_offset[index],
                )
            } else {
                (MARGIN + rank_offset[index], top_inset + cross)
            };
            rects[node] = Rect::new(x, y, width, height);
            cross += if vertical { slot_widths[node] } else { height } + NODE_GAP;
        }
    }
    // BT and RL mirror the rank axis inside the content box.
    if diagram.direction.is_reversed() {
        for rect in &mut rects {
            if vertical {
                rect.y = 2.0 * MARGIN + rank_total - rect.y - rect.height;
            } else {
                rect.x = 2.0 * MARGIN + rank_total - rect.x - rect.width;
            }
        }
    }

    let mut width = 2.0 * MARGIN + if vertical { cross_total } else { rank_total };
    let mut height = 2.0 * MARGIN
        + if vertical {
            rank_total
        } else {
            top_inset + cross_total
        };

    // 4. Routing: edges between the placed boxes.
    let mut edges: Vec<LaidOutEdge> = Vec::with_capacity(diagram.edges.len());
    for (edge_index, edge) in diagram.edges.iter().enumerate() {
        // A hand-built `Diagram` can name a node that does not exist: skip the
        // edge instead of panicking (the parser never produces one).
        let (Some(&from), Some(&to), Some(&from_rank), Some(&to_rank)) = (
            rects.get(edge.from),
            rects.get(edge.to),
            ranks.get(edge.from),
            ranks.get(edge.to),
        ) else {
            continue;
        };
        let mut points = route(from, to, from_rank, to_rank, vertical, edge.from == edge.to);
        let branch = from_rank.abs_diff(to_rank) == 1 && labelled[from_rank.min(to_rank)];
        let join = layers[from_rank].len() > layers[to_rank].len();
        if branch {
            move_branch_turn(&mut points, vertical, join);
        }
        let label = edge.label.as_ref().and_then(|text| {
            let anchor = if branch {
                let leg = if join {
                    &points[..2]
                } else {
                    &points[points.len() - 2..]
                };
                label_anchor(leg)?
            } else {
                label_anchor(&points)?
            };
            let text_width = text_advance(metrics, text).min(MAX_NODE_WIDTH);
            let (x, y) = if anchor.horizontal {
                (
                    anchor.point.x - text_width / 2.0,
                    anchor.point.y - line_height - LABEL_OFFSET,
                )
            } else {
                (
                    anchor.point.x + LABEL_OFFSET,
                    anchor.point.y - line_height / 2.0,
                )
            };
            Some(LabelLine {
                text: text.clone(),
                x,
                y,
                max_width: text_width + 2.0,
            })
        });
        for point in &points {
            width = width.max(point.x + MARGIN);
            height = height.max(point.y + MARGIN);
        }
        edges.push(LaidOutEdge {
            edge: edge_index,
            points,
            style: edge.style,
            arrow: edge.arrow,
            label,
        });
    }

    // 5. Bounding: uniform downscale of a pathological layout.
    let scale = (max_width / width)
        .min(MAX_DIAGRAM_HEIGHT / height)
        .min(1.0);
    if scale < 1.0 {
        for rect in &mut rects {
            rect.x *= scale;
            rect.y *= scale;
            rect.width *= scale;
            rect.height *= scale;
        }
        for edge in &mut edges {
            for point in &mut edge.points {
                point.x *= scale;
                point.y *= scale;
            }
            if let Some(label) = &mut edge.label {
                label.x *= scale;
                label.y = (label.y + line_height * 0.5) * scale - line_height * 0.5;
                label.max_width *= scale;
            }
        }
        width *= scale;
        height *= scale;
    }

    let nodes = rects
        .iter()
        .enumerate()
        .map(|(node, rect)| {
            let lines = &label_lines[node];
            let visible = if line_height > 0.0 {
                lines
                    .len()
                    .min(((rect.height - 2.0) / line_height) as usize)
            } else {
                lines.len()
            };
            let top = rect.y + (rect.height - visible as f32 * line_height) * 0.5;
            let labels = lines
                .iter()
                .take(visible)
                .enumerate()
                .map(|(index, text)| LabelLine {
                    text: text.clone(),
                    x: rect.x + ((rect.width - text_advance(metrics, text)) * 0.5).max(2.0),
                    y: top + index as f32 * line_height,
                    max_width: (rect.width - 4.0).max(0.0),
                })
                .collect();
            LaidOutNode {
                node,
                rect: *rect,
                shape: diagram.nodes[node].shape,
                labels,
            }
        })
        .collect();

    DiagramLayout {
        width: finite_or(width, MAX_DIAGRAM_WIDTH),
        height: finite_or(height, MAX_DIAGRAM_HEIGHT),
        nodes,
        edges,
        guides: Vec::new(),
        text: Vec::new(),
    }
}

/// A metric value made finite and non-negative.
fn sanitized(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

/// `value` if finite and non-negative, else `fallback`.
fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        fallback
    }
}

/// Advance of `text` under `metrics`, sanitized per char.
fn text_advance<M: TextMetrics + ?Sized>(metrics: &M, text: &str) -> f32 {
    text.chars()
        .map(|ch| sanitized(metrics.advance(ch), 0.0))
        .fold(0.0f32, |sum, advance| sum + advance)
}

fn compact_padding(shape: NodeShape) -> f32 {
    if shape == NodeShape::Diamond {
        NODE_PAD_X
    } else {
        6.0
    }
}

/// Reflow a wide horizontal graph before scaling. Keep words intact when
/// possible by budgeting each column for its widest unbreakable part.
fn column_limits<M: TextMetrics + ?Sized>(
    diagram: &Diagram,
    metrics: &M,
    layers: &[Vec<usize>],
    sizes: &[(f32, f32)],
    gaps: &mut [f32],
    max_width: f32,
) -> Option<Vec<f32>> {
    let natural: f32 = layers
        .iter()
        .map(|layer| layer.iter().map(|&i| sizes[i].0).fold(0.0, f32::max))
        .sum();
    let available = max_width - 2.0 * MARGIN - gaps.iter().sum::<f32>();
    if natural <= available {
        return None;
    }
    // Keep at least 24 pixels for an elbow, an arrowhead and clearance.
    let saving = RANK_GAP - 24.0;
    let available = available + saving * gaps.len() as f32;
    let count = layers.len() as f32;
    if available < MIN_NODE_WIDTH * count {
        return None;
    }
    for gap in gaps {
        *gap -= saving;
    }
    let mut widths: Vec<_> = layers
        .iter()
        .map(|layer| {
            layer
                .iter()
                .map(|&i| {
                    let node = &diagram.nodes[i];
                    let widest = node
                        .label
                        .split_whitespace()
                        .flat_map(|word| word.split_inclusive('-'))
                        .map(|part| text_advance(metrics, part))
                        .fold(0.0, f32::max);
                    widest + 2.0 * compact_padding(node.shape)
                })
                .fold(MIN_NODE_WIDTH, f32::max)
        })
        .collect();
    let spare = available - widths.iter().sum::<f32>();
    for width in &mut widths {
        *width = if spare >= 0.0 {
            *width + spare / count
        } else {
            available / count
        };
    }
    Some(widths)
}

/// Greedy word wrap of `label` to `max_width` pixels.
///
/// A word wider than the limit is hard-broken at char boundaries, so the
/// result is bounded for any label. At least one line is always returned.
fn wrap_label<M: TextMetrics + ?Sized>(metrics: &M, label: &str, max_width: f32) -> Vec<String> {
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        MAX_NODE_WIDTH - 2.0 * NODE_PAD_X
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.0f32;
    for word in label.split_whitespace() {
        let word_width = text_advance(metrics, word);
        let space_width = if current.is_empty() {
            0.0
        } else {
            text_advance(metrics, " ")
        };
        if !current.is_empty() && current_width + space_width + word_width > max_width {
            lines.push(std::mem::take(&mut current));
            current_width = 0.0;
        }
        if word_width > max_width && current.is_empty() {
            // Break compounds at their hyphens before splitting a word.
            for part in word.split_inclusive('-') {
                if !current.is_empty() && current_width + text_advance(metrics, part) > max_width {
                    lines.push(std::mem::take(&mut current));
                    current_width = 0.0;
                }
                for ch in part.chars() {
                    let advance = sanitized(metrics.advance(ch), 0.0);
                    if !current.is_empty() && current_width + advance > max_width {
                        lines.push(std::mem::take(&mut current));
                        current_width = 0.0;
                    }
                    current.push(ch);
                    current_width += advance;
                }
            }
            continue;
        }
        if !current.is_empty() {
            current.push(' ');
            current_width += space_width;
        }
        current.push_str(word);
        current_width += word_width;
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// Longest-path ranks with cycle tolerance (see the module docs).
fn ranks(diagram: &Diagram) -> Vec<usize> {
    let node_count = diagram.nodes.len();
    let mut rank = vec![usize::MAX; node_count];
    let mut indegree = vec![0usize; node_count];
    for edge in &diagram.edges {
        if edge.from < node_count && edge.to < node_count {
            indegree[edge.to] = indegree[edge.to].saturating_add(1);
        }
    }
    let mut queue: std::collections::VecDeque<usize> = (0..node_count)
        .filter(|&node| indegree[node] == 0)
        .collect();
    while let Some(node) = queue.pop_front() {
        // A source starts at rank 0: it is only in the queue because nothing
        // points at it, and it may have been queued with no rank yet.
        if rank[node] == usize::MAX {
            rank[node] = 0;
        }
        for edge in &diagram.edges {
            if edge.from != node || edge.to >= node_count {
                continue;
            }
            let candidate = rank[node]
                .saturating_add(1)
                .min(node_count.saturating_sub(1));
            if rank[edge.to] == usize::MAX || candidate > rank[edge.to] {
                rank[edge.to] = candidate;
            }
            indegree[edge.to] = indegree[edge.to].saturating_sub(1);
            if indegree[edge.to] == 0 {
                queue.push_back(edge.to);
            }
        }
    }
    // Nodes left in a cycle: rank from an already-ranked predecessor, or 0.
    for node in 0..node_count {
        if rank[node] != usize::MAX {
            continue;
        }
        let best = diagram
            .edges
            .iter()
            .filter(|edge| {
                edge.to == node && edge.from < node_count && rank[edge.from] != usize::MAX
            })
            .map(|edge| {
                rank[edge.from]
                    .saturating_add(1)
                    .min(node_count.saturating_sub(1))
            })
            .max();
        rank[node] = best.unwrap_or(0);
    }
    rank
}

/// The orthogonal polyline of one edge between two boxes.
fn route(
    from: Rect,
    to: Rect,
    from_rank: usize,
    to_rank: usize,
    vertical: bool,
    self_loop: bool,
) -> Vec<Point> {
    let from_cx = from.x + from.width / 2.0;
    let from_cy = from.y + from.height / 2.0;
    let to_cx = to.x + to.width / 2.0;
    let to_cy = to.y + to.height / 2.0;
    if self_loop {
        let x = from.right();
        let y = from_cy;
        return vec![
            Point::new(x, y - 6.0),
            Point::new(x + LOOP_REACH, y - 6.0),
            Point::new(x + LOOP_REACH, y + 6.0),
            Point::new(x, y + 6.0),
        ];
    }
    if from_rank == to_rank {
        // Same rank: route sideways (vertical flow) or between rows
        // (horizontal flow).
        if vertical {
            let (start, end, mid_x) = if to_cx >= from_cx {
                (
                    Point::new(from.right(), from_cy),
                    Point::new(to.x, to_cy),
                    (from.right() + to.x) / 2.0,
                )
            } else {
                (
                    Point::new(from.x, from_cy),
                    Point::new(to.right(), to_cy),
                    (from.x + to.right()) / 2.0,
                )
            };
            return vec![
                start,
                Point::new(mid_x, start.y),
                Point::new(mid_x, end.y),
                end,
            ];
        }
        let (start, end, mid_y) = if to_cy >= from_cy {
            (
                Point::new(from_cx, from.bottom()),
                Point::new(to_cx, to.y),
                (from.bottom() + to.y) / 2.0,
            )
        } else {
            (
                Point::new(from_cx, from.y),
                Point::new(to_cx, to.bottom()),
                (from.y + to.bottom()) / 2.0,
            )
        };
        return vec![
            start,
            Point::new(start.x, mid_y),
            Point::new(end.x, mid_y),
            end,
        ];
    }
    // Direction is decided by where the boxes actually are, not by rank
    // order: BT/RL mirror the ranks, so a "forward" edge can point up or
    // left on screen and must still leave the facing border.
    let forward = if vertical {
        to_cy >= from_cy
    } else {
        to_cx >= from_cx
    };
    if vertical {
        if forward {
            let start = Point::new(from_cx, from.bottom());
            let end = Point::new(to_cx, to.y);
            let mid_y = (start.y + end.y) / 2.0;
            if (start.x - end.x).abs() < 0.5 {
                vec![start, end]
            } else {
                vec![
                    start,
                    Point::new(start.x, mid_y),
                    Point::new(end.x, mid_y),
                    end,
                ]
            }
        } else {
            let start = Point::new(from_cx, from.y);
            let end = Point::new(to_cx, to.bottom());
            let mid_y = (start.y + end.y) / 2.0;
            if (start.x - end.x).abs() < 0.5 {
                vec![start, end]
            } else {
                vec![
                    start,
                    Point::new(start.x, mid_y),
                    Point::new(end.x, mid_y),
                    end,
                ]
            }
        }
    } else if forward {
        let start = Point::new(from.right(), from_cy);
        let end = Point::new(to.x, to_cy);
        let mid_x = (start.x + end.x) / 2.0;
        if (start.y - end.y).abs() < 0.5 {
            vec![start, end]
        } else {
            vec![
                start,
                Point::new(mid_x, start.y),
                Point::new(mid_x, end.y),
                end,
            ]
        }
    } else {
        let start = Point::new(from.x, from_cy);
        let end = Point::new(to.right(), to_cy);
        let mid_x = (start.x + end.x) / 2.0;
        if (start.y - end.y).abs() < 0.5 {
            vec![start, end]
        } else {
            vec![
                start,
                Point::new(mid_x, start.y),
                Point::new(mid_x, end.y),
                end,
            ]
        }
    }
}

/// Place a split close to the source and a join close to the destination.
/// A straight edge has no bend and already has the whole gap for its label.
fn move_branch_turn(points: &mut [Point], vertical: bool, join: bool) {
    let [start, first, second, end] = points else {
        return;
    };
    let bend = |a: f32, b: f32| {
        let step = (b - a).signum() * BRANCH_TURN;
        if join {
            b - step
        } else {
            a + step
        }
    };
    if vertical {
        first.y = bend(start.y, end.y);
        second.y = first.y;
    } else {
        first.x = bend(start.x, end.x);
        second.x = first.x;
    }
}

/// Where an edge label sits: the midpoint of the longest segment, and whether
/// that segment is horizontal.
struct LabelAnchor {
    point: Point,
    horizontal: bool,
}

fn label_anchor(points: &[Point]) -> Option<LabelAnchor> {
    let mut best: Option<(f32, LabelAnchor)> = None;
    for pair in points.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        let length = (dx * dx + dy * dy).sqrt();
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let anchor = LabelAnchor {
            point: Point::new((pair[0].x + pair[1].x) / 2.0, (pair[0].y + pair[1].y) / 2.0),
            horizontal: dx.abs() >= dy.abs(),
        };
        if best
            .as_ref()
            .map_or(true, |(best_length, _)| length > *best_length)
        {
            best = Some((length, anchor));
        }
    }
    best.map(|(_, anchor)| anchor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::MockMetrics;
    use kern_core::mermaid::{parse, DiagramEdge, DiagramNode, Direction};
    use kern_core::rng::SplitMix64;

    fn diagram(source: &str) -> Diagram {
        parse(source).unwrap_or_else(|error| panic!("{source:?}: {error}"))
    }

    fn text(id: &str, label: &str) -> DiagramNode {
        DiagramNode {
            id: id.to_string(),
            label: label.to_string(),
            shape: NodeShape::Rectangle,
        }
    }

    fn edge(from: usize, to: usize) -> DiagramEdge {
        DiagramEdge {
            from,
            to,
            label: None,
            style: EdgeStyle::Solid,
            arrow: true,
        }
    }

    #[test]
    fn ranks_increase_along_a_chain_and_tolerate_cycles() {
        assert_eq!(ranks(&diagram("graph TD\n A --> B --> C")), vec![0, 1, 2]);
        // A diamond: both branches rank after the split and before the join.
        assert_eq!(
            ranks(&diagram("graph TD\n A --> B\n A --> C\n B --> D\n C --> D")),
            vec![0, 1, 1, 2]
        );
        // A two-node cycle: no source, still ranked and bounded.
        let cycle = ranks(&diagram("graph TD\n A --> B --> A"));
        assert_eq!(cycle.len(), 2);
        assert!(cycle.iter().all(|&rank| rank < 2));
        assert_ne!(cycle[0], cycle[1], "a cycle is spread over ranks");
        // A self loop keeps its node at rank 0.
        assert_eq!(ranks(&diagram("graph TD\n A --> A")), vec![0]);
    }

    #[test]
    fn ranks_follow_the_declared_direction() {
        let source = "graph TD\n A --> B --> C";
        let metrics = MockMetrics::monospace();
        let td = layout_diagram(&diagram(source), &metrics, MAX_DIAGRAM_WIDTH);
        // TD: A above B above C.
        assert!(td.nodes[0].rect.y < td.nodes[1].rect.y);
        assert!(td.nodes[1].rect.y < td.nodes[2].rect.y);

        let lr = layout_diagram(
            &diagram("graph LR\n A --> B --> C"),
            &metrics,
            MAX_DIAGRAM_WIDTH,
        );
        assert!(lr.nodes[0].rect.x < lr.nodes[1].rect.x);
        assert!(lr.nodes[1].rect.x < lr.nodes[2].rect.x);

        // BT/RL mirror the rank axis of TD/LR.
        let bt = layout_diagram(
            &diagram("graph BT\n A --> B --> C"),
            &metrics,
            MAX_DIAGRAM_WIDTH,
        );
        assert!(bt.nodes[0].rect.y > bt.nodes[1].rect.y);
        assert!(bt.nodes[1].rect.y > bt.nodes[2].rect.y);
        assert_eq!(bt.height, td.height);

        let rl = layout_diagram(
            &diagram("graph RL\n A --> B --> C"),
            &metrics,
            MAX_DIAGRAM_WIDTH,
        );
        assert!(rl.nodes[0].rect.x > rl.nodes[1].rect.x);
        assert!(rl.nodes[1].rect.x > rl.nodes[2].rect.x);
        assert_eq!(rl.width, lr.width);
    }

    #[test]
    fn layout_is_deterministic() {
        let source = "graph LR\n A[one] -->|x| B{two}\n B --> C(three) --> A";
        let metrics = MockMetrics::proportional();
        let first = layout_diagram(&diagram(source), &metrics, MAX_DIAGRAM_WIDTH);
        let second = layout_diagram(&diagram(source), &metrics, MAX_DIAGRAM_WIDTH);
        assert_eq!(first, second);
    }

    #[test]
    fn wide_flowcharts_wrap_each_column_before_shrinking_the_text_cells() {
        let fixture =
            include_str!("../../../../test-fixtures/readme-showcase.md").replace("\r\n", "\n");
        let body = fixture
            .split_once("```mermaid\n")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        for direction in ["LR", "RL"] {
            let graph = diagram(&body.replace("flowchart LR", &format!("flowchart {direction}")));
            for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                let layout = layout_diagram(&graph, &metrics, MAX_DIAGRAM_WIDTH);
                assert!(layout.width <= MAX_DIAGRAM_WIDTH + 0.01);
                for node in &layout.nodes {
                    let actual = node
                        .labels
                        .iter()
                        .map(|label| label.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let original = &graph.nodes[node.node].label;
                    assert_eq!(&actual.replace("- ", "-"), original, "{direction} {node:?}");
                    for label in &node.labels {
                        assert!(text_advance(&metrics, &label.text) <= label.max_width);
                        assert!(label.y >= node.rect.y);
                        assert!(label.y + metrics.line_height() <= node.rect.bottom());
                    }
                }
            }
        }
    }

    #[test]
    fn branch_labels_fit_between_nodes_in_both_flow_axes() {
        for direction in ["LR", "RL", "TD", "BT"] {
            for links in [
                "A -->|Rich| B\nA -->|ASCII| C\nA -->|Official| D",
                "B -->|Rich| A\nC -->|ASCII| A\nD -->|Official| A",
            ] {
                let input = diagram(&format!("flowchart {direction}\n{links}"));
                for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                    let layout = layout_diagram(&input, &metrics, MAX_DIAGRAM_WIDTH);
                    let mut seen = Vec::new();
                    for edge in &layout.edges {
                        let label = edge.label.as_ref().expect("room for the full label");
                        assert_eq!(Some(&label.text), input.edges[edge.edge].label.as_ref());
                        let rect = Rect::new(
                            label.x,
                            label.y,
                            text_advance(&metrics, &label.text),
                            metrics.line_height(),
                        );
                        let separate = |r: Rect| {
                            r.x >= rect.right()
                                || rect.x >= r.right()
                                || r.y >= rect.bottom()
                                || rect.y >= r.bottom()
                        };
                        assert!(
                            rect.x >= 0.0
                                && rect.y >= 0.0
                                && rect.right() <= layout.width
                                && rect.bottom() <= layout.height,
                            "{direction} {label:?}"
                        );
                        assert!(
                            layout.nodes.iter().all(|node| separate(node.rect)),
                            "{direction} {label:?} intersects a node"
                        );
                        assert!(
                            seen.iter().copied().all(separate),
                            "{direction} {label:?} intersects an edge label"
                        );
                        seen.push(rect);
                    }
                }
            }
        }
    }

    #[test]
    fn cycles_and_self_loops_terminate() {
        for source in [
            "graph TD\n A --> B --> A",
            "graph TD\n A --> A",
            "graph LR\n A --> B --> C --> A\n C --> C",
            "graph TD\n A --> B\n C --> D\n D --> C\n B --> C",
        ] {
            let layout = layout_diagram(
                &diagram(source),
                &MockMetrics::monospace(),
                MAX_DIAGRAM_WIDTH,
            );
            assert!(layout.width.is_finite() && layout.width > 0.0, "{source}");
            assert!(layout.height.is_finite() && layout.height > 0.0, "{source}");
            assert_eq!(layout.nodes.len(), diagram(source).nodes.len());
            // Bounded ranks: every node sits inside the extent.
            for node in &layout.nodes {
                assert!(node.rect.right() <= layout.width + 0.01, "{source}");
                assert!(node.rect.bottom() <= layout.height + 0.01, "{source}");
            }
        }
    }

    #[test]
    fn node_sizes_come_from_measured_text_plus_padding() {
        let metrics = MockMetrics::monospace();
        let short = layout_diagram(&diagram("graph TD\n A[x]"), &metrics, MAX_DIAGRAM_WIDTH);
        let long = layout_diagram(
            &diagram("graph TD\n A[a much longer label]"),
            &metrics,
            MAX_DIAGRAM_WIDTH,
        );
        let short_rect = short.nodes[0].rect;
        let long_rect = long.nodes[0].rect;
        // The label is measured with the metrics, not guessed.
        assert_eq!(
            short_rect.width,
            (text_advance(&metrics, "x") + 2.0 * NODE_PAD_X).max(MIN_NODE_WIDTH)
        );
        assert!(long_rect.width > short_rect.width);
        // Padding: the box is taller than one line by twice the vertical pad.
        assert_eq!(short_rect.height, metrics.line_height() + 2.0 * NODE_PAD_Y);
        // A long label wraps instead of growing without bound.
        let huge = layout_diagram(
            &diagram(&format!("graph TD\n A[{}]", "word ".repeat(60))),
            &metrics,
            MAX_DIAGRAM_WIDTH,
        );
        assert!(huge.nodes[0].rect.width <= MAX_NODE_WIDTH);
        assert!(huge.nodes[0].labels.len() > 1, "the label wrapped");
    }

    #[test]
    fn edge_endpoints_lie_on_box_borders() {
        for direction in ["TD", "BT", "LR", "RL"] {
            let source = diagram(&format!(
                "graph {direction}\n A[one] --> B[two]\n B --> C[three]\n C --> A\n C --> C"
            ));
            let layout = layout_diagram(&source, &MockMetrics::monospace(), MAX_DIAGRAM_WIDTH);
            for edge in &layout.edges {
                let from = layout.nodes[source.edges[edge.edge].from].rect;
                let to = layout.nodes[source.edges[edge.edge].to].rect;
                let first = edge.points.first().expect("non-empty polyline");
                let last = edge.points.last().expect("non-empty polyline");
                assert!(
                    on_border(from, *first),
                    "{direction}: {edge:?} first {first:?} on {from:?}"
                );
                assert!(
                    on_border(to, *last),
                    "{direction}: {edge:?} last {last:?} on {to:?}"
                );
            }
        }
    }

    /// Whether `point` lies on the border of `rect` (within rounding).
    fn on_border(rect: Rect, point: Point) -> bool {
        let eps = 0.01;
        let inside_x = point.x >= rect.x - eps && point.x <= rect.right() + eps;
        let inside_y = point.y >= rect.y - eps && point.y <= rect.bottom() + eps;
        let on_vertical = (point.x - rect.x).abs() < eps || (point.x - rect.right()).abs() < eps;
        let on_horizontal = (point.y - rect.y).abs() < eps || (point.y - rect.bottom()).abs() < eps;
        inside_x && inside_y && (on_vertical || on_horizontal)
    }

    #[test]
    fn a_pathological_diagram_is_bounded() {
        let mut source = String::from("graph LR\n");
        for i in 0..64 {
            source.push_str(&format!(" N{i}[node {i} with a fairly long label]\n"));
            if i > 0 {
                source.push_str(&format!(" N{} --> N{i}\n", i - 1));
            }
        }
        let diagram = diagram(&source);
        let metrics = MockMetrics::monospace();
        // Without the width cap the diagram is far wider than a widget may be.
        let natural = layout_diagram(&diagram, &metrics, 100_000.0);
        assert!(natural.width > MAX_DIAGRAM_WIDTH, "{}", natural.width);
        // With it, the layout is scaled down exactly to the cap and every box
        // stays inside.
        let layout = layout_diagram(&diagram, &metrics, MAX_DIAGRAM_WIDTH);
        assert!(
            (layout.width - MAX_DIAGRAM_WIDTH).abs() < 0.5,
            "{}",
            layout.width
        );
        assert!(
            layout.height <= MAX_DIAGRAM_HEIGHT + 0.01,
            "{}",
            layout.height
        );
        for node in &layout.nodes {
            assert!(node.rect.x.is_finite() && node.rect.y.is_finite());
            assert!(node.rect.width.is_finite() && node.rect.height.is_finite());
            assert!(node.rect.right() <= layout.width + 0.01);
        }
    }

    #[test]
    fn an_empty_diagram_lays_out_to_its_margins() {
        let layout = layout_diagram(
            &diagram("graph TD"),
            &MockMetrics::monospace(),
            MAX_DIAGRAM_WIDTH,
        );
        assert!(layout.nodes.is_empty());
        assert!(layout.edges.is_empty());
        assert_eq!(layout.width, 2.0 * MARGIN);
        assert_eq!(layout.height, 2.0 * MARGIN);
    }

    #[test]
    fn out_of_range_edge_endpoints_are_skipped_not_panicked() {
        // `Diagram` fields are public: a hand-built one can be inconsistent.
        let diagram = Diagram {
            kind: kern_core::mermaid::DiagramKind::Flowchart,
            source: "".into(),
            direction: Direction::TopDown,
            nodes: vec![text("A", "A")],
            edges: vec![edge(0, 5), edge(7, 0), edge(3, 3)],
        };
        let layout = layout_diagram(&diagram, &MockMetrics::monospace(), MAX_DIAGRAM_WIDTH);
        assert_eq!(layout.nodes.len(), 1);
        assert!(layout.edges.is_empty());
        assert!(layout.width.is_finite() && layout.width > 0.0);
        assert!(layout.height.is_finite() && layout.height > 0.0);
    }

    #[test]
    fn a_non_finite_width_falls_back_to_the_cap() {
        let source = diagram("graph TD\n A --> B");
        let metrics = MockMetrics::monospace();
        let capped = layout_diagram(&source, &metrics, MAX_DIAGRAM_WIDTH);
        assert_eq!(layout_diagram(&source, &metrics, f32::NAN), capped);
        assert_eq!(layout_diagram(&source, &metrics, -5.0), capped);
    }

    #[test]
    fn seeded_random_diagrams_are_bounded_and_deterministic() {
        let metrics = MockMetrics::proportional();
        let mut rng = SplitMix64::new(0x0046_0046);
        for _ in 0..200 {
            let node_count = 1 + rng.below(20);
            let mut diagram = Diagram {
                kind: kern_core::mermaid::DiagramKind::Flowchart,
                source: "".into(),
                direction: [
                    Direction::TopDown,
                    Direction::BottomUp,
                    Direction::LeftRight,
                    Direction::RightLeft,
                ][rng.below(4)],
                nodes: (0..node_count)
                    .map(|i| {
                        let words = ["a", "bb", "label", "a longer label", "✓", ""];
                        text(
                            &format!("N{i}"),
                            &format!("{}{}", words[rng.below(words.len())], i),
                        )
                    })
                    .collect(),
                edges: Vec::new(),
            };
            for _ in 0..rng.below(40) {
                diagram
                    .edges
                    .push(edge(rng.below(node_count), rng.below(node_count)));
            }
            if rng.below(3) == 0 {
                if let Some(last) = diagram.edges.last_mut() {
                    last.label = Some("edge label".to_string());
                }
            }
            let first = layout_diagram(&diagram, &metrics, MAX_DIAGRAM_WIDTH);
            assert_eq!(first, layout_diagram(&diagram, &metrics, MAX_DIAGRAM_WIDTH));
            assert!(first.width <= MAX_DIAGRAM_WIDTH + 0.01, "{}", first.width);
            assert!(
                first.height <= MAX_DIAGRAM_HEIGHT + 0.01,
                "{}",
                first.height
            );
            for node in &first.nodes {
                assert!(node.rect.x.is_finite() && node.rect.y.is_finite());
                assert!(node.rect.width >= 0.0 && node.rect.height >= 0.0);
            }
            for edge in &first.edges {
                assert!(edge.points.len() >= 2);
                for point in &edge.points {
                    assert!(point.x.is_finite() && point.y.is_finite());
                }
            }
        }
    }
}
