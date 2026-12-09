//! Shared helpers for the kern-shell integration tests.

#![allow(dead_code)]

use std::path::PathBuf;

use kern_shell::{App, Effect, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

/// Default wrap width of the tests.
pub const WIDTH: f32 = 320.0;
/// Default viewport height of the tests.
pub const HEIGHT: f32 = 120.0;

/// An empty app with mock metrics.
pub fn app(width: f32, height: f32) -> App<MockMetrics> {
    App::new(MockMetrics::monospace(), width, height)
}

/// An app over `text` with mock metrics.
pub fn app_with(text: &str, width: f32, height: f32) -> App<MockMetrics> {
    App::from_text(MockMetrics::monospace(), text, width, height)
}

/// Send one key with no modifier.
pub fn key(app: &mut App<MockMetrics>, key: Key) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key)))
}

/// Send one key with modifiers.
pub fn key_with(app: &mut App<MockMetrics>, key: Key, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key).with(modifiers)))
}

/// Send text through the character path.
pub fn type_text(app: &mut App<MockMetrics>, text: &str) -> Vec<Effect> {
    app.handle(Event::Text(text.to_string()))
}

/// Whether `effects` contains a repaint.
pub fn repaints(effects: &[Effect]) -> bool {
    effects.contains(&Effect::Repaint)
}

/// A path in cargo's target tmp directory (inside the repo, never `/tmp`).
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("tmp")
        });
    std::fs::create_dir_all(&dir).expect("create target tmp dir");
    dir.join(name)
}

/// `count` numbered plain-text lines separated by single newlines (no blank
/// line, no trailing newline, so every character belongs to a block).
pub fn numbered_lines(count: usize) -> String {
    (0..count)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A pseudo-random plain-text document (ASCII words, spaces and single line
/// breaks) for the reference-model replay.
pub fn plain_document(rng: &mut kern_core::rng::SplitMix64) -> String {
    const WORDS: &[&str] = &[
        "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa",
    ];
    let lines = 3 + rng.below(8);
    (0..lines)
        .map(|_| {
            let words = 1 + rng.below(6);
            (0..words)
                .map(|_| WORDS[rng.below(WORDS.len())])
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A pseudo-random Markdown document mixing constructs, wide chars and line
/// structure, exercised by the event soup.
pub fn markdown_document(rng: &mut kern_core::rng::SplitMix64) -> String {
    const FRAGMENTS: &[&str] = &[
        "plain text ",
        "**strong** ",
        "*em* ",
        "`code` ",
        "[link](https://example.com) ",
        "![image](pic.png) ",
        "é中🙂 ",
        "tab\there ",
        "a\r\nb\r\n",
        "> quote ",
        "- item ",
        "# heading ",
        "[ref]: /url\n",
        "```\ncode\n```\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n",
        "\n",
        "word ",
        "averylongwordwithoutanyspaces ",
        "trailing   ",
    ];
    let mut document = String::new();
    for _ in 0..(4 + rng.below(10)) {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        if rng.below(4) == 0 {
            document.push('\n');
        }
    }
    document
}
