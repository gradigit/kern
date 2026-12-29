//! Monospaced diagrams. If the available width cannot hold the participants
//! or boxes, spell out each connection and wrap at shaped cluster boundaries.

use super::*;
use crate::ShapeStyle;

const MONO: ShapeStyle = ShapeStyle::MONOSPACE;

/// A lightweight text diagram for the available column. Source-only families
/// keep their exact body, including indentation.
pub fn layout_text_diagram<M: TextMetrics + ?Sized>(
    diagram: &Diagram,
    metrics: &M,
    width: f32,
) -> DiagramLayout {
    let width = if width.is_finite() && width > 0. {
        width
    } else {
        MAX_DIAGRAM_WIDTH
    };
    let line = sanitized(metrics.line_height(), 18.).max(1.);
    let pad = MARGIN.min(width * 0.1);
    let available = (width - 2. * pad).max(1.);
    let unit = sanitized(metrics.advance_styled('M', MONO), 8.).max(1.);
    let columns = ((available / unit).floor() as usize).min(256);
    let rows = match diagram.kind {
        DiagramKind::Sequence => sequence(diagram, columns),
        DiagramKind::Flowchart => graph(diagram, columns),
        DiagramKind::Source => Some(
            diagram
                .source
                .lines()
                .map(|line| line.replace('\t', "    "))
                .collect(),
        ),
    }
    .unwrap_or_else(|| connections(diagram));
    let mut text = Vec::with_capacity(rows.len());
    for row in rows {
        let mut push = |s: &str| {
            text.push(LabelLine {
                x: pad,
                y: pad + line * text.len() as f32,
                max_width: available,
                text: s.to_owned(),
            });
        };
        let shaped = metrics.shape_styled(&row, MONO);
        if shaped.advance <= available + 0.05 || !shaped.is_valid_for(&row) {
            push(&row);
            continue;
        }
        let mut x = 0.;
        let mut start = 0;
        for cluster in shaped.clusters {
            if x + cluster.advance > available + 0.05 && cluster.range.start > start {
                push(&row[start..cluster.range.start]);
                start = cluster.range.start;
                x = 0.;
            }
            x += cluster.advance;
        }
        push(&row[start..]);
    }
    let height = line * text.len().max(1) as f32 + 2. * pad;
    DiagramLayout {
        width,
        height,
        text,
        guides: vec![],
        nodes: vec![],
        edges: vec![],
    }
}

fn connections(diagram: &Diagram) -> Vec<String> {
    let mut rows = Vec::new();
    let mut linked = vec![false; diagram.nodes.len()];
    for edge in &diagram.edges {
        let (Some(left), Some(right)) = (diagram.nodes.get(edge.from), diagram.nodes.get(edge.to))
        else {
            continue;
        };
        linked[edge.from] = true;
        linked[edge.to] = true;
        let arrow = if !edge.arrow {
            "──"
        } else if edge.style == EdgeStyle::Dotted {
            "⇢"
        } else {
            "→"
        };
        let mut row = format!("[{}] {arrow} [{}]", left.label, right.label);
        if let Some(label) = &edge.label {
            row.push_str("  ");
            row.push_str(label);
        }
        rows.push(row);
    }
    for (node, connected) in diagram.nodes.iter().zip(linked) {
        if !connected {
            rows.push(format!("[{}]", node.label));
        }
    }
    rows
}

struct Canvas(Vec<Vec<char>>);
impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self(vec![vec![' '; w]; h])
    }
    fn put(&mut self, x: usize, y: usize, c: char) {
        if let Some(cell) = self.0.get_mut(y).and_then(|row| row.get_mut(x)) {
            *cell = match (*cell, c) {
                ('─', '│') | ('│', '─') => '┼',
                _ => c,
            }
        }
    }
    fn label(&mut self, x: usize, y: usize, text: &str) {
        for (i, c) in text.chars().enumerate() {
            self.put(x + i, y, c);
        }
    }
    fn h(&mut self, x: usize, end: usize, y: usize) {
        for at in x.min(end)..=x.max(end) {
            self.put(at, y, '─');
        }
    }
    fn v(&mut self, x: usize, y: usize, end: usize) {
        for at in y.min(end)..=y.max(end) {
            self.put(x, at, '│');
        }
    }
    fn node(&mut self, center: usize, y: usize, label: &str) {
        let w = label.chars().count() + 2;
        let x = center.saturating_sub((w + 2) / 2);
        self.label(x, y, &format!("┌{}┐", "─".repeat(w)));
        self.label(x, y + 1, &format!("│ {label} │"));
        self.label(x, y + 2, &format!("└{}┘", "─".repeat(w)));
    }
    fn rows(self) -> Vec<String> {
        self.0
            .into_iter()
            .map(|row| row.into_iter().collect::<String>().trim_end().to_owned())
            .collect()
    }
}

fn sequence(d: &Diagram, cols: usize) -> Option<Vec<String>> {
    let step = cols.checked_div(d.nodes.len())?;
    if step < 7
        || d.nodes
            .iter()
            .any(|n| !n.label.is_ascii() || n.label.len() + 5 > step)
    {
        return None;
    }
    let mut canvas = Canvas::new(cols, 4 + d.edges.len() * 3);
    let center = |i| step * i + step / 2;
    for (at, node) in d.nodes.iter().enumerate() {
        canvas.node(center(at), 0, &node.label);
        canvas.v(center(at), 3, 3 + d.edges.len() * 3);
    }
    for (at, edge) in d.edges.iter().enumerate() {
        if edge.from >= d.nodes.len() || edge.to >= d.nodes.len() {
            continue;
        }
        let (a, b) = (center(edge.from), center(edge.to));
        let y = 5 + at * 3;
        let label = edge.label.as_deref().unwrap_or("");
        if !label.is_ascii() || label.len() + 2 > a.abs_diff(b).max(step) {
            return None;
        }
        canvas.label((a + b) / 2 - label.len() / 2, y - 1, label);
        if a == b {
            canvas.label(a + 1, y, "↺");
        } else {
            canvas.h(a.min(b) + 1, a.max(b) - 1, y);
            canvas.put(
                if a < b { b - 1 } else { b + 1 },
                y,
                if a < b { '→' } else { '←' },
            );
        }
    }
    Some(canvas.rows())
}

#[derive(Clone, Copy, Default)]
struct Pos {
    x: usize,
    y: usize,
    w: usize,
}

fn graph(d: &Diagram, cols: usize) -> Option<Vec<String>> {
    if d.nodes.is_empty() || d.nodes.iter().any(|n| !n.label.is_ascii()) {
        return None;
    }
    let levels = ranks(d);
    let mut layers = vec![Vec::new(); *levels.iter().max()? + 1];
    for (i, &level) in levels.iter().enumerate() {
        layers[level].push(i);
    }
    layers.retain(|layer| !layer.is_empty());
    if d.direction.is_reversed() {
        layers.reverse();
    }
    let vertical = d.direction.is_vertical();
    let mut pos = vec![Pos::default(); d.nodes.len()];
    let mut h = 0;
    let mut x0 = 0;
    for (rank, nodes) in layers.iter().enumerate() {
        let sizes = || nodes.iter().map(|&n| d.nodes[n].label.len() + 4);
        let w = if vertical {
            sizes().sum::<usize>() + (nodes.len() - 1) * 3
        } else {
            sizes().max()?
        };
        if w + x0 > cols {
            return None;
        }
        let mut left = if vertical { (cols - w) / 2 } else { x0 };
        for (offset, &at) in nodes.iter().enumerate() {
            let w = if vertical {
                d.nodes[at].label.len() + 4
            } else {
                w
            };
            let y = if vertical { rank * 7 } else { offset * 5 };
            pos[at] = Pos {
                x: left + w / 2,
                y,
                w: d.nodes[at].label.len() + 4,
            };
            h = h.max(y + 3);
            if vertical {
                left += w + 3;
            }
        }
        if !vertical {
            x0 += w + 7;
        }
    }
    let mut canvas = Canvas::new(cols, h);
    for edge in &d.edges {
        let (a, b) = (*pos.get(edge.from)?, *pos.get(edge.to)?);
        // A cross-rank route that would pierce a box is ambiguous in
        // monospace. Use the complete, explicit edge list in that case.
        if levels[edge.from].abs_diff(levels[edge.to]) != 1 {
            return None;
        }
        let label = edge.label.as_deref().unwrap_or("");
        if !label.is_ascii() {
            return None;
        }
        if vertical {
            let down = b.y > a.y;
            let start = if down { a.y + 3 } else { a.y - 1 };
            let end = if down { b.y - 1 } else { b.y + 3 };
            let via = (start + end) / 2;
            canvas.v(a.x, start, via);
            if a.x != b.x {
                canvas.h(a.x, b.x, via);
            }
            canvas.v(b.x, via, end);
            if edge.arrow {
                canvas.put(b.x, end, if down { '↓' } else { '↑' });
            }
            if !label.is_empty() {
                let x = if b.x + 2 + label.len() <= cols {
                    b.x + 2
                } else {
                    b.x.checked_sub(label.len() + 1)?
                };
                canvas.label(x, end, label);
            }
        } else {
            let right = b.x > a.x;
            let start = if right {
                a.x + (a.w - a.w / 2)
            } else {
                a.x - a.w / 2 - 1
            };
            let end = if right {
                b.x - b.w / 2 - 1
            } else {
                b.x + (b.w - b.w / 2)
            };
            let via = (start + end) / 2;
            canvas.h(start, via, a.y + 1);
            if a.y != b.y {
                canvas.v(via, a.y + 1, b.y + 1);
            }
            canvas.h(via, end, b.y + 1);
            if edge.arrow {
                canvas.put(end, b.y + 1, if right { '→' } else { '←' });
            }
            if !label.is_empty() {
                if label.len() > start.abs_diff(end) {
                    return None;
                }
                canvas.label(via - label.len() / 2, b.y, label);
            }
        }
    }
    for (node, p) in d.nodes.iter().zip(pos) {
        canvas.node(p.x, p.y, &node.label);
    }
    Some(canvas.rows())
}
