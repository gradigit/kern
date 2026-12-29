//! Optional Mermaid CLI integration. Only the asynchronous paint path can
//! start a render. The Markdown body is always data in a file, never an
//! argument, a command, or a file name.
use super::{decode_file, DecodedImage, Target};
use crate::OfficialMermaid;
use sha2::{Digest, Sha256};
#[cfg(any(windows, test))]
use std::fs;
#[cfg(any(windows, test))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(any(windows, test))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[cfg(windows)]
mod process;

#[derive(PartialEq, Clone)]
pub(super) struct Renderer {
    command: String,
    puppeteer: String,
    directory: PathBuf,
    timeout: Duration,
    dark: bool,
    width: u32,
}

pub(super) fn bucket(width: f32) -> u32 {
    ((width / 64.).round() * 64.).max(280.) as u32
}

fn setting(name: &str, fallback: &str) -> String {
    std::env::var(format!("KERN_OFFICIAL_MERMAID_{name}"))
        .ok()
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.trim())
        .to_owned()
}

fn directory(options: &OfficialMermaid) -> PathBuf {
    let path = setting("CACHE_DIR", &options.cache_directory);
    if !path.is_empty() {
        return std::path::absolute(&path).unwrap_or_else(|_| path.into());
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Kern")
        .join("OfficialMermaidRenderer")
}

impl Renderer {
    pub(super) fn configured(options: &OfficialMermaid, dark: bool, width: f32) -> Option<Self> {
        let mut command = setting("RENDERER_COMMAND", &options.command);
        if command.is_empty() {
            if !options.use_npx && setting("USE_NPX", "") != "1" {
                return None;
            }
            let version = setting("CLI_VERSION", "11.15.0");
            command = format!("npx -y @mermaid-js/mermaid-cli@{version}");
        }
        let timeout = setting("RENDER_TIMEOUT_SECONDS", "")
            .parse::<f64>()
            .ok()
            .filter(|t| *t > 0.)
            .and_then(|t| Duration::try_from_secs_f64(t.max(1.)).ok())
            .unwrap_or_else(|| {
                Duration::from_secs(match options.timeout_seconds {
                    0 => 30,
                    s => u64::from(s),
                })
            });
        Some(Self {
            command,
            puppeteer: setting("PUPPETEER_CONFIG_FILE", &options.puppeteer_config_file),
            directory: directory(options),
            timeout,
            dark,
            width: bucket(width),
        })
    }

    pub(super) fn resize(&mut self, width: f32) {
        self.width = bucket(width);
    }

    fn theme(&self) -> &'static str {
        if self.dark {
            "dark"
        } else {
            "default"
        }
    }

    fn path(&self, body: &str) -> PathBuf {
        let mut hash = Sha256::new();
        hash.update(b"kern-mermaid-official-v3\npng\n");
        hash.update(format!("{}\n{}\n", self.theme(), self.width));
        hash.update(&self.command);
        hash.update(b"\x1f");
        hash.update(&self.puppeteer);
        hash.update(b"\n");
        hash.update(body);
        self.directory.join(format!("{:x}.png", hash.finalize()))
    }

    pub(super) fn render(&self, body: &str, active: &dyn Fn() -> bool) -> Option<DecodedImage> {
        let output = self.path(body);
        if let Ok(image) = decode_file(&output, Target::Original) {
            return Some(image);
        }
        #[cfg(windows)]
        return self.render_to(body, output, active, |work| {
            process::run(self, work, active)
        });
        #[cfg(not(windows))]
        {
            let _ = active;
            None
        }
    }

    #[cfg(any(windows, test))]
    fn render_to(
        &self,
        body: &str,
        output: PathBuf,
        active: &dyn Fn() -> bool,
        run: impl FnOnce(&Path) -> bool,
    ) -> Option<DecodedImage> {
        if !active() {
            return None;
        }
        let work = Work::create(&self.directory).ok()?;
        fs::write(
            work.0.join("diagram.mmd"),
            format!("{}\n", body.trim().replace("\r\n", "\n")),
        )
        .ok()?;
        if !active() || !run(&work.0) || !active() {
            return None;
        }
        let png = work.0.join("diagram.png");
        let mut image = decode_file(&png, Target::Original).ok()?;
        // Publish only complete, decodable files. The temporary directory
        // is on the same volume as the cache, even for a custom location.
        if active() {
            fs::rename(&png, &output).ok()?;
            image.path = output;
            return Some(image);
        }
        None
    }
}

#[cfg(any(windows, test))]
struct Work(PathBuf);

#[cfg(any(windows, test))]
impl Work {
    fn create(parent: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(parent)?;
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".work-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(any(windows, test))]
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
pub(crate) fn clear(options: &OfficialMermaid) -> std::io::Result<usize> {
    clear_generated(&directory(options))
}

#[cfg(any(windows, test))]
fn clear_generated(path: &Path) -> std::io::Result<usize> {
    let mut count = 0;
    let files = match fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        result => result?,
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".png")) else {
            continue;
        };
        if stem.len() == 64
            && stem
                .bytes()
                .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
            && file.file_type()?.is_file()
        {
            fs::remove_file(file.path())?;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageStore;
    use std::sync::Arc;
    const PNG: &[u8] = include_bytes!("../../../../../test-fixtures/benchmark-test-image.png");

    fn setup() -> (Work, Renderer) {
        let temp = Work::create(&std::env::temp_dir()).unwrap();
        let renderer = Renderer {
            command: "fake CLI".to_string(),
            puppeteer: String::new(),
            directory: temp.0.clone(),
            width: bucket(755.),
            dark: false,
            timeout: Duration::from_secs(1),
        };
        (temp, renderer)
    }

    #[test]
    fn identity_includes_renderer_body_theme_and_width_bucket() {
        let (_dir, mut r) = setup();
        assert_eq!(bucket(262.), 280);
        assert_eq!(bucket(480.), 512);
        let first = r.path("graph TD");
        assert_ne!(first, r.path("graph LR"));
        assert_eq!(first.file_name().unwrap().len(), 68);
        r.resize(767.);
        assert_eq!(first, r.path("graph TD"));
        r.resize(900.);
        assert_ne!(first, r.path("graph TD"));
        r.resize(755.);
        r.dark = true;
        assert_ne!(first, r.path("graph TD"));
        r.dark = false;
        r.puppeteer = "prefs.json".into();
        assert_ne!(first, r.path("graph TD"));
        r.puppeteer.clear();
        r.command = "other".into();
        assert_ne!(first, r.path("graph TD"));
    }

    #[test]
    fn work_lifetime_covers_success_failure_and_cancellation() {
        let (dir, r) = setup();
        let body = "   graph TD\r\nA-->B\r\n";
        let path = r.path(body);
        let count = || fs::read_dir(&dir.0).unwrap().count();
        let active = std::cell::Cell::new(true);
        for (code, bytes, keep) in [
            (false, PNG, true),
            (true, b"corrupt".as_slice(), true),
            (true, PNG, false),
        ] {
            active.set(true);
            assert!(r
                .render_to(body, path.clone(), &|| active.get(), |work| {
                    fs::write(work.join("diagram.png"), bytes).unwrap();
                    active.set(keep);
                    code
                })
                .is_none());
            assert_eq!(count(), 0);
        }
        let image = r
            .render_to(body, path.clone(), &|| true, |work| {
                assert_eq!(
                    fs::read_to_string(work.join("diagram.mmd")).unwrap(),
                    "graph TD\nA-->B\n"
                );
                fs::write(work.join("diagram.png"), PNG).unwrap();
                true
            })
            .unwrap();
        assert_eq!(image.path, path);
        assert_eq!(count(), 1);
        assert_eq!(image.rgba, r.render(body, &|| true).unwrap().rgba);
        fs::write(dir.0.join("save-me.png"), PNG).unwrap();
        fs::create_dir(dir.0.join(format!("{}.png", "f".repeat(64)))).unwrap();
        assert_eq!(clear_generated(&dir.0).unwrap(), 1);
        assert!(!path.exists());
        assert_eq!(count(), 2);
    }

    #[test]
    fn visible_render_is_coalesced_and_old_width_results_are_retired() {
        let (_dir, r) = setup();
        let graph = kern_core::mermaid::parse_editor("graph LR\nA-->B").unwrap();
        fs::write(r.path(&graph.source), PNG).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let store = ImageStore::background(move || {
            let _ = tx.send(());
        });
        store.set_max_width(755.);
        store.inner.borrow_mut().diagrams.renderer = Some(Arc::new(r));
        assert!(store.official_image(&graph, false).is_none());
        assert_eq!(store.stats().misses, 0);
        for _ in 0..4 {
            assert!(store.official_image(&graph, true).is_none());
        }
        assert_eq!(store.stats().misses, 1);
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        store.set_max_width(544.);
        assert!(store.take_changes().0.is_empty());
        assert!(store.official_image(&graph, false).is_none());
        store.set_max_width(759.);
        assert!(store.official_image(&graph, true).is_none());
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(!store.take_changes().0.is_empty());
        assert!(store.official_image(&graph, false).is_some());
        store.set_max_width(740.);
        assert!(store.official_image(&graph, true).is_some());
        store.set_max_width(400.);
        assert!(store.official_image(&graph, false).is_none());
    }
}
