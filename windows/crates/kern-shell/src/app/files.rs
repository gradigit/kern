//! File monitoring and optional autosave. The worker owns immutable snapshots,
//! never a view, window handle, or mutable editor state. The editor can revoke
//! a staged write until the worker begins the actual replacement.
use super::*;
use crate::file::{file_matches, prepare_write};
use std::io;
use std::sync::{
    mpsc::{self, Receiver, Sender, TryRecvError},
    Arc, Mutex,
};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl Stamp {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        Self::from_metadata(&path.metadata()?)
    }

    pub(super) fn from_metadata(info: &std::fs::Metadata) -> io::Result<Self> {
        if !info.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        Ok(Self {
            size: info.len(),
            modified: info.modified()?,
            created: info.created().ok(),
        })
    }
}

/// At most one save is authorized per document. The worker never holds
/// this lock while scanning or flushing file contents. An edit either revokes
/// the operation before replacement or sees exactly the committed save point.
enum Disposition {
    Authorized,
    Revoked,
    Installed(TextBuffer),
    Recovery(String),
}

type Permission = Arc<Mutex<Disposition>>;

struct AutoSave {
    text: TextBuffer,
    permission: Permission,
}

pub(super) fn matches_saved(
    path: &Path,
    saved: &TextBuffer,
    meta: &FileMeta,
    original: Option<&[u8]>,
) -> io::Result<bool> {
    if let Some(bytes) = original {
        return file_matches(path, bytes.len(), |file| file.matches(bytes));
    }
    // A committed save point is normalized and representable in its file
    // encoding. Size, including the BOM, comes from the rope's summary.
    file_matches(path, meta.encoded_len(saved), |file| {
        if !file.matches(meta.prefix())? {
            return Ok(false);
        }
        let direct = matches!(meta.encoding, Encoding::Utf8 | Encoding::Utf8Bom)
            && meta.line_ending == crate::encoding::LineEnding::Lf;
        let mut encoded = Vec::new();
        for chunk in saved.chunks() {
            let bytes = if direct {
                chunk.as_bytes()
            } else {
                encoded.clear();
                meta.append(&mut encoded, chunk);
                &encoded
            };
            if !file.matches(bytes)? {
                return Ok(false);
            }
        }
        Ok(true)
    })
}

struct Request {
    path: PathBuf,
    observed: Option<Stamp>,
    settling: Option<Stamp>,
    saved: TextBuffer,
    meta: FileMeta,
    original: Option<Arc<Vec<u8>>>,
    dirty: bool,
    save: Option<AutoSave>,
}

#[derive(Debug)]
enum Result {
    Idle,
    Missing,
    Again(Stamp),
    Same(Stamp),
    Changed(Stamp),
    Reload(Stamp, DecodedFile, Option<Vec<u8>>),
}

impl Request {
    fn matches_saved(&self) -> io::Result<bool> {
        matches_saved(
            &self.path,
            &self.saved,
            &self.meta,
            self.original.as_deref().map(Vec::as_slice),
        )
    }

    fn run(self, after_staging: impl FnOnce()) -> io::Result<Result> {
        let stamp = match Stamp::read(&self.path) {
            Ok(stamp) => stamp,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Result::Missing),
            Err(e) => return Err(e),
        };
        // Wait for two matching probes before reading an external writer's
        // output. This also coalesces delete/create and staged replacements.
        if self.observed != Some(stamp) {
            if self.settling != Some(stamp) {
                return Ok(Result::Again(stamp));
            }
            if self.matches_saved()? {
                return Ok(Result::Same(stamp));
            }
            if self.dirty || stamp.size > 128 * 1024 * 1024 {
                return Ok(Result::Changed(stamp));
            }
            let bytes = std::fs::read(&self.path)?;
            let after = Stamp::read(&self.path)?;
            if after != stamp || bytes.len() as u64 != stamp.size {
                return Ok(Result::Again(after));
            }
            let (decoded, original) = decode_file_owned(bytes);
            if decoded.repaired {
                return Ok(Result::Changed(stamp));
            }
            return Ok(Result::Reload(stamp, decoded, original));
        }
        let Some(save) = &self.save else {
            return Ok(Result::Idle);
        };
        if !matches!(*save.permission.lock().unwrap(), Disposition::Authorized) {
            return Ok(Result::Idle);
        }
        let (bytes, encoding) = encode_buffer(&save.text, &self.meta);
        if encoding != self.meta.encoding {
            return Ok(Result::Changed(stamp));
        }
        // Both staging and recovery reservation precede the final checks.
        // Drop the authorization guard before dropping the staging owner.
        let mut prepared = prepare_write(&self.path, &bytes)?;
        drop(bytes);
        after_staging();
        // Check exact bytes once, after encoding and synchronizing. A writer
        // can preserve both file length and the original timestamp.
        if !self.matches_saved()?
            || Stamp::read(&self.path)? != stamp
            || std::fs::canonicalize(&self.path)? != prepared.target()
        {
            return Ok(Result::Changed(stamp));
        }
        let mut disposition = save.permission.lock().unwrap();
        if matches!(*disposition, Disposition::Authorized) {
            // A recovery address belongs to the same handshake as a
            // committed save. The next edit or Close can arrive before
            // the worker has even sent its normal completion message.
            match prepared.install() {
                Ok(()) => *disposition = Disposition::Installed(save.text.clone()),
                Err(e) => {
                    let Some(message) = crate::file::recovery_message(&e) else {
                        return Err(e);
                    };
                    *disposition = Disposition::Recovery(message);
                }
            }
        }
        Ok(Result::Idle)
    }
}

struct Worker {
    request: Sender<Request>,
    reply: Receiver<io::Result<Result>>,
    running: bool,
    #[cfg(test)]
    wait_on_tick: bool,
}

impl Worker {
    fn new() -> io::Result<Self> {
        let (request, rx) = mpsc::channel::<Request>();
        let (tx, reply) = mpsc::channel();
        std::thread::Builder::new()
            .name("kern-file".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    if tx.send(request.run(|| {})).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            request,
            reply,
            running: false,
            #[cfg(test)]
            wait_on_tick: false,
        })
    }
}

#[derive(Default)]
pub(super) struct Tracking {
    worker: Option<Worker>,
    permission: Option<Permission>,
    recovery: Option<String>,
    pub(super) observed: Option<Stamp>,
    settling: Option<Stamp>,
    pub(super) last_revision: Option<u64>,
    pub(super) warning: Option<&'static str>,
}

impl Drop for Tracking {
    fn drop(&mut self) {
        self.revoke();
    }
}

impl Tracking {
    fn revoke(&mut self) -> Option<TextBuffer> {
        let permission = self.permission.take()?;
        let mut state = permission.lock().unwrap();
        match std::mem::replace(&mut *state, Disposition::Revoked) {
            Disposition::Installed(text) => Some(text),
            Disposition::Recovery(message) => {
                self.recovery = Some(message);
                self.observed = None;
                self.warning = Some(UNAVAILABLE);
                None
            }
            _ => None,
        }
    }

    /// Replacing the channel discards late results from previous documents
    /// and saves. Drop revokes any permission the old worker still holds.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    fn take_result(&mut self) -> io::Result<Option<Result>> {
        let Some(worker) = &mut self.worker else {
            return Ok(None);
        };
        if !worker.running {
            return Ok(None);
        }
        #[cfg(test)]
        if worker.wait_on_tick {
            worker.running = false;
            return worker
                .reply
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("file worker timed out")
                .map(Some);
        }
        match worker.reply.try_recv() {
            Ok(value) => {
                worker.running = false;
                value.map(Some)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                self.worker = None;
                Err(io::Error::other("file worker stopped"))
            }
        }
    }
}

const CONFLICT: &str = "File changed elsewhere. Ctrl+R to reload, Ctrl+Shift+S to save a copy.";
const MISSING: &str = "File removed. Save As to keep a copy.";
const UNAVAILABLE: &str = "Could not check or save this file. Use Save As to keep a copy.";
const MANUAL: &str = "Use Ctrl+S to confirm encoding changes.";

impl<M: TextMetrics + Clone> App<M> {
    /// Called before the next potentially mutating event, or when the
    /// worker reports completion. No partial save can update the UI.
    pub(super) fn finish_autosave(&mut self) -> bool {
        if let Some(text) = self.disk.revoke() {
            self.saved = super::save_point::SavePoint::saved(text);
            self.refresh_dirty();
            self.disk.observed = None;
            self.disk.warning = None;
            self.error = None;
            self.status_message = Some("Saved".into());
            true
        } else {
            false
        }
    }

    pub(super) fn report_recovery(&mut self, effects: &mut Vec<Effect>) {
        if let Some(message) = self.disk.recovery.take() {
            self.error = Some(message.clone());
            effects.push(Effect::ShowError(message));
            effects.push(Effect::Repaint);
        }
    }

    pub(super) fn file_tick(&mut self, effects: &mut Vec<Effect>) {
        if self.path.is_none()
            || self.pending_save.is_some()
            || self.prompt_generation.is_some()
            || self.modal_open()
            || (!self.dirty && self.find.is_some())
            || self.drag_anchor.is_some()
            || self.state.composition().is_some()
        {
            return;
        }
        let warning = self.disk.warning;
        if self.tick(effects).is_err() {
            self.disk.warning = Some(UNAVAILABLE);
            self.disk.observed = None;
        }
        self.report_recovery(effects);
        if self.disk.warning != warning {
            effects.push(Effect::Repaint);
        }
    }

    fn tick(&mut self, effects: &mut Vec<Effect>) -> io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let result = self.disk.take_result();
        if !matches!(result, Ok(None)) && self.finish_autosave() {
            effects.push(Effect::Repaint);
        }
        if let Some(result) = result? {
            self.disk.settling = None;
            match result {
                Result::Idle => {}
                Result::Missing => {
                    self.disk.warning = Some(MISSING);
                    self.disk.observed = None;
                }
                Result::Again(stamp) => self.disk.settling = Some(stamp),
                Result::Same(stamp) => {
                    self.disk.observed = Some(stamp);
                    self.disk.warning = None;
                }
                Result::Changed(stamp) => {
                    self.disk.warning = Some(CONFLICT);
                    self.disk.observed = Some(stamp);
                }
                Result::Reload(stamp, decoded, original) => {
                    if self.dirty {
                        self.disk.warning = Some(CONFLICT);
                        self.disk.observed = Some(stamp);
                    } else if self.find.is_none() && Stamp::read(&path)? == stamp {
                        self.reload_preserving_position(path, decoded, original);
                        self.disk.observed = Some(stamp);
                        self.status_message = Some("Reloaded changes from disk".into());
                        effects.push(Effect::Repaint);
                        return Ok(());
                    } else {
                        // Do not close a live search underneath the user.
                        self.disk.settling = Some(stamp);
                        return Ok(());
                    }
                }
            }
        }
        if self.disk.worker.as_ref().is_some_and(|w| w.running) {
            return Ok(());
        }
        let message = self.request(path);
        if self.disk.worker.is_none() {
            self.disk.worker = Some(Worker::new()?);
        }
        if let Some(worker) = &mut self.disk.worker {
            worker
                .request
                .send(message)
                .map_err(|_| io::Error::other("file worker closed"))?;
            worker.running = true;
        }
        Ok(())
    }

    fn request(&mut self, path: PathBuf) -> Request {
        let revision = self.state.index().revision();
        let stable = self.disk.last_revision.replace(revision) == Some(revision);
        if self.disk.warning == Some(MANUAL) && (!self.dirty || !self.config.autosave || !stable) {
            self.disk.warning = None;
        }
        let mut save = None;
        if stable
            && self.config.autosave
            && self.dirty
            && self.disk.warning.is_none()
            && self.disk.settling.is_none()
        {
            if self.original_bytes.is_some()
                || self.repaired
                || self.file_meta.encoding != self.effective_encoding()
            {
                self.disk.warning = Some(MANUAL);
            } else {
                let permission = Arc::new(Mutex::new(Disposition::Authorized));
                self.disk.permission = Some(permission.clone());
                save = Some(AutoSave {
                    text: self.state.index().text_buffer().clone(),
                    permission,
                });
            }
        }
        Request {
            path,
            observed: self.disk.observed,
            settling: self.disk.settling,
            saved: self.saved.text().clone(),
            meta: self.file_meta,
            original: self.original_bytes.clone(),
            dirty: self.dirty,
            save,
        }
    }

    fn reload_preserving_position(
        &mut self,
        path: PathBuf,
        decoded: DecodedFile,
        original: Option<Vec<u8>>,
    ) {
        let old = self.state.index().text_buffer().clone();
        let selection = self.state.selection();
        let top = self.state.scroll();
        self.open_decoded(path, decoded, original);
        let current = self.state.index().text_buffer();
        let restore = |mut caret: kern_view::Caret| {
            let pos = old.byte_to_char(caret.offset);
            let line = old.char_to_line(pos);
            let column = pos - old.line_to_char(line).unwrap_or(0);
            let range = current
                .line_range(line)
                .unwrap_or(current.len_chars()..current.len_chars());
            caret.offset = current.char_to_byte((range.start + column).min(range.end));
            caret
        };
        self.state
            .set_selection_ends(restore(selection.anchor), restore(selection.head));
        self.state.apply(Command::ScrollTo(top));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::{Caret, MockMetrics};
    use std::time::{Duration, Instant};
    type Editor = App<MockMetrics>;

    fn open(bytes: &[u8]) -> (Editor, PathBuf) {
        let path = crate::test_dirs::scratch_dir("watch").join("file.md");
        std::fs::write(&path, bytes).unwrap();
        (
            Editor::open(MockMetrics::monospace(), &path, 480., 250.).unwrap(),
            path,
        )
    }

    // Drive worker completion synchronously. No wall-clock intervals in
    // these tests, one simulated tick corresponds to one host timer.
    fn tick(app: &mut Editor) {
        if let Some(worker) = &mut app.disk.worker {
            worker.wait_on_tick = true;
        }
        app.handle(Event::FileTick);
        app.state().assert_invariants();
    }

    fn settle(app: &mut Editor) {
        for _ in 0..5 {
            tick(app);
        }
    }

    #[test]
    fn conflict_checks_compare_the_entire_encoded_snapshot_including_the_bom() {
        use crate::encoding::LineEnding;
        let path = crate::test_dirs::scratch_dir("watch").join("saved.md");
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Latin1,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let line = if encoding == Encoding::Latin1 {
                "ÄÉ across chunks\n\n"
            } else {
                "ÄÉ across chunks 한글 🙂\n\n"
            };
            let text = line.repeat(18_000);
            let saved = TextBuffer::from_text(&text);
            for line_ending in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
                let meta = FileMeta {
                    encoding,
                    line_ending,
                };
                let mut bytes = encode(&text, &meta);
                assert_eq!(bytes.len(), meta.encoded_len(&saved));
                let check = |bytes: &[u8], expected| {
                    std::fs::write(&path, bytes).unwrap();
                    assert_eq!(
                        matches_saved(&path, &saved, &meta, None).unwrap(),
                        expected,
                        "{meta:?}, len={}",
                        bytes.len()
                    );
                };
                check(&bytes, true);
                check(&bytes[..bytes.len() - 1], false);
                for at in [0, 262_143, bytes.len() / 2, bytes.len() - 1] {
                    bytes[at] ^= 1;
                    check(&bytes, false);
                    bytes[at] ^= 1;
                }
                bytes.push(0);
                check(&bytes, false);
            }
        }
    }

    #[test]
    fn stable_external_changes_reload_after_two_samples_and_restore_position() {
        let (mut app, path) = open("first\n한글 abc\nlast".as_bytes());
        app.state_mut().set_source_mode(true);
        let at = app.text().find("abc").unwrap();
        app.state_mut()
            .set_selection_ends(Caret::before(at + 3), Caret::before(at));
        std::fs::write(&path, "intermediate").unwrap();
        tick(&mut app);
        tick(&mut app);
        assert_eq!(app.text(), "first\n한글 abc\nlast");
        std::fs::write(&path, "first expanded\n한글 abcDEF\nlast").unwrap();
        settle(&mut app);
        assert_eq!(app.text(), "first expanded\n한글 abcDEF\nlast");
        assert_eq!(app.state().selected_source(), "abc");
        assert!(app.state().selection().head.offset < app.state().selection().anchor.offset);
        assert!(app.state().index().is_source());
        assert!(!app.is_dirty());
        assert!(app.disk.warning.is_none());
    }

    #[test]
    fn edits_made_while_a_reload_was_pending_survive() {
        let (mut app, path) = open(b"Start");
        std::fs::write(&path, "new on disk").unwrap();
        tick(&mut app);
        tick(&mut app);
        app.handle(Event::Text("local ".into()));
        app.config.autosave = true;
        settle(&mut app);
        assert_eq!(app.text(), "local Start");
        assert_eq!(std::fs::read(&path).unwrap(), b"new on disk");
        assert_eq!(app.disk.warning, Some(CONFLICT));
        assert!(app.is_dirty());
        assert!(app
            .handle(Event::Key(
                KeyEvent::new(Key::Char('r')).with(Modifiers::CTRL)
            ))
            .iter()
            .any(|e| matches!(e, Effect::ConfirmDiscard(_))));
    }

    #[test]
    fn a_recovery_path_reaches_the_user_once_even_if_the_next_event_closes_the_tab() {
        let message = "Recover your original from\nfolder/한글.md";
        for event in [Event::Close, Event::Text("more".into()), Event::FileTick] {
            let (mut app, _) = open(b"original");
            app.handle(Event::Text("edit ".into()));
            // Model a late failure right before the worker reply. A
            // foreground edit or Close must also see this result.
            app.disk.permission = Some(Arc::new(Mutex::new(Disposition::Recovery(message.into()))));
            if matches!(event, Event::FileTick) {
                let (request, _) = mpsc::channel();
                let (send, reply) = mpsc::channel();
                send.send(Ok(Result::Idle)).unwrap();
                app.disk.worker = Some(Worker {
                    request,
                    reply,
                    running: true,
                    wait_on_tick: true,
                });
            }
            let effects = app.handle(event);
            let reports = |v: &[Effect]| {
                v.iter()
                    .filter(|e| matches!(e,Effect::ShowError(s) if s==message))
                    .count()
            };
            assert_eq!(reports(&effects), 1);
            assert!(app.is_dirty());
            assert_eq!(app.error(), Some(message));
            assert_eq!(reports(&app.handle(Event::Text("!".into()))), 0);
        }
    }

    #[test]
    fn autosave_is_opt_in_preserves_encoding_and_does_not_discard_undo() {
        for bytes in [
            b"\xef\xbb\xbfFirst\r\nLast".as_slice(),
            b"First\r\nLast",
            b"\xff\xfeA\0B\0",
        ] {
            let (mut app, path) = open(bytes);
            app.handle(Event::Text("X".into()));
            settle(&mut app);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let effects = app.handle(Event::Key(
                KeyEvent::new(Key::Char('a')).with(Modifiers::CTRL_SHIFT),
            ));
            assert!(effects
                .iter()
                .any(|e| matches!(e, Effect::SaveConfig(c) if c.autosave)));
            tick(&mut app);
            assert!(app.is_dirty());
            settle(&mut app);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                encode(&app.text(), &app.file_meta())
            );
            assert!(!app.is_dirty());
            assert!(!app.save_conflicts_with(&path).unwrap());
            app.handle(Event::Key(
                KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
            ));
            assert!(app.is_dirty());
            settle(&mut app);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn stale_staged_autosaves_never_replace_live_edits_or_external_files() {
        for how in [
            "edit",
            "disable",
            "switch",
            "replace",
            "delete",
            "same metadata",
        ] {
            let (mut app, path) = open(b"disk");
            // A new file's creation timestamp can settle after the first
            // read on a redirected Windows drive. First confirm a stable
            // baseline. This test races the installation of a staged edit.
            settle(&mut app);
            assert_eq!(app.disk.observed, Some(Stamp::read(&path).unwrap()));
            assert!(app.disk.warning.is_none());
            app.config.autosave = true;
            app.handle(Event::Text("mine ".into()));
            tick(&mut app);
            // Drive this job directly so a real app event can interrupt
            // precisely between the flush and the final comparison.
            app.disk.worker = None;
            let stamp = app.disk.observed.unwrap();
            let request = app.request(path.clone());
            assert!(request.save.is_some());
            let mut staged = false;
            request
                .run(|| {
                    staged = true;
                    match how {
                        "edit" => {
                            app.handle(Event::Text("too ".into()));
                        }
                        "disable" => {
                            app.handle(Event::Key(
                                KeyEvent::new(Key::Char('a')).with(Modifiers::CTRL_SHIFT),
                            ));
                        }
                        "switch" => app.open_text(path.with_file_name("second.md"), "second"),
                        "replace" => std::fs::write(&path, "external").unwrap(),
                        "delete" => std::fs::remove_file(&path).unwrap(),
                        "same metadata" => {
                            std::fs::write(&path, "same").unwrap();
                            std::fs::File::options()
                                .write(true)
                                .open(&path)
                                .unwrap()
                                .set_modified(stamp.modified)
                                .unwrap();
                        }
                        _ => unreachable!(),
                    }
                })
                .unwrap();
            assert!(staged);
            assert!(!app.finish_autosave());
            if how == "delete" {
                assert!(!path.exists());
            } else {
                let expected = match how {
                    "replace" => "external",
                    "same metadata" => "same",
                    _ => "disk",
                };
                assert_eq!(std::fs::read_to_string(&path).unwrap(), expected, "{how}");
            }
            let until = Instant::now() + Duration::from_secs(5);
            while std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .flatten()
                .any(|f| f.file_name().to_string_lossy().starts_with(".kern-save-"))
            {
                assert!(Instant::now() < until, "staged file leaked for {how}");
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn typing_or_saving_just_after_install_sees_the_committed_revision() {
        let (mut app, path) = open(b"first");
        settle(&mut app);
        app.disk.worker = None;
        app.handle(Event::Text("new ".into()));
        app.config.autosave = true;
        app.disk.last_revision = Some(app.state.index().revision());
        app.request(path.clone()).run(|| {}).unwrap();
        // The timer has not delivered the reply. Input must still rebase
        // the dirty comparison and explicit save on the installed bytes.
        app.handle(Event::Text("extra ".into()));
        assert!(app.is_dirty());
        assert_eq!(app.saved.text().to_string(), "new first");
        assert_eq!(app.text(), "new extra first");
        assert!(!app.save_conflicts_with(&path).unwrap());
    }

    #[test]
    fn missing_and_lossy_inputs_never_auto_overwrite() {
        for bytes in [b"one\r\ntwo\nthree".as_slice(), b"\xff\xfeA", b"\xe9"] {
            let (mut app, path) = open(bytes);
            app.config.autosave = true;
            app.handle(Event::Text("한".into()));
            settle(&mut app);
            assert_eq!(app.disk.warning, Some(MANUAL));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            std::fs::remove_file(&path).unwrap();
            settle(&mut app);
            assert_eq!(app.disk.warning, Some(MISSING));
            assert!(!path.exists());
        }
    }
}
