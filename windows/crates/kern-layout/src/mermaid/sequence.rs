//! Sequence messages follow the order written in the document. No graph
//! traversal or cycle expansion is involved, including for self-messages.

use super::*;

pub(super) fn layout<M: TextMetrics + ?Sized>(
    diagram: &Diagram,
    metrics: &M,
    width: f32,
) -> DiagramLayout {
    let line = sanitized(metrics.line_height(), 18.).max(1.);
    let count = diagram.nodes.len();
    let gap = (line * 0.7).max(8.);
    let pad = gap * 0.5;
    let step = (width - 2. * MARGIN) / count.max(1) as f32;
    if count == 0 || step < gap + 2. * line {
        return layout_text_diagram(diagram, metrics, width);
    }
    let center = |at: usize| MARGIN + (at as f32 + 0.5) * step;
    let label_width = (step - gap).min(10. * line) - 2. * pad;
    let wrapped: Vec<_> = diagram
        .nodes
        .iter()
        .map(|node| wrap_label(metrics, &node.label, label_width))
        .collect();
    let rows = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let height = rows as f32 * line + 2. * pad;
    let mut nodes = Vec::with_capacity(count);
    for (node, lines) in wrapped.into_iter().enumerate() {
        let x = center(node);
        let label_y = MARGIN + (height - line * lines.len() as f32) * 0.5;
        let labels = lines
            .into_iter()
            .enumerate()
            .map(|(n, text)| LabelLine {
                x: x - text_advance(metrics, &text).min(label_width) * 0.5,
                y: label_y + line * n as f32,
                text,
                max_width: label_width,
            })
            .collect();
        nodes.push(LaidOutNode {
            node,
            shape: NodeShape::Rounded,
            labels,
            rect: Rect::new(
                x - label_width * 0.5 - pad,
                MARGIN,
                label_width + 2. * pad,
                height,
            ),
        });
    }

    let top = height + MARGIN;
    let mut y = top + pad;
    let mut edges = Vec::with_capacity(diagram.edges.len());
    let mut text = Vec::new();
    for (at, edge) in diagram.edges.iter().enumerate() {
        if edge.from >= count || edge.to >= count {
            continue;
        }
        let start = center(edge.from);
        let end = center(edge.to);
        let same = edge.from == edge.to;
        let reach = (step * 0.38).min(2.0 * line);
        let turn = if start > width * 0.5 { -reach } else { reach };
        if let Some(label) = &edge.label {
            let x = if same { start } else { (start + end) * 0.5 };
            let available = (if same { step } else { (start - end).abs() } - gap).max(1.);
            for part in wrap_label(metrics, label, available) {
                let w = sanitized(metrics.shape(&part).advance, available).min(available);
                text.push(LabelLine {
                    x: x - w * 0.5,
                    y,
                    max_width: w,
                    text: part,
                });
                y += line;
            }
        } else {
            y += pad;
        }
        y += 3.;
        let points = if same {
            let start_y = y;
            y += gap;
            vec![
                Point::new(start, start_y),
                Point::new(start + turn, start_y),
                Point::new(start + turn, y),
                Point::new(start, y),
            ]
        } else {
            vec![Point::new(start, y), Point::new(end, y)]
        };
        edges.push(LaidOutEdge {
            edge: at,
            points,
            style: edge.style,
            arrow: true,
            label: None,
        });
        y += gap;
        if y > MAX_DIAGRAM_HEIGHT - line {
            return layout_text_diagram(diagram, metrics, width);
        }
    }
    let bottom = (y + gap).max(top + 2. * line);
    // Break the guide behind a self-message and behind any message
    // spanning several participants. This works on any background.
    let mut guides = Vec::with_capacity(count);
    for at in 0..count {
        let x = center(at);
        let mut start = top;
        for label in &text {
            if x < label.x - 2. || x > label.x + label.max_width + 2. {
                continue;
            }
            if start < label.y {
                guides.push([Point::new(x, start), Point::new(x, label.y)]);
            }
            start = label.y + line;
        }
        if start < bottom {
            guides.push([Point::new(x, start), Point::new(x, bottom)]);
        }
    }
    DiagramLayout {
        width,
        height: bottom + MARGIN,
        nodes,
        edges,
        guides,
        text,
    }
}
