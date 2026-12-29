//! Geometry shared by measuring, painting and picking a diagram.
use kern_core::mermaid::{parse_editor, EdgeStyle};
use kern_layout::{layout_diagram, layout_text_diagram, DiagramLayout, MockMetrics, TextMetrics};

fn contained(layout: &DiagramLayout, line: f32) {
    for node in &layout.nodes {
        assert!(node.rect.x >= -0.01 && node.rect.y >= -0.01);
        assert!(node.rect.right() <= layout.width + 0.01);
        assert!(node.rect.bottom() <= layout.height + 0.01);
    }
    for point in layout
        .edges
        .iter()
        .flat_map(|edge| &edge.points)
        .chain(layout.guides.iter().flatten())
    {
        assert!((0.0..=layout.width).contains(&point.x));
        assert!((0.0..=layout.height).contains(&point.y));
    }
    for label in &layout.text {
        assert!(label.x >= -0.01 && label.x <= layout.width);
        assert!(label.y >= -0.01 && label.y + line <= layout.height + 0.01);
    }
}

#[test]
fn named_lifelines_messages_replies_and_self_loop_in_order() {
    let diagram = parse_editor("sequenceDiagram\nparticipant A as Author\nA->>Kern: Type\nKern->>Kern: Layout\nKern-->>A: Saved").unwrap();
    let font = MockMetrics::monospace();
    let layout = layout_diagram(&diagram, &font, 640.);
    contained(&layout, font.line_height());
    assert!(layout.guides.len() > 2);
    for [a, b] in &layout.guides {
        for label in &layout.text {
            if label.x <= a.x && a.x <= label.x + label.max_width {
                assert!(b.y <= label.y || a.y >= label.y + font.line_height());
            }
        }
    }
    assert_eq!(layout.nodes[0].labels[0].text, "Author");
    assert_eq!(
        layout
            .text
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["Type", "Layout", "Saved"]
    );
    let msg = &layout.edges;
    assert!(msg[0].points[0].x < msg[0].points[1].x);
    assert_eq!(msg[1].points.len(), 4);
    assert_eq!(msg[1].points[0].x, msg[1].points[3].x);
    assert!(msg[1].points[3].y < msg[2].points[0].y);
    assert_eq!(msg[2].style, EdgeStyle::Dotted);
    assert!(msg[2].points[0].x > msg[2].points[1].x);
}

#[test]
fn narrow_diagrams_and_non_latin_labels_remain_readable() {
    let diagram = parse_editor("sequenceDiagram\nA->>B: 저장\nB->>B: 変換\nB-->>A: Done").unwrap();
    let font = MockMetrics::proportional();
    for width in [32., 64., 112., 150., 256., 560., 900.] {
        let layout = layout_diagram(&diagram, &font, width);
        let plain = layout_text_diagram(&diagram, &font, width);
        for rendered in [&layout, &plain] {
            contained(rendered, font.line_height());
            let lines: String = rendered.text.iter().map(|s| s.text.as_str()).collect();
            assert!(lines.contains("저장") && lines.contains("変換") && lines.contains("Done"));
        }
        assert!(plain.nodes.is_empty() && plain.edges.is_empty());
    }
}

#[test]
fn all_directions_and_cycles_have_bounded_text_layout() {
    for direction in ["TD", "LR", "RL", "BT"] {
        for edges in [
            "A --> B\nB --> C",
            "A -->|left| B\nA -->|right| C\nB --> D\nC --> D",
            "A --> A",
            "A --> B\nB --> A",
        ] {
            let diagram = parse_editor(&format!("flowchart {direction}\n{edges}")).unwrap();
            let font = MockMetrics::monospace();
            for width in (28..901).step_by(17) {
                let text = layout_text_diagram(&diagram, &font, width as f32);
                contained(&text, font.line_height());
                assert!(!text.text.is_empty());
                for node in &diagram.nodes {
                    assert!(text.text.iter().any(|line| line.text.contains(&node.label)));
                }
            }
        }
    }
}

#[test]
fn diamond_padding_belongs_to_editor_presentation() {
    let source = "flowchart TD\nA{Decision?}";
    let font = MockMetrics::monospace();
    let standard = layout_diagram(&kern_core::parse_mermaid(source).unwrap(), &font, 560.);
    let editor = layout_diagram(&parse_editor(source).unwrap(), &font, 560.);
    assert!(editor.nodes[0].rect.height > standard.nodes[0].rect.height);
    assert!(editor.nodes[0].rect.width > standard.nodes[0].rect.width);
}
