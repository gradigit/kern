//! Editor presentations share the original Mermaid body. The stricter
//! flowchart grammar remains available to independent callers.

use super::*;

/// Parse a fenced editor attachment. Keep unknown diagram families as
/// source, without suggesting connections the document never specified.
pub fn parse_editor(source: &str) -> Option<Diagram> {
    let mut lines = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("%%"));
    let first = lines.next()?;
    let header = first.split([' ', '\t', ';']).next()?;
    if header.eq_ignore_ascii_case("flowchart") || header.eq_ignore_ascii_case("graph") {
        match parse(source) {
            Ok(mut graph) => {
                graph.source = source.into();
                return (!graph.nodes.is_empty()).then_some(graph);
            }
            Err(MermaidError::TooLarge { .. } | MermaidError::TooComplex { .. }) => {}
            Err(_) if source.lines().any(|s| s.trim() == "end") => {}
            Err(_) => return None,
        }
    } else if header.eq_ignore_ascii_case("sequenceDiagram") {
        if let Some(graph) = sequence(source, lines) {
            return Some(graph);
        }
    }
    Some(Diagram {
        kind: DiagramKind::Source,
        source: source.into(),
        direction: Direction::TopDown,
        nodes: Vec::new(),
        edges: Vec::new(),
    })
}

fn sequence<'a>(source: &str, lines: impl Iterator<Item = &'a str>) -> Option<Diagram> {
    let mut graph = Diagram {
        kind: DiagramKind::Sequence,
        source: source.into(),
        direction: Direction::LeftRight,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    for line in lines {
        let line = strip_comment(line).trim();
        if let Some((word, rest)) = line.split_once(char::is_whitespace) {
            if word.eq_ignore_ascii_case("participant") || word.eq_ignore_ascii_case("actor") {
                let rest = rest.trim();
                let (id, label) =
                    rest.split_once(char::is_whitespace)
                        .map_or((rest, None), |(id, tail)| {
                            let label = tail
                                .trim_start()
                                .strip_prefix("as")
                                .filter(|rest| rest.starts_with(char::is_whitespace));
                            (id, label)
                        });
                participant(&mut graph, id, label)?;
                continue;
            }
        }
        let (route, message) = line.split_once(':').unwrap_or((line, ""));
        let Some((left, right)) = route.split_once('>') else {
            continue;
        };
        let left = left.trim_end();
        let from = left.trim_end_matches(['-', '.']);
        let stroke = &left[from.len()..];
        if stroke.is_empty() {
            continue;
        }
        let right = right.strip_prefix('>').unwrap_or(right).trim();
        let right = right.strip_prefix(['+', '-']).unwrap_or(right).trim();
        let (to, rest) = right.split_once(char::is_whitespace).unwrap_or((right, ""));
        let from = participant(&mut graph, from.trim_end(), None)?;
        let to = participant(&mut graph, to, None)?;
        if graph.edges.len() >= MAX_DIAGRAM_EDGES {
            return None;
        }
        let label = normalize_label(if message.is_empty() { rest } else { message });
        graph.edges.push(DiagramEdge {
            from,
            to,
            label: (!label.is_empty()).then_some(label),
            style: if stroke.len() > 1 {
                EdgeStyle::Dotted
            } else {
                EdgeStyle::Solid
            },
            arrow: true,
        });
    }
    (!graph.nodes.is_empty()).then_some(graph)
}

fn participant(graph: &mut Diagram, id: &str, label: Option<&str>) -> Option<usize> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return None;
    }
    ensure_node(
        &mut graph.nodes,
        NodeRef {
            id: id.to_owned(),
            shape: label.map(|label| (NodeShape::Rounded, normalize_label(label))),
        },
    )
    .ok()
}

impl Diagram {
    /// Match the score used for automatic renderer selection by
    /// MarkdownMermaidAttachment on macOS.
    pub fn complexity(&self) -> usize {
        let weight = match self.kind {
            DiagramKind::Flowchart => 10,
            DiagramKind::Sequence => 16,
            DiagramKind::Source => return usize::MAX,
        };
        let text: usize = self
            .nodes
            .iter()
            .map(|node| node.label.as_str())
            .chain(self.edges.iter().filter_map(|edge| edge.label.as_deref()))
            .map(|s| {
                use unicode_segmentation::UnicodeSegmentation;
                s.graphemes(true).count()
            })
            .sum();
        weight + self.nodes.len() * 5 + self.edges.len() * 7 + (text / 6).min(220)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_preserves_aliases_order_reply_and_self_message() {
        let text = "%% init\nsequenceDiagram\n participant A as Writer\nactor B as Kern\n\
           A->>+B: New: 1\nB->>B: Edit\nB-->>-A: Done\n";
        let graph = parse_editor(text).unwrap();
        assert_eq!(graph.kind, DiagramKind::Sequence);
        assert_eq!(graph.source.as_ref(), text);
        assert_eq!(graph.nodes[0].label, "Writer");
        assert_eq!(graph.nodes[1].label, "Kern");
        assert_eq!(graph.edges[0].label.as_deref(), Some("New: 1"));
        assert_eq!((graph.edges[1].from, graph.edges[1].to), (1, 1));
        assert_eq!(graph.edges[2].style, EdgeStyle::Dotted);
        assert_eq!(graph.complexity(), 16 + 10 + 21 + 4);
    }

    #[test]
    fn text_cards_never_fabricate_edges_for_unrecognized_syntax() {
        for kind in [
            "mindmap",
            "journey",
            "timeline",
            "sankey-beta",
            "classDiagram",
            "pie",
        ] {
            let body = format!("{kind}\nfirst\nsecond\nthird");
            let graph = parse_editor(&body).unwrap();
            assert_eq!(graph.kind, DiagramKind::Source);
            assert!(graph.nodes.is_empty() && graph.edges.is_empty());
            assert_eq!(graph.source.as_ref(), body);
        }
        assert!(parse_editor("graph TD\n A[unclosed").is_none());
        assert!(parse_editor("%% only").is_none());
    }

    #[test]
    fn native_sequences_in_editor_fixtures_keep_each_message() {
        for (fixture, count) in [
            (
                include_str!("../../../../../test-fixtures/ultimate-stress-test.md"),
                3,
            ),
            (
                include_str!("../../../../../test-fixtures/stress-test.md"),
                6,
            ),
            (
                include_str!("../../../../../test-fixtures/mega-stress-test.md"),
                18,
            ),
        ] {
            let source = fixture
                .split_once("```mermaid\nsequenceDiagram")
                .unwrap()
                .1
                .split("```")
                .next()
                .unwrap();
            let graph = parse_editor(&format!("sequenceDiagram{source}")).unwrap();
            assert_eq!(graph.kind, DiagramKind::Sequence);
            assert_eq!(graph.edges.len(), count);
        }
    }
}
