//! The benchmark packet is documentation the bring-up session trusts, so its
//! required sections, their order, non-empty bodies and the absence of
//! unfinished placeholders are a test, not a habit.
//!
//! The packet lives at `windows/benchmarks/`; this crate is
//! `windows/crates/kern-shell`, hence the two-level ascent.

use std::path::{Path, PathBuf};

/// The packet directory.
fn packet_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks")
}

/// Read one packet file.
fn read(name: &str) -> String {
    let path = packet_dir().join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// Markers of an unfinished document: a placeholder left in a packet file is a
/// lie the next session would trust.
const UNFINISHED: [&str; 8] = ["TODO", "TBD", "FIXME", "XXX", "{{", "}}", "...", "lorem"];

/// Assert `text` has every required section, in order, each with a body.
fn assert_sections(text: &str, name: &str, required: &[&str]) {
    let mut last = 0;
    for section in required {
        let index = text
            .find(section)
            .unwrap_or_else(|| panic!("{name} misses the required section {section:?}"));
        assert!(index >= last, "{name}: section {section:?} is out of order");
        last = index;
        let rest = &text[index + section.len()..];
        let end = rest.find("\n## ").unwrap_or(rest.len());
        let body = &rest[..end];
        assert!(
            body.lines().any(|line| line.trim().len() > 20),
            "{name}: section {section:?} has an empty body"
        );
    }
}

/// Assert `text` has no unfinished placeholder.
fn assert_finished(text: &str, name: &str) {
    for marker in UNFINISHED {
        assert!(
            !text.contains(marker),
            "{name} still contains the placeholder {marker:?}"
        );
    }
}

#[test]
fn readme_has_the_required_sections_and_rows() {
    let readme = read("README.md");
    assert_sections(
        &readme,
        "README.md",
        &[
            "## Headless vs host",
            "## How to run",
            "## Packet layout",
            "## Row catalog",
            "## Claim rules",
            "## Baseline policy",
            "## Bounded wording",
            "## Latency log",
        ],
    );
    assert_finished(&readme, "README.md");
    for row in [
        "open_to_first_layout_ms",
        "command_mix_ms",
        "find_query_ms",
        "decoration_sweep_ms",
    ] {
        assert!(readme.contains(row), "README.md misses the row {row}");
    }
    for command in [
        "cargo run -p kern-bench --release",
        "cargo run -p kern-shell --bin shell-bench --release",
    ] {
        assert!(
            readme.contains(command),
            "README.md misses the command {command:?}"
        );
    }
    // The repeatability floor for a claim is stated, not implied.
    assert!(
        readme.contains("N >= 50"),
        "README.md states the claim floor"
    );
    assert!(
        readme.contains("KERN_LATENCY_LOG"),
        "README.md points at the latency log"
    );
    // A host run is defined, not assumed.
    assert!(
        readme.contains("host run is the Win32 app"),
        "README.md defines a host run"
    );
}

#[test]
fn claims_template_has_the_required_sections_and_vocabulary() {
    let template = read("CLAIMS-TEMPLATE.md");
    assert_sections(
        &template,
        "CLAIMS-TEMPLATE.md",
        &[
            "## Rules",
            "## Status vocabulary",
            "## Evidence classes",
            "## Fields",
            "## Allowed and forbidden wording",
        ],
    );
    assert_finished(&template, "CLAIMS-TEMPLATE.md");
    for status in ["unverified", "verified", "refuted"] {
        assert!(
            template.contains(status),
            "CLAIMS-TEMPLATE.md misses the status {status}"
        );
    }
    for field in ["Claim", "Evidence", "Machine", "Date", "Status"] {
        assert!(
            template.contains(field),
            "CLAIMS-TEMPLATE.md misses the field {field}"
        );
    }
    // The claim floor is repeated where a claim is written, not only in the
    // README.
    assert!(
        template.contains("N >= 50"),
        "CLAIMS-TEMPLATE.md repeats the claim floor"
    );
    // The example must never read as a real claim, and must not teach a
    // headless number as host evidence.
    let example = template
        .lines()
        .find(|line| line.starts_with("| EXAMPLE:"))
        .expect("an example row");
    assert!(example.ends_with("| unverified |"), "example is unverified");
    assert!(
        example.contains("KERN_LATENCY_LOG") || example.contains("screenshot"),
        "the example is host evidence: {example}"
    );
    assert!(
        template.contains("Allowed:"),
        "the template shows bounded wording"
    );
}

#[test]
fn local_artifacts_are_ignored() {
    let ignore = read(".gitignore");
    for pattern in ["reports/", "claims.md", "baseline"] {
        assert!(
            ignore.contains(pattern),
            ".gitignore covers {pattern:?}: {ignore}"
        );
    }
}

#[test]
fn packet_files_are_not_empty() {
    for name in ["README.md", "CLAIMS-TEMPLATE.md"] {
        let text = read(name);
        assert!(text.lines().count() > 10, "{name} is substantive");
    }
}
