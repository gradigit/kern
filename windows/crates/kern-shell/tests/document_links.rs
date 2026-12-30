//! Desktop document links go through the frame, which can select an
//! already edited tab. Tests inspect external effects without invoking
//! any OS handler.
mod common;
use common::{app, app_with, scratch_dir};
use kern_shell::{App, DocumentLink, Effect, Event};
use kern_view::{Caret, Command, MockMetrics, Modifiers};
use std::{fs, path::Path};

fn activate(source: &mut App<MockMetrics>) -> Vec<Effect> {
    let offset = source.text().find("[Go]").unwrap() + 1;
    source.handle(Event::LinkClick {
        offset,
        modifiers: Modifiers::CTRL,
    })
}

fn editor(dir: &Path, text: &str) -> App<MockMetrics> {
    let mut source = app(400., 240.).with_desktop();
    source.open_text(dir.join("index.md"), text);
    source
}

fn target(source: &mut App<MockMetrics>) -> Box<DocumentLink> {
    let effects = activate(source);
    assert!(
        !effects.iter().any(|e| matches!(e, Effect::OpenUrl(_))),
        "{effects:?}"
    );
    effects
        .into_iter()
        .find_map(|e| match e {
            Effect::FollowDocument(link) => Some(link),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing target {:?}", source.status_info()))
}

fn refused(source: &mut App<MockMetrics>) {
    let caret = source.state().caret();
    let effects = activate(source);
    assert!(
        !effects.iter().any(|e| matches!(
            e,
            Effect::OpenUrl(_) | Effect::FollowDocument(_) | Effect::OpenPath(_)
        )),
        "{:?} {effects:?}",
        source.text()
    );
    assert!(effects.contains(&Effect::Repaint), "{:?}", source.text());
    assert!(source
        .paint_plan()
        .status
        .unwrap()
        .items
        .iter()
        .any(|(k, v)| k == "message" && !v.is_empty()));
    assert_eq!(source.state().caret(), caret);
}

#[test]
fn bare_hosts_get_https_and_only_external_links_reach_the_os() {
    for (raw, wanted) in [
        ("example.com", "https://example.com"),
        (
            "example.com:8443/?next=https://example.org",
            "https://example.com:8443/?next=https://example.org",
        ),
        ("example.com/guide.md", "https://example.com/guide.md"),
        ("example.com?q=two#intro", "https://example.com?q=two#intro"),
        (
            "news.example.co.kr:8443/문서#x",
            "https://news.example.co.kr:8443/문서#x",
        ),
        ("localhost:8000/guide", "https://localhost:8000/guide"),
        ("127.0.0.1:3000", "https://127.0.0.1:3000"),
        ("한글.한국", "https://한글.한국"),
        ("https://notes.md", "https://notes.md"),
        ("http://example.com", "http://example.com"),
        ("mailto:a@example.com", "mailto:a@example.com"),
    ] {
        let mut source = app_with(&format!("[Go]({raw})"), 500., 200.).with_desktop();
        let result = activate(&mut source);
        assert_eq!(result, vec![Effect::OpenUrl(wanted.into())], "{raw:?}");
    }
}

#[test]
fn unsupported_or_missing_files_never_fall_through_to_the_browser() {
    let root = scratch_dir("local-names");
    let dir = root.join("docs");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("folder.md")).unwrap();
    fs::write(root.join("outside.md"), "outside").unwrap();
    for name in [
        "start.exe",
        "photo.png",
        "report.pdf",
        "note.txt.exe",
        "shortcut.lnk",
    ] {
        fs::write(dir.join(name), "text").unwrap();
    }
    for raw in [
        "folder.md",
        "missing.md",
        "missing.TXT",
        "missing.markdown#intro",
        "missing.mdown",
        "missing.mkd",
        "missing.text",
        "./missing.md",
        "unknown",
        "../outside.md",
        "%2E%2E%2Foutside.md",
        "/abspath.md",
        "//server/share/notes.md",
        "C:/local/file.md",
        "file:///C:/note.txt",
        "javascript:alert(1)",
        "file.md:stream.txt",
        "http:example.com",
        "example.com:bad",
        "abc%00.md",
        "start.exe",
        "photo.png",
        "report.pdf",
        "note.txt.exe",
        "shortcut.lnk",
        "images/local.png",
        "test@2x.png",
        "non.web.invalid:65539",
        "bad..example.com",
        "bare name.md",
        "%5C%5Cdevice%5Cnotes.md",
    ] {
        let mut source = editor(&dir, &format!("[Go](<{raw}>)"));
        refused(&mut source);
    }
    let mut untitled = app_with("[Go](notes.md)", 400., 240.).with_desktop();
    refused(&mut untitled);
}

#[test]
fn explicit_local_names_decode_once_and_reuse_the_normal_open_state() {
    let dir = scratch_dir("document-links");
    fs::create_dir(dir.join("docs")).unwrap();
    fs::create_dir(dir.join("example.com")).unwrap();
    let text = "# Intro\n\n## Team_Notes — Plan\n\n한글\n";
    let bytes = format!("\u{feff}{}", text.replace('\n', "\r\n"));
    for (raw, file) in [
        ("notes.md", "notes.md"),
        ("docs/가%20나.md", "docs/가 나.md"),
        ("docs/folder/../title.MARKDOWN", "docs/title.MARKDOWN"),
        ("./example.com/guide.md", "example.com/guide.md"),
        ("./team notes.txt", "team notes.txt"),
        ("notes%23one.MkD", "notes#one.MkD"),
        ("notes%2520.md", "notes%20.md"),
        ("notes%2Emd", "notes.md"),
        ("draft.mdown", "draft.mdown"),
        ("plain.TEXT", "plain.TEXT"),
    ] {
        let path = dir.join(file);
        fs::write(&path, &bytes).unwrap();
        let doc = format!("[Go](<{raw}?v=1#TeamNotes%20Plan>)");
        let mut source = editor(&dir, &doc);
        let link = target(&mut source);
        assert_eq!(link.path(), path, "{raw:?}");
        assert_eq!(link.fragment(), Some("TeamNotes%20Plan"));
        let mut dest = app(400., 240.).with_desktop();
        let results = dest.handle(Event::FollowDocument(link));
        assert_eq!(dest.path(), Some(path.as_path()), "{raw:?} {results:?}");
        assert_eq!(dest.text(), text);
        assert!(!dest.is_dirty());
        assert_eq!(dest.state().caret().offset, text.find("Team").unwrap());
        assert!(results.iter().any(|e| matches!(e, Effect::SaveConfig(_))));
        assert!(!dest
            .handle(Event::FileTick)
            .iter()
            .any(|e| matches!(e, Effect::ShowWarning(_) | Effect::ShowError(_))));
        assert_eq!(source.text(), doc);
        assert_eq!(source.state().caret().offset, 0);
        assert_eq!(fs::read(path).unwrap(), bytes.as_bytes());
        dest.state().assert_invariants();
    }
}

#[test]
fn existing_tabs_use_the_current_heading_without_opening_or_dropping_history() {
    let dir = scratch_dir("live-links");
    let path = dir.join("notes.md");
    fs::write(&path, "Earlier").unwrap();
    let mut dest = App::open(MockMetrics::monospace(), &path, 500., 160.)
        .unwrap()
        .with_desktop();
    dest.handle(Event::Text("# 새 제목\n\n".into()));
    let edited = dest.text();
    for (address, expected) in [
        ("notes.md#%EC%83%88-%EC%A0%9C%EB%AA%A9", 2),
        ("notes.md", 2),
        ("notes.md#missing", 2),
        ("notes.md#", 0),
    ] {
        let mut source = editor(&dir, &format!("[Go][note]\n\n[note]: {address}"));
        let event = Event::FollowDocument(target(&mut source));
        let effects = dest.handle(event);
        assert!(!effects
            .iter()
            .any(|e| matches!(e, Effect::SaveConfig(_) | Effect::ShowError(_))));
        assert_eq!(dest.state().caret().offset, expected, "{address}");
        assert_eq!(dest.text(), edited);
        assert!(dest.is_dirty());
    }
    dest.state_mut().apply(Command::Undo);
    assert_eq!(dest.text(), "Earlier");
    let mut source = editor(&dir, "[Go](notes.md)");
    let event = Event::FollowDocument(target(&mut source));
    for mut other in [
        editor(&dir, "Existing"),
        app_with("Unsaved", 300., 120.).with_desktop(),
    ] {
        other.state_mut().set_caret(Caret::before(1));
        let before = other.text();
        other.handle(event.clone());
        assert_eq!(other.text(), before);
        assert_eq!(other.state().caret().offset, 1);
    }
}

#[cfg(unix)]
#[test]
fn relative_symlinks_must_lead_to_documents_in_the_same_folder_even_at_read_time() {
    use std::os::unix::fs::symlink;
    let root = scratch_dir("link-boundary");
    let dir = root.join("docs");
    fs::create_dir_all(dir.join("local")).unwrap();
    fs::create_dir_all(root.join("docs-other")).unwrap();
    fs::write(dir.join("local/a.txt"), "inside").unwrap();
    fs::write(root.join("docs-other/a.txt"), "outside").unwrap();
    fs::write(dir.join("other.bin"), "binary").unwrap();
    symlink("local/a.txt", dir.join("ok.md")).unwrap();
    symlink("other.bin", dir.join("no.md")).unwrap();
    symlink("../docs-other", dir.join("outside")).unwrap();
    let mut source = editor(&dir, "[Go](ok.md)");
    let link = target(&mut source);
    assert_eq!(link.path(), dir.join("local/a.txt"));
    refused(&mut editor(&dir, "[Go](outside/a.txt)"));
    refused(&mut editor(&dir, "[Go](no.md)"));
    // Replace the destination's parent in the isolated test tree between
    // dispatch and read. No bytes from outside can reach the new editor.
    fs::rename(dir.join("local"), dir.join("moved")).unwrap();
    symlink("../docs-other", dir.join("local")).unwrap();
    let mut dest = app(300., 120.).with_desktop();
    let effects = dest.handle(Event::FollowDocument(link));
    assert!(effects.iter().any(|e| matches!(e, Effect::ShowError(_))));
    assert!(dest.text().is_empty());
    assert!(dest.path().is_none());
}

#[cfg(windows)]
#[test]
fn a_changed_ntfs_junction_cannot_redirect_a_document_link() {
    use std::time::SystemTime;
    struct LocalDir(std::path::PathBuf);
    impl Drop for LocalDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // A junction must be created on NTFS, including in tests launched
    // from a redirected checkout.
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("kern-link-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let root = LocalDir(root);
    let dir = root.0.join("docs");
    fs::create_dir_all(dir.join("local")).unwrap();
    fs::create_dir(root.0.join("other")).unwrap();
    fs::write(dir.join("local/a.md"), "# Inside").unwrap();
    fs::write(root.0.join("other/a.md"), "# Outside").unwrap();
    let mut source = editor(&dir, "[Go](local/a.md#inside)");
    let first = target(&mut source);
    let mut dest = app(300., 120.).with_desktop();
    dest.handle(Event::FollowDocument(first.clone()));
    assert_eq!(dest.text(), "# Inside");
    assert_eq!(dest.state().caret().offset, 2);

    fs::rename(dir.join("local"), dir.join("moved")).unwrap();
    let result = std::process::Command::new("cmd.exe")
        .current_dir(&dir)
        .args(["/D", "/C", "mklink", "/J", "local", r"..\other"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(dir.join("local/a.md").is_file());
    refused(&mut source);
    let mut empty = app(300., 120.).with_desktop();
    let effects = empty.handle(Event::FollowDocument(first));
    assert!(effects.iter().any(|e| matches!(e, Effect::ShowError(_))));
    assert!(empty.text().is_empty());
    assert!(empty.path().is_none());
    fs::remove_dir(dir.join("local")).unwrap();
}
