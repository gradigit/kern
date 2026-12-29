//! Mermaid flowchart subset parser.
//!
//! The Windows editor renders a documented subset of Mermaid flowcharts
//! natively (no WebView, no external CLI). This module is the portable parser:
//! it turns the fenced block's body into a [`Diagram`] - node ids, labels and
//! shapes, directed edges with optional labels, and the layout direction - or
//! a typed [`MermaidError`] that the decoration layer turns into a fallback to
//! the ordinary code-block rendering.
//!
//! # Supported grammar
//!
//! ```text
//! diagram      := header statement*
//! header       := ("graph" | "flowchart") direction?          (first non-comment line)
//! direction    := "TD" | "TB" | "BT" | "LR" | "RL"            (default TD; case-insensitive)
//! statement    := chain (";" chain)*
//! chain        := node (edge node)*
//! node         := id shape?                                  (shape may be on any occurrence)
//! id           := [A-Za-z0-9_]+
//! shape        := "[" label "]" | "(" label ")" | "{" label "}"
//! label        := any text without the closing delimiter; surrounding
//!                 quotes are stripped and whitespace runs collapse
//! edge         := "-->" | "---" | "-.->" | "-.-" | "==>" | "==="
//!                 ("--" and "==" accept extra markers: "--->", "===>")
//!                 ("|" label "|")?
//! comment      := "%%" to end of line
//! ```
//!
//! Duplicate node ids merge into one node: a later occurrence with an
//! explicit shape and label replaces the earlier label and shape. A bare id
//! is a rectangle whose label is the id. Edges refer to merged nodes.
//!
//! # Contract
//!
//! - **Never panics.** Any `&str` is valid input: the parser indexes through
//!   `get`/`str::find` on char boundaries and returns an error instead of
//!   slicing into a char or an out-of-range position.
//! - **Bounded.** Sources over [`MAX_MERMAID_SOURCE`] bytes, diagrams with
//!   more than [`MAX_DIAGRAM_NODES`] nodes or [`MAX_DIAGRAM_EDGES`] edges are
//!   rejected with a typed error instead of allocating without limit. Labels
//!   are capped at [`MAX_LABEL_CHARS`] chars.
//! - **Deterministic.** Nodes keep their first-declaration order and edges
//!   their source order; no hashing or environment is consulted.
//!
//! # Not supported (falls back to the code block)
//!
//! Sequence, pie, gantt, class, state, journey, mindmap, timeline, sankey and
//! the other non-flowchart diagram kinds; subgraphs; styling (`style`,
//! `classDef`, `class`, `linkStyle`), click handlers, icons, and the other
//! node shapes (`((circle))`, `[[subroutine]]`, `[(cylinder)]`, `>flag]`, ...).

/// Longest Mermaid body, in bytes, that [`parse`] accepts.
///
/// The cap keeps a pathological block from spending unbounded time or memory
/// in the parse and the layout that follows; a longer block falls back to
/// the code-block rendering.
pub const MAX_MERMAID_SOURCE: usize = 4096;

/// Maximum number of nodes in one diagram.
pub const MAX_DIAGRAM_NODES: usize = 64;

/// Maximum number of edges in one diagram.
pub const MAX_DIAGRAM_EDGES: usize = 128;

/// Maximum label length in chars (longer labels are truncated at a char
/// boundary).
pub const MAX_LABEL_CHARS: usize = 120;

/// Which way a flowchart flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// `TD` / `TB`: top to bottom.
    TopDown,
    /// `BT`: bottom to top.
    BottomUp,
    /// `LR`: left to right.
    LeftRight,
    /// `RL`: right to left.
    RightLeft,
}

impl Direction {
    /// Whether the flow is along the vertical axis (TD/BT).
    pub fn is_vertical(self) -> bool {
        matches!(self, Direction::TopDown | Direction::BottomUp)
    }

    /// Whether the ranks are placed in reverse order (BT/RL).
    pub fn is_reversed(self) -> bool {
        matches!(self, Direction::BottomUp | Direction::RightLeft)
    }
}

/// The outline drawn around a node's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeShape {
    /// `A[text]`: a rectangle.
    Rectangle,
    /// `A(text)`: a rounded rectangle.
    Rounded,
    /// `A{text}`: a diamond (decision).
    Diamond,
}

/// One node of a parsed diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramNode {
    /// The node id as written (unique within the diagram).
    pub id: String,
    /// The display label (the id when no shape gave one).
    pub label: String,
    /// The outline shape.
    pub shape: NodeShape,
}

/// Stroke style of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeStyle {
    /// `-->` / `---`.
    Solid,
    /// `-.->` / `-.-`.
    Dotted,
    /// `==>` / `===`.
    Thick,
}

/// One directed edge of a parsed diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramEdge {
    /// Index into [`Diagram::nodes`] of the tail.
    pub from: usize,
    /// Index into [`Diagram::nodes`] of the head.
    pub to: usize,
    /// `|text|` between the markers, if any.
    pub label: Option<String>,
    /// Stroke style.
    pub style: EdgeStyle,
    /// Whether the head is drawn with an arrowhead (`-->` vs `---`).
    pub arrow: bool,
}

/// Which native presentation the diagram body supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramKind {
    /// A graph with directional connectors.
    Flowchart,
    /// Lifelines and a series of messages in source order.
    Sequence,
    /// Present the body as text until an external renderer supplies pixels.
    Source,
}

/// The graph plus its original body for text and external renderers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagram {
    /// The native layout family.
    pub kind: DiagramKind,
    /// Original body for editor attachments. Empty for the standalone parser.
    pub source: std::sync::Arc<str>,
    /// The declared flow direction.
    pub direction: Direction,
    /// Nodes in first-declaration order.
    pub nodes: Vec<DiagramNode>,
    /// Edges in source order.
    pub edges: Vec<DiagramEdge>,
}

impl Diagram {
    /// The node index of `id`, if the diagram has it.
    pub fn node_index(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }
}

/// Why a Mermaid block did not parse into a [`Diagram`].
///
/// Every variant means "fall back to the code block": the caller renders the
/// source exactly as before the diagram support existed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MermaidError {
    /// The body is over [`MAX_MERMAID_SOURCE`] bytes.
    TooLarge {
        /// Actual byte length.
        bytes: usize,
        /// The cap.
        max: usize,
    },
    /// The body has no `graph`/`flowchart` header.
    MissingHeader,
    /// A known Mermaid diagram kind this renderer does not implement.
    UnsupportedDiagram {
        /// The header keyword (`sequenceDiagram`, `pie`, ...).
        header: String,
    },
    /// The header is malformed (unknown direction, trailing tokens).
    InvalidHeader {
        /// One-based source line.
        line: usize,
        /// The offending line.
        text: String,
    },
    /// A statement uses syntax outside the supported subset.
    UnsupportedStatement {
        /// One-based source line.
        line: usize,
        /// The offending statement.
        statement: String,
    },
    /// A statement is malformed (unclosed shape, dangling edge, ...).
    InvalidStatement {
        /// One-based source line.
        line: usize,
        /// The offending statement.
        statement: String,
    },
    /// The diagram exceeds [`MAX_DIAGRAM_NODES`] or [`MAX_DIAGRAM_EDGES`].
    TooComplex {
        /// Node count at the point of failure.
        nodes: usize,
        /// Edge count at the point of failure.
        edges: usize,
    },
}

impl std::fmt::Display for MermaidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MermaidError::TooLarge { bytes, max } => {
                write!(f, "mermaid source is {bytes} bytes (max {max})")
            }
            MermaidError::MissingHeader => write!(f, "missing graph/flowchart header"),
            MermaidError::UnsupportedDiagram { header } => {
                write!(f, "unsupported mermaid diagram: {header}")
            }
            MermaidError::InvalidHeader { line, text } => {
                write!(f, "invalid mermaid header on line {line}: {text}")
            }
            MermaidError::UnsupportedStatement { line, statement } => {
                write!(
                    f,
                    "unsupported mermaid statement on line {line}: {statement}"
                )
            }
            MermaidError::InvalidStatement { line, statement } => {
                write!(f, "invalid mermaid statement on line {line}: {statement}")
            }
            MermaidError::TooComplex { nodes, edges } => write!(
                f,
                "mermaid diagram is too complex ({nodes} nodes, {edges} edges)"
            ),
        }
    }
}

impl std::error::Error for MermaidError {}

/// Parse one Mermaid flowchart body (the fenced block's content, fences
/// excluded).
///
/// See the module docs for the grammar and the contract.
pub fn parse(source: &str) -> Result<Diagram, MermaidError> {
    if source.len() > MAX_MERMAID_SOURCE {
        return Err(MermaidError::TooLarge {
            bytes: source.len(),
            max: MAX_MERMAID_SOURCE,
        });
    }
    let mut direction: Option<Direction> = None;
    let mut nodes: Vec<DiagramNode> = Vec::new();
    let mut edges: Vec<DiagramEdge> = Vec::new();
    for (offset, raw) in source.lines().enumerate() {
        let line_number = offset + 1;
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let line = strip_comment(raw);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut remaining = line;
        if direction.is_none() {
            // The header shares its line with statements after `;`:
            // `graph LR; A --> B`.
            let (header, rest) = match line.split_once(';') {
                Some((header, rest)) => (header, rest),
                None => (line, ""),
            };
            if header.trim().is_empty() {
                return Err(MermaidError::MissingHeader);
            }
            direction = Some(parse_header(header.trim(), line_number)?);
            remaining = rest;
        }
        for statement in split_statements(remaining) {
            let statement = statement.trim();
            if statement.is_empty() {
                continue;
            }
            parse_statement(statement, line_number, &mut nodes, &mut edges)?;
        }
    }
    let Some(direction) = direction else {
        return Err(MermaidError::MissingHeader);
    };
    Ok(Diagram {
        kind: DiagramKind::Flowchart,
        source: Default::default(),
        direction,
        nodes,
        edges,
    })
}

mod editor;
pub use editor::parse_editor;

/// Header keywords outside the flowchart grammar.
const UNSUPPORTED_HEADERS: [&str; 19] = [
    "sequencediagram",
    "classdiagram",
    "statediagram",
    "statediagram-v2",
    "erdiagram",
    "journey",
    "gantt",
    "pie",
    "mindmap",
    "timeline",
    "sankey-beta",
    "gitgraph",
    "quadrantchart",
    "requirementdiagram",
    "c4context",
    "block-beta",
    "packet-beta",
    "architecture-beta",
    "xychart-beta",
];

/// Parse the `graph`/`flowchart` header line.
fn parse_header(line: &str, line_number: usize) -> Result<Direction, MermaidError> {
    let mut words = line.split_whitespace();
    let keyword = words.next().unwrap_or("");
    let lower = keyword.to_ascii_lowercase();
    if UNSUPPORTED_HEADERS.contains(&lower.as_str()) {
        return Err(MermaidError::UnsupportedDiagram {
            header: keyword.to_string(),
        });
    }
    if lower != "graph" && lower != "flowchart" {
        return Err(MermaidError::InvalidHeader {
            line: line_number,
            text: line.to_string(),
        });
    }
    let rest = line[keyword.len()..].trim();
    // A trailing `;` is just a statement separator.
    let rest = rest.trim_end_matches(';').trim();
    if rest.is_empty() {
        return Ok(Direction::TopDown);
    }
    let token = rest.split_whitespace().next().unwrap_or("");
    let direction = match token.to_ascii_uppercase().as_str() {
        "TD" | "TB" => Direction::TopDown,
        "BT" => Direction::BottomUp,
        "LR" => Direction::LeftRight,
        "RL" => Direction::RightLeft,
        _ => {
            return Err(MermaidError::InvalidHeader {
                line: line_number,
                text: line.to_string(),
            })
        }
    };
    // Nothing but separators may follow the direction.
    let after = rest[token.len()..].trim();
    let after = after.trim_start_matches(';').trim();
    if !after.is_empty() {
        return Err(MermaidError::InvalidHeader {
            line: line_number,
            text: line.to_string(),
        });
    }
    Ok(direction)
}

/// Cut a `%%` comment, ignoring markers inside shapes, edge labels and
/// quotes.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut in_pipe = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' if depth == 0 && !in_pipe => quote = Some(byte),
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 => in_pipe = !in_pipe,
            b'%' if depth == 0 && !in_pipe && bytes.get(i + 1) == Some(&b'%') => {
                return &line[..i];
            }
            _ => {}
        }
        i += 1;
    }
    line
}

/// Split a line at top-level `;` separators.
fn split_statements(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut in_pipe = false;
    let mut start = 0usize;
    for (i, &byte) in bytes.iter().enumerate() {
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' if depth == 0 && !in_pipe => quote = Some(byte),
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 => in_pipe = !in_pipe,
            b';' if depth == 0 && !in_pipe => {
                out.push(&line[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&line[start..]);
    out
}

/// Skip ASCII spaces and tabs from `pos`.
fn skip_spaces(text: &str, mut pos: usize) -> usize {
    let bytes = text.as_bytes();
    while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
        pos += 1;
    }
    pos
}

/// Parse one statement: a node, or a chain of edges between nodes.
fn parse_statement(
    statement: &str,
    line: usize,
    nodes: &mut Vec<DiagramNode>,
    edges: &mut Vec<DiagramEdge>,
) -> Result<(), MermaidError> {
    let first_word = statement.split_whitespace().next().unwrap_or("");
    let lower = first_word.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "subgraph"
            | "end"
            | "style"
            | "classdef"
            | "class"
            | "linkstyle"
            | "click"
            | "direction"
            | "acctitle"
            | "accdescr"
            | "title"
    ) {
        return Err(MermaidError::UnsupportedStatement {
            line,
            statement: statement.to_string(),
        });
    }
    let (node, mut pos) = parse_node_ref(statement, 0, line)?;
    let mut previous = ensure_node(nodes, node)?;
    loop {
        pos = skip_spaces(statement, pos);
        if pos >= statement.len() {
            return Ok(());
        }
        let (edge, next) = parse_edge(statement, pos, line)?;
        let (node, next) = parse_node_ref(statement, next, line)?;
        let target = ensure_node(nodes, node)?;
        if edges.len() >= MAX_DIAGRAM_EDGES {
            return Err(MermaidError::TooComplex {
                nodes: nodes.len(),
                edges: edges.len(),
            });
        }
        edges.push(DiagramEdge {
            from: previous,
            to: target,
            label: edge.label,
            style: edge.style,
            arrow: edge.arrow,
        });
        previous = target;
        pos = next;
    }
}

/// One node reference as written: id plus an optional explicit shape/label.
struct NodeRef {
    id: String,
    shape: Option<(NodeShape, String)>,
}

/// Parse `id` with an optional shape at `pos`; returns it and the position
/// after it.
fn parse_node_ref(text: &str, pos: usize, line: usize) -> Result<(NodeRef, usize), MermaidError> {
    let pos = skip_spaces(text, pos);
    let bytes = text.as_bytes();
    let mut end = pos;
    while matches!(bytes.get(end), Some(byte) if byte.is_ascii_alphanumeric() || *byte == b'_') {
        end += 1;
    }
    if end == pos {
        return Err(MermaidError::InvalidStatement {
            line,
            statement: text.to_string(),
        });
    }
    let id = text[pos..end].to_string();
    let shape_start = skip_spaces(text, end);
    let (shape, next) = parse_shape(text, shape_start, line)?;
    Ok((NodeRef { id, shape }, next))
}

/// Parse an optional `[label]`, `(label)` or `{label}` at `pos`.
fn parse_shape(
    text: &str,
    pos: usize,
    line: usize,
) -> Result<(Option<(NodeShape, String)>, usize), MermaidError> {
    let Some(open) = text.as_bytes().get(pos).copied() else {
        return Ok((None, pos));
    };
    let (close, shape) = match open {
        b'[' => (b']', NodeShape::Rectangle),
        b'(' => (b')', NodeShape::Rounded),
        b'{' => (b'}', NodeShape::Diamond),
        _ => return Ok((None, pos)),
    };
    // Doubled openers are the other Mermaid shapes (circle, subroutine,
    // hexagon, ...): outside the subset.
    if text.as_bytes().get(pos + 1) == Some(&open) {
        return Err(MermaidError::UnsupportedStatement {
            line,
            statement: text.to_string(),
        });
    }
    let bytes = text.as_bytes();
    let content_start = pos + 1;
    // A label may be wrapped in quotes to contain the closing delimiter. Only
    // a quote at the start of the label opens one; an apostrophe inside
    // (`It's`) is ordinary text.
    let first = skip_spaces(text, content_start);
    let quoted = match bytes.get(first) {
        Some(&quote @ (b'"' | b'\'')) => Some((first, quote)),
        _ => None,
    };
    let (label_end, close_at) = match quoted {
        Some((open_at, quote)) => {
            let mut i = open_at + 1;
            while bytes.get(i) != Some(&quote) {
                if bytes.get(i).is_none() {
                    return Err(MermaidError::InvalidStatement {
                        line,
                        statement: text.to_string(),
                    });
                }
                i += 1;
            }
            let close_at = skip_spaces(text, i + 1);
            (i + 1, close_at)
        }
        None => {
            let close_at = text[content_start..]
                .find(char::from(close))
                .map(|offset| content_start + offset)
                .ok_or_else(|| MermaidError::InvalidStatement {
                    line,
                    statement: text.to_string(),
                })?;
            (close_at, close_at)
        }
    };
    if bytes.get(close_at) != Some(&close) {
        return Err(MermaidError::InvalidStatement {
            line,
            statement: text.to_string(),
        });
    }
    let label = normalize_label(&text[content_start..label_end]);
    Ok((Some((shape, label)), close_at + 1))
}

/// One parsed edge marker (before its target node).
struct EdgeRef {
    style: EdgeStyle,
    arrow: bool,
    label: Option<String>,
}

/// Parse an edge marker and its optional `|label|` at `pos`.
fn parse_edge(text: &str, pos: usize, line: usize) -> Result<(EdgeRef, usize), MermaidError> {
    let bytes = text.as_bytes();
    let mut i = pos;
    let style = match bytes.get(i) {
        Some(b'-') => {
            i += 1;
            match bytes.get(i) {
                Some(b'-') => {
                    i += 1;
                    EdgeStyle::Solid
                }
                Some(b'.') => {
                    i += 1;
                    if bytes.get(i) != Some(&b'-') {
                        return Err(invalid_statement(text, line));
                    }
                    i += 1;
                    EdgeStyle::Dotted
                }
                _ => return Err(invalid_statement(text, line)),
            }
        }
        Some(b'=') => {
            i += 1;
            if bytes.get(i) != Some(&b'=') {
                return Err(invalid_statement(text, line));
            }
            i += 1;
            EdgeStyle::Thick
        }
        _ => return Err(invalid_statement(text, line)),
    };
    // Extra marker bytes: `--->` and `===>` are the same edge as `-->` and
    // `==>`.
    let mut arrow = false;
    let mut extra = 0usize;
    while bytes.get(i) == Some(&b'-') && style == EdgeStyle::Solid {
        i += 1;
        extra += 1;
    }
    while bytes.get(i) == Some(&b'=') && style == EdgeStyle::Thick {
        i += 1;
        extra += 1;
    }
    if bytes.get(i) == Some(&b'>') {
        arrow = true;
        i += 1;
    }
    // `A -- text --> B` (a label between the markers) is outside the subset:
    // without a third `-` or a `>` the marker is incomplete and the text that
    // follows would be misread as a node.
    if style != EdgeStyle::Dotted && !arrow && extra == 0 {
        return Err(MermaidError::UnsupportedStatement {
            line,
            statement: text.to_string(),
        });
    }
    // Other arrowheads (`--o`, `--x`) are outside the subset.
    if matches!(bytes.get(i), Some(b'o' | b'x')) {
        return Err(MermaidError::UnsupportedStatement {
            line,
            statement: text.to_string(),
        });
    }
    let mut next = skip_spaces(text, i);
    let mut label = None;
    if bytes.get(next) == Some(&b'|') {
        let close = text[next + 1..]
            .find('|')
            .map(|offset| next + 1 + offset)
            .ok_or_else(|| invalid_statement(text, line))?;
        let normalized = normalize_label(&text[next + 1..close]);
        if !normalized.is_empty() {
            label = Some(normalized);
        }
        next = close + 1;
    }
    Ok((
        EdgeRef {
            style,
            arrow,
            label,
        },
        next,
    ))
}

fn invalid_statement(text: &str, line: usize) -> MermaidError {
    MermaidError::InvalidStatement {
        line,
        statement: text.to_string(),
    }
}

/// Insert or merge one node reference; returns its index.
fn ensure_node(nodes: &mut Vec<DiagramNode>, node: NodeRef) -> Result<usize, MermaidError> {
    if let Some(index) = nodes.iter().position(|existing| existing.id == node.id) {
        if let Some((shape, label)) = node.shape {
            let node = &mut nodes[index];
            node.shape = shape;
            if !label.is_empty() {
                node.label = label;
            }
        }
        return Ok(index);
    }
    if nodes.len() >= MAX_DIAGRAM_NODES {
        return Err(MermaidError::TooComplex {
            nodes: nodes.len(),
            edges: 0,
        });
    }
    let (shape, label) = match node.shape {
        Some((shape, label)) => (shape, label),
        None => (NodeShape::Rectangle, String::new()),
    };
    let label = if label.is_empty() {
        node.id.clone()
    } else {
        label
    };
    nodes.push(DiagramNode {
        id: node.id,
        label,
        shape,
    });
    Ok(nodes.len() - 1)
}

/// Normalize one label: trim, strip surrounding quotes, collapse whitespace
/// runs and cap at [`MAX_LABEL_CHARS`] chars.
fn normalize_label(raw: &str) -> String {
    let mut label = raw.trim();
    for quote in ['"', '\''] {
        if label.len() >= 2 && label.starts_with(quote) && label.ends_with(quote) {
            label = &label[1..label.len() - 1];
            break;
        }
    }
    let collapsed: String = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut capped: String = collapsed.chars().take(MAX_LABEL_CHARS).collect();
    if collapsed.chars().count() > MAX_LABEL_CHARS {
        capped.push('…');
    }
    capped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SplitMix64;

    fn parse_ok(source: &str) -> Diagram {
        parse(source).unwrap_or_else(|error| panic!("{source:?}: {error}"))
    }

    #[test]
    fn graph_and_flowchart_headers_set_the_direction() {
        assert_eq!(parse_ok("graph TD").direction, Direction::TopDown);
        assert_eq!(parse_ok("graph TB").direction, Direction::TopDown);
        assert_eq!(parse_ok("graph LR").direction, Direction::LeftRight);
        assert_eq!(parse_ok("graph BT").direction, Direction::BottomUp);
        assert_eq!(parse_ok("graph RL").direction, Direction::RightLeft);
        assert_eq!(parse_ok("flowchart TD").direction, Direction::TopDown);
        assert_eq!(parse_ok("flowchart BT").direction, Direction::BottomUp);
        assert_eq!(parse_ok("flowchart RL").direction, Direction::RightLeft);
        assert_eq!(parse_ok("flowchart LR").direction, Direction::LeftRight);
        // No direction: Mermaid's own default is top-down.
        assert_eq!(parse_ok("graph").direction, Direction::TopDown);
        // Case-insensitive direction and a trailing separator.
        assert_eq!(parse_ok("graph td;").direction, Direction::TopDown);
        // Comments and blank lines may precede the header.
        assert_eq!(
            parse_ok("\n%% note\ngraph LR").direction,
            Direction::LeftRight
        );
    }

    #[test]
    fn unsupported_diagram_kinds_are_typed_errors() {
        for header in [
            "sequenceDiagram",
            "pie title Pets",
            "gantt",
            "classDiagram",
            "stateDiagram-v2",
            "erDiagram",
            "journey",
            "mindmap",
            "timeline",
            "sankey-beta",
            "gitGraph",
        ] {
            let source = format!("{header}\n  A --> B");
            assert!(
                matches!(parse(&source), Err(MermaidError::UnsupportedDiagram { .. })),
                "{header}"
            );
        }
    }

    #[test]
    fn malformed_headers_are_typed_errors() {
        for source in ["graph XX", "graph TD extra", "just text", "A --> B", "---"] {
            let error = parse(source).expect_err(source);
            assert!(
                matches!(
                    error,
                    MermaidError::InvalidHeader { .. } | MermaidError::MissingHeader
                ),
                "{source}: {error:?}"
            );
        }
        assert_eq!(parse("").expect_err("empty"), MermaidError::MissingHeader);
        assert_eq!(
            parse("%% only a comment").expect_err("comment"),
            MermaidError::MissingHeader
        );
    }

    #[test]
    fn the_three_supported_shapes_parse() {
        let diagram = parse_ok("graph TD\n  A[Rectangle] --> B(Rounded) --> C{Diamond}");
        assert_eq!(diagram.nodes.len(), 3);
        assert_eq!(diagram.nodes[0].shape, NodeShape::Rectangle);
        assert_eq!(diagram.nodes[0].label, "Rectangle");
        assert_eq!(diagram.nodes[1].shape, NodeShape::Rounded);
        assert_eq!(diagram.nodes[1].label, "Rounded");
        assert_eq!(diagram.nodes[2].shape, NodeShape::Diamond);
        assert_eq!(diagram.nodes[2].label, "Diamond");
        // Every edge of the chain exists, in order.
        assert_eq!(diagram.edges.len(), 2);
        assert_eq!((diagram.edges[0].from, diagram.edges[0].to), (0, 1));
        assert_eq!((diagram.edges[1].from, diagram.edges[1].to), (1, 2));
    }

    #[test]
    fn quoted_and_unicode_labels_are_kept() {
        let diagram = parse_ok("graph LR\n  A[\"Open .md\"] --> B[Speed ✓]\n  C['single']");
        assert_eq!(diagram.nodes[0].label, "Open .md");
        assert_eq!(diagram.nodes[1].label, "Speed ✓");
        assert_eq!(diagram.nodes[2].label, "single");
    }

    #[test]
    fn edge_markers_carry_style_and_arrow() {
        let diagram =
            parse_ok("graph TD\n A --> B\n B --- C\n C -.-> D\n D -.- E\n E ==> F\n F === G");
        let markers: Vec<(EdgeStyle, bool)> = diagram
            .edges
            .iter()
            .map(|edge| (edge.style, edge.arrow))
            .collect();
        assert_eq!(
            markers,
            vec![
                (EdgeStyle::Solid, true),
                (EdgeStyle::Solid, false),
                (EdgeStyle::Dotted, true),
                (EdgeStyle::Dotted, false),
                (EdgeStyle::Thick, true),
                (EdgeStyle::Thick, false),
            ]
        );
        // `--->` and `===>` are the same edges.
        let long = parse_ok("graph TD\n A ---> B\n B ===> C");
        assert!(long.edges.iter().all(|edge| edge.arrow));
    }

    #[test]
    fn edge_labels_attach_to_their_edge() {
        let diagram = parse_ok("graph LR\n  A -->|yes| B\n  B -->|no| C");
        assert_eq!(diagram.edges[0].label.as_deref(), Some("yes"));
        assert_eq!(diagram.edges[1].label.as_deref(), Some("no"));
        // An empty label is no label.
        let diagram = parse_ok("graph LR\n  A -->|| B");
        assert_eq!(diagram.edges[0].label, None);
    }

    #[test]
    fn chained_edges_share_the_middle_node() {
        let diagram = parse_ok("graph TD\n  A --> B --> C --> A");
        assert_eq!(diagram.nodes.len(), 3);
        assert_eq!(diagram.edges.len(), 3);
        assert_eq!((diagram.edges[2].from, diagram.edges[2].to), (2, 0));
    }

    #[test]
    fn duplicate_ids_merge_into_one_node() {
        let diagram = parse_ok("graph TD\n  A --> B\n  B[Label] --> A\n  A[Other]");
        assert_eq!(diagram.nodes.len(), 2);
        // The later explicit label and shape win; edges point at the merged node.
        assert_eq!(diagram.nodes[0].label, "Other");
        assert_eq!(diagram.nodes[1].label, "Label");
        assert!(diagram
            .edges
            .iter()
            .all(|edge| edge.from < 2 && edge.to < 2));
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let with_comments = parse_ok(
            "%% leading comment\ngraph TD\n\n  %% between\n  A --> B %% trailing\n  %%{init: {}}%%\n  B --> C",
        );
        let without = parse_ok("graph TD\n A --> B\n B --> C");
        assert_eq!(with_comments, without);
        // `%%` inside a label is not a comment.
        let diagram = parse_ok("graph TD\n A[100%%] --> B");
        assert_eq!(diagram.nodes[0].label, "100%%");
    }

    #[test]
    fn semicolons_separate_statements() {
        let diagram = parse_ok("graph LR; A --> B; B --> C");
        assert_eq!(diagram.nodes.len(), 3);
        assert_eq!(diagram.edges.len(), 2);
    }

    #[test]
    fn statements_may_declare_nodes_without_edges() {
        let diagram = parse_ok("graph TD\n  A[one]\n  B(two)\n  C{three}");
        assert_eq!(diagram.nodes.len(), 3);
        assert!(diagram.edges.is_empty());
        // A bare id is a rectangle labelled with the id.
        let bare = parse_ok("graph TD\n  lonely");
        assert_eq!(bare.nodes[0].label, "lonely");
        assert_eq!(bare.nodes[0].shape, NodeShape::Rectangle);
    }

    #[test]
    fn self_loops_and_parallel_edges_are_kept() {
        let diagram = parse_ok("graph TD\n  A --> A\n  A --> B\n  A --> B");
        assert_eq!(diagram.edges.len(), 3);
        assert_eq!((diagram.edges[0].from, diagram.edges[0].to), (0, 0));
        assert_eq!(diagram.edges[1], diagram.edges[2]);
    }

    #[test]
    fn unknown_and_out_of_subset_syntax_is_a_typed_error() {
        for source in [
            "graph TD\n  A[[subroutine]]",
            "graph TD\n  A((circle))",
            "graph TD\n  A[unclosed",
            "graph TD\n  A -->",
            "graph TD\n  --> B",
            "graph TD\n  A -- text --> B",
            "graph TD\n  A --o B",
            "graph TD\n  subgraph one\n  A --> B\n  end",
            "graph TD\n  style A fill:#f00",
            "graph TD\n  classDef big font-size:20px",
            "graph TD\n  click A callback",
        ] {
            let error = parse(source).expect_err(source);
            assert!(
                matches!(
                    error,
                    MermaidError::UnsupportedStatement { .. }
                        | MermaidError::InvalidStatement { .. }
                        | MermaidError::InvalidHeader { .. }
                ),
                "{source:?}: {error:?}"
            );
        }
    }

    #[test]
    fn over_long_sources_are_rejected() {
        let source = format!("graph TD\n{}", "A --> B\n".repeat(MAX_MERMAID_SOURCE));
        let error = parse(&source).expect_err("too large");
        assert!(matches!(error, MermaidError::TooLarge { .. }));
    }

    #[test]
    fn too_many_nodes_or_edges_are_rejected() {
        let mut source = String::from("graph TD\n");
        for i in 0..=MAX_DIAGRAM_NODES {
            source.push_str(&format!("  N{i}\n"));
        }
        assert!(matches!(
            parse(&source),
            Err(MermaidError::TooComplex { .. })
        ));

        let mut source = String::from("graph TD\n  A\n  B\n");
        for _ in 0..=MAX_DIAGRAM_EDGES {
            source.push_str("  A --> B\n");
        }
        assert!(matches!(
            parse(&source),
            Err(MermaidError::TooComplex { .. })
        ));
    }

    #[test]
    fn labels_are_normalized_and_capped() {
        let long = "x".repeat(MAX_LABEL_CHARS + 30);
        let diagram = parse_ok(&format!("graph TD\n  A[{long}]"));
        assert_eq!(diagram.nodes[0].label.chars().count(), MAX_LABEL_CHARS + 1);
        assert!(diagram.nodes[0].label.ends_with('…'));
        // Whitespace runs collapse.
        let diagram = parse_ok("graph TD\n  A[  a   b\t c  ]");
        assert_eq!(diagram.nodes[0].label, "a b c");
    }

    #[test]
    fn crlf_lines_parse_like_lf() {
        let lf = "graph TD\n  A[one] --> B{two}\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse_ok(lf), parse_ok(&crlf));
    }

    #[test]
    fn node_index_finds_declared_ids() {
        let diagram = parse_ok("graph TD\n  alpha --> beta");
        assert_eq!(diagram.node_index("alpha"), Some(0));
        assert_eq!(diagram.node_index("beta"), Some(1));
        assert_eq!(diagram.node_index("gamma"), None);
    }

    #[test]
    fn seeded_random_mermaid_never_panics() {
        let alphabet: Vec<char> =
            "graph TD LR BT RL flowchart[](){}-->-.|=\"';: \n%%ABC_0123456789✓🙂"
                .chars()
                .collect();
        let mut rng = SplitMix64::new(0x0046_0046);
        for _ in 0..800 {
            let len = rng.below(160);
            let source: String = (0..len)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            let first = parse(&source);
            // Deterministic: the same input gives the same result.
            assert_eq!(first, parse(&source));
            if let Ok(diagram) = &first {
                assert!(diagram.nodes.len() <= MAX_DIAGRAM_NODES);
                assert!(diagram.edges.len() <= MAX_DIAGRAM_EDGES);
                for node in &diagram.nodes {
                    assert!(!node.id.is_empty());
                    assert!(node.label.chars().count() <= MAX_LABEL_CHARS + 1);
                }
            }
        }
    }
}
