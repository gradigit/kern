//! Lightweight lexical coloring of fenced code. Source bytes, layout
//! metrics and caret positions are independent of the colors. Offscreen
//! blocks are never lexed. Limit work on very long or generated listings.
use std::ops::Range;

use crate::paint::Style;
use crate::theme::Role;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    CStyle,
    Rust,
    Python,
    Shell,
    Data,
    Json,
    Sql,
    Markup,
}

impl Language {
    fn from_fence(line: &str) -> Option<Self> {
        let intro = line.trim_start();
        let tag = intro
            .trim_start_matches(['`', '~'])
            .split_whitespace()
            .next()?;
        if tag.len() > 32 {
            return None;
        }
        Some(match tag.to_ascii_lowercase().as_str() {
            "rs" | "rust" => Self::Rust,
            "c" | "cc" | "c++" | "cpp" | "h" | "cs" | "c#" | "csharp" | "swift" | "objc"
            | "objective-c" | "java" | "kt" | "kotlin" | "scala" | "go" | "golang" | "js"
            | "jsx" | "ts" | "tsx" | "javascript" | "typescript" | "css" | "dart" | "php" => {
                Self::CStyle
            }
            "py" | "python" | "python3" | "rb" | "ruby" | "r" => Self::Python,
            "ps" | "ps1" | "pwsh" | "powershell" | "sh" | "zsh" | "bash" | "shell" => Self::Shell,
            "toml" | "yaml" | "ini" | "yml" => Self::Data,
            "json" | "jsonc" => Self::Json,
            "sql" | "postgres" | "postgresql" | "sqlite" | "mysql" => Self::Sql,
            "xml" | "html" | "svg" | "xhtml" => Self::Markup,
            _ => return None,
        })
    }

    fn line_comment(self, rest: &[u8]) -> bool {
        match self {
            Self::Rust | Self::CStyle | Self::Json => rest.starts_with(b"//"),
            Self::Data | Self::Shell | Self::Python => rest.starts_with(b"#"),
            Self::Sql => rest.starts_with(b"--"),
            Self::Markup => false,
        }
    }

    fn word(self, value: &str, after: &str, before: &str) -> Option<Role> {
        if matches!(
            value,
            "true"
                | "false"
                | "TRUE"
                | "FALSE"
                | "True"
                | "False"
                | "null"
                | "nil"
                | "None"
                | "undefined"
                | "NULL"
        ) {
            return Some(Role::Math);
        }
        if self == Self::Data {
            return after
                .trim_start_matches([' ', '\t'])
                .starts_with([':', '='])
                .then_some(Role::Link);
        }
        if self == Self::Markup {
            return (before.ends_with('<') || before.ends_with("</")).then_some(Role::Link);
        }
        if self == Self::Sql {
            const SQL: &str = "select insert into update delete from where and as or group by order having limit union distinct all create alter drop set values table left right outer inner join on case when then else end not like is in primary key desc asc count";
            return SQL
                .split(' ')
                .any(|s| value.eq_ignore_ascii_case(s))
                .then_some(Role::Link);
        }
        if matches!(
            value,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "crate"
                | "def"
                | "default"
                | "defer"
                | "do"
                | "elif"
                | "else"
                | "enum"
                | "except"
                | "export"
                | "extends"
                | "extern"
                | "final"
                | "finally"
                | "fn"
                | "for"
                | "from"
                | "func"
                | "function"
                | "guard"
                | "if"
                | "impl"
                | "implements"
                | "import"
                | "in"
                | "interface"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "namespace"
                | "new"
                | "of"
                | "package"
                | "pass"
                | "private"
                | "protected"
                | "protocol"
                | "pub"
                | "public"
                | "raise"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "throws"
                | "trait"
                | "try"
                | "type"
                | "unsafe"
                | "use"
                | "using"
                | "val"
                | "var"
                | "virtual"
                | "where"
                | "while"
                | "with"
                | "yield"
                | "echo"
                | "fi"
                | "done"
                | "then"
                | "esac"
                | "and"
                | "not"
                | "or"
                | "is"
                | "lambda"
                | "end"
        ) {
            return Some(Role::Link);
        }
        if value.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            || matches!(
                value,
                "int"
                    | "void"
                    | "char"
                    | "bool"
                    | "float"
                    | "double"
                    | "long"
                    | "string"
                    | "str"
                    | "u8"
                    | "u16"
                    | "u32"
                    | "u64"
                    | "i32"
                    | "i64"
                    | "usize"
                    | "f32"
                    | "f64"
            )
        {
            return Some(Role::Widget);
        }
        after.starts_with(['(', '!']).then_some(Role::Math)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Highlight {
    block: Option<usize>,
    spans: Vec<(Range<usize>, Role)>,
}

impl Highlight {
    pub fn for_fragment(&mut self, index: &kern_core::BlockIndex, block: usize, source: &str) {
        if self.block == Some(block) {
            return;
        }
        if index.blocks()[block].starts_block() {
            self.for_block(block, source);
            return;
        }
        self.block = Some(block);
        self.spans.clear();
        let first = index.logical_blocks(block).start;
        let header = index
            .text_buffer()
            .slice(index.blocks()[first].range.clone());
        if let Some(lang) = header.lines().next().and_then(Language::from_fence) {
            self.scan(lang, source, 0);
        }
    }

    pub fn for_block(&mut self, block: usize, source: &str) {
        if self.block == Some(block) {
            return;
        }
        self.block = Some(block);
        self.spans.clear();
        // One lexical pass per visible block per frame. Skip generated
        // listings over this size, including very long individual lines.
        if source.len() > 64 * 1024 {
            return;
        }
        let Some((header, body)) = source.split_once('\n') else {
            return;
        };
        let Some(language) = Language::from_fence(header) else {
            return;
        };
        let base = source.len() - body.len();
        let fence = header.trim_start().chars().next().unwrap_or('`');
        let end = body
            .trim_end_matches(['\r', '\n'])
            .rfind('\n')
            .filter(|&i| {
                body[i + 1..]
                    .trim_start()
                    .starts_with(&fence.to_string().repeat(3))
            })
            .map_or(body.len(), |i| i + 1);
        self.scan(language, &body[..end], base);
    }

    fn scan(&mut self, lang: Language, body: &str, base: usize) {
        let b = body.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let start = i;
            let c = b[i];
            i += 1;
            let role = if lang.line_comment(&b[start..]) {
                i = body[start..].find('\n').map_or(b.len(), |n| start + n);
                Role::Marker
            } else if matches!(
                lang,
                Language::CStyle | Language::Rust | Language::Sql | Language::Json
            ) && b[start..].starts_with(b"/*")
            {
                i = body[start + 2..]
                    .find("*/")
                    .map_or(b.len(), |n| start + 4 + n);
                Role::Marker
            } else if lang == Language::Markup && b[start..].starts_with(b"<!--") {
                i = body[start + 4..]
                    .find("-->")
                    .map_or(b.len(), |n| start + 7 + n);
                Role::Marker
            } else if matches!(c, b'"' | b'\'' | b'`') {
                if lang == Language::Rust
                    && c == b'\''
                    && b.get(i).is_some_and(u8::is_ascii_alphabetic)
                    && b.get(i + 1) != Some(&b'\'')
                {
                    continue;
                }
                let triple = lang == Language::Python && b[i..].starts_with(&[c, c]);
                if triple {
                    i += 2;
                }
                while i < b.len() {
                    if b[i] == b'\n' && !triple && c != b'`' {
                        break;
                    }
                    if b[i] == b'\\' && i + 1 < b.len() {
                        i += 2;
                        continue;
                    }
                    if b[i] == c && (!triple || b[i..].starts_with(&[c, c, c])) {
                        i += if triple { 3 } else { 1 };
                        break;
                    }
                    i += 1;
                }
                if lang == Language::Json
                    && body[i..].trim_start_matches([' ', '\t']).starts_with(':')
                {
                    Role::Link
                } else {
                    Role::Code
                }
            } else if c == b'$' && lang == Language::Shell {
                let brace = b.get(i) == Some(&b'{');
                i += usize::from(brace);
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                if brace && b.get(i) == Some(&b'}') {
                    i += 1;
                }
                // Variable color in named themes, plain text in old palettes.
                Role::Text
            } else if c.is_ascii_digit() {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'.' | b'_')) {
                    i += 1;
                }
                Role::Math
            } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let Some(color) = lang.word(&body[start..i], &body[i..], &body[..start]) else {
                    continue;
                };
                color
            } else {
                continue;
            };
            self.spans.push((base + start..base + i, role));
        }
    }

    pub fn style(&self, offset: usize, fallback: Style) -> Style {
        let idx = self.spans.partition_point(|(s, _)| s.end <= offset);
        match self.spans.get(idx) {
            Some((s, role)) if s.contains(&offset) => Style::Syntax(*role),
            _ => fallback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans_are_ordered_utf8_ranges_and_ignore_comment_markers_in_strings() {
        for (lang, example, literal, comment) in [
            (
                "rust",
                "let msg = \"// 한글\"; // after",
                "\"// 한글\"",
                "// after",
            ),
            (
                "typescript",
                "const msg = 'é'; /* A\nB */",
                "'é'",
                "/* A\nB */",
            ),
            (
                "py",
                "x = \"\"\"#a\nb\"\"\" # rest",
                "\"\"\"#a\nb\"\"\"",
                "# rest",
            ),
            ("SQL", "SELECT '日本語' -- x", "'日本語'", "-- x"),
            ("yaml", "item: \"hello\" # hi", "\"hello\"", "# hi"),
            (
                "html",
                "<a title=\"hi\">메모</a><!-- x -->",
                "\"hi\"",
                "<!-- x -->",
            ),
        ] {
            let s = format!("```{lang}\n{example}\n```");
            let mut syntax = Highlight::default();
            syntax.for_block(1, &s);
            let mut last = 0;
            for (range, _) in &syntax.spans {
                assert!(range.start >= last && !s[range.clone()].is_empty());
                last = range.end;
            }
            for (word, role) in [(literal, Role::Code), (comment, Role::Marker)] {
                assert!(
                    syntax
                        .spans
                        .iter()
                        .any(|(r, k)| *k == role && &s[r.clone()] == word),
                    "{lang}: {word:?}"
                );
            }
        }
    }
}
