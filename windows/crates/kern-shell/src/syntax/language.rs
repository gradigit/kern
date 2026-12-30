//! Language aliases and token categories for the native syntax palette.
//! Classify borrowed tokens directly. Capitalization of the on-screen
//! language label and the source text is independent of this lookup.

use crate::theme::Role;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Language {
    CStyle,
    JavaScript,
    Rust,
    Swift,
    Php,
    Python,
    Ruby,
    Shell,
    PowerShell,
    Sql,
    Markup,
    Css,
    Json,
    Yaml,
    Toml,
    Lua,
    Haskell,
    Elixir,
    Clojure,
    OCaml,
    Perl,
    R,
    Graphql,
    Protobuf,
    Dockerfile,
    Makefile,
    Terraform,
    Generic,
}

impl Language {
    pub(super) fn named(tag: &str) -> Option<Self> {
        use Language::*;
        if tag.is_empty() {
            return None;
        }
        // No supported alias exceeds this inline buffer. An unusually
        // long unknown language uses the fallback without allocating.
        let mut lower = [0_u8; 16];
        let Some(bytes) = lower.get_mut(..tag.len()) else {
            return Some(Generic);
        };
        bytes.copy_from_slice(tag.as_bytes());
        bytes.make_ascii_lowercase();
        Some(match std::str::from_utf8(bytes).ok()? {
            "rs" | "rust" => Rust,
            "swift" => Swift,
            "php" => Php,
            "js" | "jsx" | "ts" | "tsx" | "javascript" | "typescript" => JavaScript,
            "c" | "cc" | "c++" | "cpp" | "cxx" | "hpp" | "h" | "cs" | "c#" | "csharp" | "objc"
            | "objective-c" | "java" | "kt" | "kotlin" | "scala" | "go" | "golang" | "dart"
            | "zig" => CStyle,
            "py" | "python" | "python3" => Python,
            "rb" | "ruby" => Ruby,
            "r" => R,
            "ps" | "ps1" | "pwsh" | "powershell" => PowerShell,
            "sh" | "zsh" | "bash" | "shell" => Shell,
            "toml" | "ini" => Toml,
            "yaml" | "yml" => Yaml,
            "json" | "jsonc" => Json,
            "sql" | "postgres" | "postgresql" | "sqlite" | "mysql" => Sql,
            "xml" | "htm" | "html" | "svg" | "xhtml" => Markup,
            "css" | "scss" => Css,
            "lua" => Lua,
            "haskell" | "hs" => Haskell,
            "elixir" | "ex" | "exs" => Elixir,
            "clojure" | "clj" => Clojure,
            "ocaml" | "ml" => OCaml,
            "perl" | "pl" => Perl,
            "graphql" | "gql" => Graphql,
            "proto" | "protobuf" => Protobuf,
            "docker" | "dockerfile" => Dockerfile,
            "make" | "makefile" => Makefile,
            "tf" | "hcl" | "terraform" => Terraform,
            _ => Generic,
        })
    }

    pub(super) fn line_comment(self, rest: &[u8]) -> bool {
        use Language::*;
        match rest[0] {
            b'/' => {
                matches!(
                    self,
                    Rust | Swift
                        | CStyle
                        | JavaScript
                        | Php
                        | Json
                        | Css
                        | Protobuf
                        | Terraform
                        | Generic
                ) && rest.get(1) == Some(&b'/')
            }
            b'#' => matches!(
                self,
                Yaml | Toml
                    | Shell
                    | PowerShell
                    | Python
                    | Ruby
                    | R
                    | Elixir
                    | Perl
                    | Graphql
                    | Dockerfile
                    | Makefile
                    | Terraform
                    | Php
                    | Generic
            ),
            b'-' => matches!(self, Sql | Lua | Haskell) && rest.get(1) == Some(&b'-'),
            b';' => self == Clojure,
            _ => false,
        }
    }

    pub(super) fn block_comment(self) -> Option<(&'static str, &'static str)> {
        use Language::*;
        match self {
            Rust | Swift | CStyle | JavaScript | Php | Json | Sql | Css | Terraform | Generic => {
                Some(("/*", "*/"))
            }
            Markup => Some(("<!--", "-->")),
            Haskell => Some(("{-", "-}")),
            OCaml => Some(("(*", "*)")),
            Lua => Some(("--[[", "]]")),
            PowerShell => Some(("<#", "#>")),
            _ => None,
        }
    }

    pub(super) fn multiline_string(self) -> Option<u8> {
        use Language::*;
        match self {
            JavaScript | Generic | Shell | CStyle => Some(b'`'),
            Python | Swift | Graphql | Elixir => Some(b'"'),
            _ => None,
        }
    }

    pub(super) fn variable(self, c: u8) -> bool {
        use Language::*;
        match c {
            b'$' => matches!(
                self,
                Shell | PowerShell | Php | Perl | Css | Dockerfile | Makefile | Graphql
            ),
            b'@' | b'%' => self == Perl,
            _ => false,
        }
    }

    pub(super) fn word_extra(self, c: u8) -> bool {
        use Language::*;
        match c {
            b'-' => matches!(
                self,
                Css | Markup | Yaml | Toml | Makefile | PowerShell | Clojure
            ),
            b'.' => matches!(self, Markup | Yaml | Toml | Makefile | R),
            b':' => self == Markup,
            _ => false,
        }
    }

    // The keyword and builtin roles are the first two theme syntax slots.
    pub(super) fn word(self, value: &str, after: &str, before: &str) -> Option<Role> {
        use Language::*;
        let key = Role::Link;
        let builtin = Role::Widget;
        let sees = |marker| after.trim_start_matches([' ', '\t']).starts_with(marker);
        let mut lower = [0_u8; 20];
        let value = if matches!(self, Sql | PowerShell | Dockerfile | Yaml) {
            let bytes = lower.get_mut(..value.len());
            if let Some(bytes) = bytes {
                bytes.copy_from_slice(value.as_bytes());
                bytes.make_ascii_lowercase();
                std::str::from_utf8(bytes).ok()?
            } else {
                value
            }
        } else {
            value
        };
        let keyword = match self {
            Generic => return None,
            CStyle | JavaScript | Php | Swift | Rust => {
                if matches!(
                    value,
                    "console"
                        | "std"
                        | "printf"
                        | "fmt"
                        | "println"
                        | "int"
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
                        | "i8"
                        | "i16"
                        | "i32"
                        | "i64"
                        | "usize"
                        | "isize"
                        | "f32"
                        | "f64"
                ) || value.as_bytes()[0].is_ascii_uppercase()
                {
                    return Some(builtin);
                }
                if matches!(value, "true" | "false" | "null" | "nil" | "undefined") {
                    return Some(Role::Math);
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
                        | "debugger"
                        | "default"
                        | "defer"
                        | "delete"
                        | "do"
                        | "else"
                        | "enum"
                        | "export"
                        | "extends"
                        | "extension"
                        | "extern"
                        | "fileprivate"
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
                        | "instanceof"
                        | "interface"
                        | "internal"
                        | "let"
                        | "loop"
                        | "match"
                        | "mod"
                        | "module"
                        | "move"
                        | "mut"
                        | "namespace"
                        | "new"
                        | "of"
                        | "open"
                        | "package"
                        | "private"
                        | "protected"
                        | "protocol"
                        | "pub"
                        | "public"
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
                        | "typeof"
                        | "unsafe"
                        | "use"
                        | "using"
                        | "val"
                        | "var"
                        | "virtual"
                        | "void"
                        | "where"
                        | "while"
                        | "with"
                        | "yield"
                ) {
                    return Some(key);
                }
                return after.starts_with(['(', '!']).then_some(Role::Math);
            }
            Python => {
                if matches!(
                    value,
                    "print"
                        | "len"
                        | "range"
                        | "list"
                        | "dict"
                        | "set"
                        | "tuple"
                        | "int"
                        | "float"
                        | "str"
                        | "bool"
                        | "bytes"
                        | "enumerate"
                        | "zip"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "and"
                        | "as"
                        | "assert"
                        | "async"
                        | "await"
                        | "break"
                        | "case"
                        | "class"
                        | "continue"
                        | "def"
                        | "del"
                        | "elif"
                        | "else"
                        | "except"
                        | "False"
                        | "finally"
                        | "for"
                        | "from"
                        | "global"
                        | "if"
                        | "import"
                        | "in"
                        | "is"
                        | "lambda"
                        | "match"
                        | "None"
                        | "nonlocal"
                        | "not"
                        | "or"
                        | "pass"
                        | "raise"
                        | "return"
                        | "True"
                        | "try"
                        | "while"
                        | "with"
                        | "yield"
                )
            }
            Shell => {
                if matches!(
                    value,
                    "echo"
                        | "cd"
                        | "ls"
                        | "cat"
                        | "grep"
                        | "rg"
                        | "sed"
                        | "awk"
                        | "find"
                        | "open"
                        | "pwd"
                        | "mkdir"
                        | "rm"
                        | "cp"
                        | "mv"
                        | "export"
                        | "set"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "for"
                        | "in"
                        | "do"
                        | "done"
                        | "if"
                        | "then"
                        | "elif"
                        | "else"
                        | "fi"
                        | "case"
                        | "esac"
                        | "while"
                        | "until"
                        | "function"
                        | "select"
                        | "time"
                        | "coproc"
                )
            }
            Ruby => {
                if matches!(
                    value,
                    "puts"
                        | "print"
                        | "require"
                        | "include"
                        | "extend"
                        | "attr_reader"
                        | "attr_accessor"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "alias"
                        | "begin"
                        | "break"
                        | "case"
                        | "class"
                        | "def"
                        | "do"
                        | "else"
                        | "elsif"
                        | "end"
                        | "ensure"
                        | "for"
                        | "if"
                        | "in"
                        | "module"
                        | "next"
                        | "redo"
                        | "rescue"
                        | "retry"
                        | "return"
                        | "self"
                        | "super"
                        | "then"
                        | "unless"
                        | "until"
                        | "when"
                        | "while"
                        | "yield"
                )
            }
            Sql => {
                if matches!(
                    value,
                    "count"
                        | "sum"
                        | "avg"
                        | "min"
                        | "max"
                        | "date_trunc"
                        | "coalesce"
                        | "row_number"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "select"
                        | "insert"
                        | "into"
                        | "update"
                        | "delete"
                        | "from"
                        | "where"
                        | "and"
                        | "as"
                        | "or"
                        | "group"
                        | "by"
                        | "order"
                        | "having"
                        | "limit"
                        | "offset"
                        | "union"
                        | "distinct"
                        | "all"
                        | "create"
                        | "alter"
                        | "drop"
                        | "set"
                        | "values"
                        | "table"
                        | "left"
                        | "right"
                        | "outer"
                        | "inner"
                        | "join"
                        | "on"
                        | "case"
                        | "when"
                        | "then"
                        | "else"
                        | "end"
                        | "not"
                        | "like"
                        | "is"
                        | "in"
                        | "primary"
                        | "key"
                        | "desc"
                        | "asc"
                        | "with"
                        | "true"
                        | "false"
                        | "null"
                )
            }
            Markup => {
                if after.starts_with('=') {
                    return Some(builtin);
                }
                before.ends_with('<') || before.ends_with("</") || before.ends_with("<?")
            }
            Css => {
                if sees(':') {
                    return Some(builtin);
                }
                before.ends_with('@')
                    || (after.starts_with('(')
                        && matches!(
                            value,
                            "rgb"
                                | "rgba"
                                | "hsl"
                                | "hsla"
                                | "url"
                                | "var"
                                | "calc"
                                | "clamp"
                                | "min"
                                | "max"
                        ))
            }
            Json => matches!(value, "true" | "false" | "null"),
            Yaml => {
                if sees(':') {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "true" | "false" | "null" | "yes" | "no" | "on" | "off"
                )
            }
            Toml => {
                if sees('=') {
                    return Some(builtin);
                }
                matches!(value, "true" | "false")
            }
            PowerShell => {
                if matches!(
                    value,
                    "write-host"
                        | "write-output"
                        | "get-item"
                        | "set-item"
                        | "select-object"
                        | "where-object"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "function"
                        | "param"
                        | "if"
                        | "elseif"
                        | "else"
                        | "foreach"
                        | "for"
                        | "while"
                        | "switch"
                        | "try"
                        | "catch"
                        | "throw"
                        | "return"
                        | "begin"
                        | "process"
                        | "end"
                )
            }
            Lua => matches!(
                value,
                "and"
                    | "break"
                    | "do"
                    | "else"
                    | "elseif"
                    | "end"
                    | "for"
                    | "function"
                    | "if"
                    | "in"
                    | "local"
                    | "nil"
                    | "not"
                    | "or"
                    | "repeat"
                    | "return"
                    | "then"
                    | "until"
                    | "while"
            ),
            Haskell => matches!(
                value,
                "data"
                    | "type"
                    | "newtype"
                    | "class"
                    | "instance"
                    | "where"
                    | "let"
                    | "in"
                    | "if"
                    | "then"
                    | "else"
                    | "case"
                    | "of"
                    | "module"
                    | "import"
                    | "deriving"
                    | "do"
            ),
            Elixir => matches!(
                value,
                "def"
                    | "defp"
                    | "defmodule"
                    | "defprotocol"
                    | "defimpl"
                    | "defstruct"
                    | "do"
                    | "end"
                    | "fn"
                    | "if"
                    | "else"
                    | "case"
                    | "when"
                    | "with"
                    | "receive"
                    | "after"
                    | "try"
                    | "catch"
                    | "rescue"
            ),
            Clojure => matches!(
                value,
                "def"
                    | "defn"
                    | "let"
                    | "if"
                    | "when"
                    | "cond"
                    | "fn"
                    | "loop"
                    | "recur"
                    | "ns"
                    | "require"
                    | "use"
                    | "doseq"
                    | "map"
                    | "filter"
                    | "reduce"
            ),
            OCaml => matches!(
                value,
                "let"
                    | "rec"
                    | "in"
                    | "match"
                    | "with"
                    | "type"
                    | "module"
                    | "functor"
                    | "sig"
                    | "struct"
                    | "open"
                    | "include"
                    | "if"
                    | "then"
                    | "else"
                    | "begin"
                    | "end"
            ),
            Perl => matches!(
                value,
                "sub"
                    | "my"
                    | "our"
                    | "local"
                    | "if"
                    | "elsif"
                    | "else"
                    | "while"
                    | "for"
                    | "foreach"
                    | "package"
                    | "use"
                    | "require"
                    | "return"
            ),
            R => {
                if matches!(
                    value,
                    "library"
                        | "require"
                        | "data.frame"
                        | "tibble"
                        | "ggplot"
                        | "mutate"
                        | "summarise"
                        | "filter"
                ) {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "function"
                        | "if"
                        | "else"
                        | "for"
                        | "while"
                        | "repeat"
                        | "in"
                        | "next"
                        | "break"
                        | "TRUE"
                        | "FALSE"
                        | "NULL"
                        | "NA"
                )
            }
            Graphql => matches!(
                value,
                "type"
                    | "interface"
                    | "union"
                    | "input"
                    | "enum"
                    | "scalar"
                    | "query"
                    | "mutation"
                    | "subscription"
                    | "fragment"
                    | "on"
                    | "schema"
            ),
            Protobuf => matches!(
                value,
                "syntax"
                    | "package"
                    | "import"
                    | "option"
                    | "message"
                    | "enum"
                    | "service"
                    | "rpc"
                    | "returns"
                    | "repeated"
                    | "optional"
                    | "oneof"
                    | "map"
                    | "reserved"
            ),
            Dockerfile => matches!(
                value,
                "from"
                    | "run"
                    | "cmd"
                    | "label"
                    | "maintainer"
                    | "expose"
                    | "env"
                    | "add"
                    | "copy"
                    | "entrypoint"
                    | "volume"
                    | "user"
                    | "workdir"
                    | "arg"
                    | "onbuild"
                    | "stopsignal"
                    | "healthcheck"
                    | "shell"
            ),
            Makefile => {
                if sees(':') {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "include"
                        | "ifeq"
                        | "ifneq"
                        | "ifdef"
                        | "ifndef"
                        | "else"
                        | "endif"
                        | "define"
                        | "endef"
                        | "override"
                        | "export"
                        | "unexport"
                )
            }
            Terraform => {
                if matches!(value, "true" | "false" | "null") {
                    return Some(builtin);
                }
                matches!(
                    value,
                    "terraform"
                        | "required_providers"
                        | "provider"
                        | "resource"
                        | "data"
                        | "module"
                        | "variable"
                        | "output"
                        | "locals"
                )
            }
        };
        keyword.then_some(key)
    }
}
