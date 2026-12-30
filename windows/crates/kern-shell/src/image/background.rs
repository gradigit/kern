//! Image IO, version checks and decoding never hold an editor or a window
//! reference. Each document owns a receiver. Resetting it before a directory
//! change or a permission change makes every earlier result ineligible.

use super::*;
use std::collections::HashSet;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

type Wake = Arc<dyn Fn() + Send + Sync>;

// Bound both request metadata and completed pixels awaiting a paint.
const PENDING: usize = 48;
const RECHECK: Duration = Duration::from_millis(900);

pub(super) struct Queue {
    wake: Wake,
    session: Arc<()>,
    pending: HashSet<CacheKey>,
    pub(super) checked: HashMap<String, (Option<CacheKey>, Instant)>,
    send: mpsc::SyncSender<Reply>,
    receive: mpsc::Receiver<Reply>,
    deferred: bool,
}

impl Queue {
    fn new(wake: Wake) -> Self {
        let (send, receive) = mpsc::sync_channel(2);
        Self {
            wake,
            session: Arc::new(()),
            pending: HashSet::new(),
            checked: HashMap::new(),
            send,
            receive,
            deferred: false,
        }
    }
}

enum Work {
    File {
        location: LocalImage,
        previous: Option<Option<CacheKey>>,
        target: Target,
    },
    Web(Target),
    Diagram(Arc<official::Renderer>),
}

struct Job {
    key: CacheKey,
    work: Work,
    active: std::sync::Weak<()>,
    send: mpsc::SyncSender<Reply>,
    wake: Wake,
}

enum Change {
    Same,
    Loaded(Option<DecodedImage>),
}

struct Reply {
    key: CacheKey,
    version: Option<CacheKey>,
    change: Change,
}

impl Job {
    fn run(self) {
        let active = || self.active.strong_count() != 0;
        if !active() {
            return;
        }
        let (version, change) = match self.work {
            Work::File {
                location,
                previous,
                target,
            } => match location.open() {
                Ok((key, file)) => {
                    if previous.as_ref().and_then(Option::as_ref) == Some(&key) {
                        (Some(key), Change::Same)
                    } else {
                        (
                            Some(key),
                            Change::Loaded(file.decode(&location.path, target).ok()),
                        )
                    }
                }
                Err(_) if previous == Some(None) => (None, Change::Same),
                Err(_) => (None, Change::Loaded(None)),
            },
            Work::Web(target) => {
                let CacheKey::Destination(name) = &self.key else {
                    return;
                };
                #[cfg(windows)]
                let pixels = http::fetch(name.trim(), active)
                    .and_then(|bytes| decode_bytes(Path::new(name), &bytes, target).ok());
                #[cfg(not(windows))]
                let pixels = {
                    let _ = (name, target);
                    None
                };
                (None, Change::Loaded(pixels))
            }
            Work::Diagram(renderer) => {
                let CacheKey::Diagram(body) = &self.key else {
                    return;
                };
                (None, Change::Loaded(renderer.render(body, &active)))
            }
        };
        let reply = Reply {
            key: self.key,
            version,
            change,
        };
        if active() && self.send.send(reply).is_ok() {
            (self.wake)();
        }
    }
}

// The UI thread owns the senders. Its exit closes the queues. Local disks
// never wait for a web timeout. All tabs share these workers.
thread_local! {
    static FILES: mpsc::Sender<Job> = workers("kern-image", 1);
    static WEB: mpsc::Sender<Job> = workers("kern-web-image", 2);
    static DIAGRAMS: mpsc::Sender<Job> = workers("kern-mermaid", 1);
}

fn workers(name: &str, count: usize) -> mpsc::Sender<Job> {
    let (send, receive) = mpsc::channel::<Job>();
    let receive = Arc::new(Mutex::new(receive));
    for _ in 0..count {
        let receive = Arc::clone(&receive);
        let _ = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || loop {
                let job = receive.lock().expect("image queue").recv();
                let Ok(job) = job else { return };
                job.run();
            });
    }
    send
}

pub(super) fn web(name: &str) -> bool {
    name.trim()
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

impl Queue {
    fn submit(&mut self, key: CacheKey, work: Work) -> bool {
        if self.pending.contains(&key) {
            return false;
        }
        if self.pending.len() >= PENDING {
            self.deferred = true;
            return false;
        }
        let lane = match work {
            Work::File { .. } => &FILES,
            Work::Web(_) => &WEB,
            Work::Diagram(_) => &DIAGRAMS,
        };
        let job = Job {
            key: key.clone(),
            work,
            active: Arc::downgrade(&self.session),
            send: self.send.clone(),
            wake: Arc::clone(&self.wake),
        };
        lane.with(|sender| sender.send(job).is_ok()) && self.pending.insert(key)
    }
}

impl StoreInner {
    // A retired session can no longer deliver its replies. Keep the local
    // file version checks for unaffected entries.
    pub(super) fn invalidate(&mut self, drop_key: impl Fn(&CacheKey) -> bool) {
        if let Some(queue) = &mut self.background {
            let mut replacement = Queue::new(Arc::clone(&queue.wake));
            replacement.checked = std::mem::take(&mut queue.checked);
            *queue = replacement;
            self.order.retain(|key| !drop_key(key));
            self.cache.retain(|key, _| !drop_key(key));
            self.cache_bytes = self.cache.values().flatten().map(|i| i.byte_len()).sum();
        }
    }

    pub(super) fn reset_background(&mut self) {
        self.layout_snapshot.clear();
        if let Some(queue) = &mut self.background {
            *queue = Queue::new(Arc::clone(&queue.wake));
            self.cache.clear();
            self.order.clear();
            self.cache_bytes = 0;
        }
    }
}

impl ImageStore {
    /// A store whose first visible paint queues the decode. The host's wake
    /// callback only posts a signal and never receives a raw image pointer.
    pub fn background(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let store = Self::new();
        store.inner.borrow_mut().background = Some(Queue::new(Arc::new(wake)));
        store
    }

    /// Only the background store can load HTTPS destinations. Purge all
    /// web pixels and invalidate outstanding jobs before returning on opt-out.
    pub(crate) fn set_remote_loading(&self, enabled: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.remote == enabled {
            return;
        }
        inner.remote = enabled;
        inner.invalidate(|key| matches!(key, CacheKey::Destination(name) if web(name)));
    }

    pub(crate) fn official_image(
        &self,
        diagram: &kern_core::mermaid::Diagram,
        paint: bool,
    ) -> Option<Rc<DecodedImage>> {
        let mut inner = self.inner.borrow_mut();
        let renderer = inner.diagrams.renderer.as_ref()?.clone();
        if diagram.source.is_empty() {
            return None;
        }
        let key = CacheKey::Diagram(diagram.source.clone());
        if let Some(hit) = inner.cache.get(&key).cloned() {
            if paint {
                inner.stats.hits += 1;
                touch(&mut inner, &key);
            }
            return hit;
        }
        if paint
            && inner
                .background
                .as_mut()?
                .submit(key, Work::Diagram(renderer))
        {
            inner.stats.misses += 1;
        }
        None
    }

    pub(super) fn lookup_cached(&self, name: &str) -> ImageLookup {
        let inner = self.inner.borrow();
        let key = CacheKey::Destination(name.to_owned());
        if let Some(Some(image)) = inner.cache.get(&key) {
            return ImageLookup::ready(image.path.clone(), Rc::clone(image));
        }
        ImageLookup::default()
    }

    /// Called by paint for visible widgets only. Filesystem and web requests
    /// for the same destination are coalesced until their reply is processed.
    pub(super) fn request(&self, name: &str) -> Option<(PathBuf, Rc<DecodedImage>)> {
        let mut inner = self.inner.borrow_mut();
        let remote = web(name);
        if remote && !inner.remote {
            return None;
        }
        let key = CacheKey::Destination(name.to_owned());
        let hit = inner.cache.get(&key);
        let cached = hit.is_some();
        let ready = hit
            .and_then(Option::as_ref)
            .map(|image| (image.path.clone(), Rc::clone(image)));
        if cached {
            inner.stats.hits += 1;
            touch(&mut inner, &key);
            if remote {
                return ready;
            }
        }
        let dpi = inner.dpi;
        let StoreInner {
            background,
            document_dir,
            ..
        } = &mut *inner;
        let Some(queue) = background else {
            return ready;
        };
        if queue.pending.contains(&key) {
            return ready;
        }
        let previous = if let Some((key, at)) = queue.checked.get(name).filter(|_| cached) {
            if at.elapsed() < RECHECK {
                return ready;
            }
            Some(key.clone())
        } else {
            None
        };
        let target = Target::attachment(dpi.max(192), remote);
        let work = if remote {
            Work::Web(target)
        } else if let Ok(location) = LocalImage::resolve(document_dir.as_deref(), name) {
            Work::File {
                location,
                previous,
                target,
            }
        } else {
            return ready;
        };
        if queue.submit(key, work) && !cached {
            inner.stats.misses += 1;
        }
        ready
    }

    /// Drain ready results in one UI turn. Even if the document changed
    /// while loading, reflow finds the current occurrences by destination.
    pub(crate) fn take_changes(&self) -> (Changes, bool) {
        let mut inner = self.inner.borrow_mut();
        let mut changed = Changes::default();
        let mut retry = false;
        while let Some(queue) = &mut inner.background {
            let Ok(Reply {
                key,
                version,
                change,
            }) = queue.receive.try_recv()
            else {
                break;
            };
            queue.pending.remove(&key);
            retry |= std::mem::take(&mut queue.deferred);
            if let CacheKey::Destination(name) = &key {
                if !web(name) {
                    queue
                        .checked
                        .insert(name.clone(), (version, Instant::now()));
                }
            }
            let Change::Loaded(pixels) = change else {
                continue;
            };
            if pixels.is_some() {
                inner.stats.decodes += 1;
            } else {
                inner.stats.failures += 1;
            }
            if pixels.is_some() || matches!(inner.cache.get(&key), Some(Some(_))) {
                match &key {
                    CacheKey::Destination(name) => {
                        changed.images.insert(name.clone());
                    }
                    CacheKey::Diagram(body) => {
                        changed.diagrams.insert(body.clone());
                    }
                    CacheKey::File { .. } => {}
                }
            }
            insert(&mut inner, key, pixels.map(Rc::new));
        }
        (changed, retry)
    }
}

#[derive(Default)]
pub(crate) struct Changes {
    images: HashSet<String>,
    diagrams: HashSet<Arc<str>>,
}

impl Changes {
    pub(crate) fn is_empty(&self) -> bool {
        self.images.is_empty() && self.diagrams.is_empty()
    }
    pub(crate) fn affects(&self, widget: &WidgetKind) -> bool {
        match widget {
            WidgetKind::Image { destination, .. } => self.images.contains(destination),
            WidgetKind::Mermaid { diagram } => self.diagrams.contains(&diagram.source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_out_forgets_web_pixels_and_retires_already_completed_responses() {
        let name = "  HtTpS://example.invalid/test.png  ";
        assert!(web(name));
        for other in [
            "http://example.invalid/",
            "ftp://example.invalid/",
            "https%3A//example.invalid/",
            "https:photo",
        ] {
            assert!(!web(other));
        }
        let store = ImageStore::background(|| {});
        assert!(store.request(name).is_none());
        assert_eq!(store.stats().misses, 0);
        let response = || Reply {
            key: CacheKey::Destination(name.to_owned()),
            version: None,
            change: Change::Loaded(Some(DecodedImage {
                path: PathBuf::from(name),
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 255],
            })),
        };
        store.set_remote_loading(true);
        let send = store
            .inner
            .borrow()
            .background
            .as_ref()
            .unwrap()
            .send
            .clone();
        send.send(response()).unwrap();
        assert!(!store.take_changes().0.is_empty());
        assert!(store.request(name).is_some());
        assert!(store.cache_bytes() > 0);
        send.send(response()).unwrap();
        store.set_remote_loading(false);
        assert!(store.request(name).is_none());
        assert_eq!(store.cache_bytes(), 0);
        assert!(store.take_changes().0.is_empty());
        assert!(send.send(response()).is_err());
        store.set_remote_loading(true);
        assert!(store.lookup_cached(name).image.is_none());
        assert_eq!(store.stats().misses, 0);
    }
}
