//! A single-line literal cannot cross a visible line break. Reuse match
//! groups only when that is true at every split. Multi-line queries still
//! take the continuous scanner, including combining marks across chunks.
use super::{
    document, raw, restore, sections::Section, FindQuery, FindState, Matches, SearchDocument,
    TextBuffer,
};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct Hits {
    key: Arc<str>,
    matches: Arc<Matches>,
}

#[derive(Default, Debug)]
pub(super) struct LastQuery(Mutex<Option<Hits>>);

impl LastQuery {
    pub fn bytes(&self) -> usize {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |h| h.matches.heap_bytes())
    }
}

#[derive(Clone, Copy)]
enum Piece<'a> {
    Rendered(&'a Section),
    Raw(&'a TextBuffer, &'a raw::Page),
}

impl Piece<'_> {
    fn cache(&self) -> &LastQuery {
        match self {
            Self::Rendered(s) => &s.data.last_query,
            Self::Raw(_, p) => &p.last_query,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Rendered(s) => s.data.text.len(),
            Self::Raw(_, p) => p.range.len(),
        }
    }

    fn append(&self, out: &mut Matches, hits: &Matches) {
        match self {
            Self::Rendered(s) => out.append(hits, s.origin, s.source.start, s.offset),
            Self::Raw(_, p) => out.append(hits, 0, p.range.start, p.range.start),
        }
    }

    fn search(
        &self,
        query: &FindQuery,
        key: &Arc<str>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Arc<Matches>> {
        if let Some(last) = self.cache().0.lock().unwrap().as_ref() {
            if last.key == *key {
                return Some(Arc::clone(&last.matches));
            }
        }
        let results = Arc::new(match self {
            Self::Rendered(s) => {
                let data = &s.data;
                let hits = document::scan(data.chunks(), query, usize::MAX, &mut *cancelled)?.0;
                restore(data.parts.iter(), data.text.len(), query, hits, cancelled)?
            }
            Self::Raw(source, p) => {
                let chunks = source.chunks_in(p.range.clone())?;
                document::scan(chunks, query, usize::MAX, &mut *cancelled)?.0
            }
        });
        // Do not keep a second large partial-token array for pathological
        // cases such as millions of matches inside generated formula symbols.
        *self.cache().0.lock().unwrap() = (results.heap_bytes() <= self.len() / 2).then(|| Hits {
            key: Arc::clone(key),
            matches: Arc::clone(&results),
        });
        Some(results)
    }
}

impl SearchDocument {
    /// Search on the desktop worker. Parallelize only a large cold query.
    /// Navigation and short edits reuse the existing groups on this thread.
    pub fn search_background(
        &self,
        text: impl Into<String>,
        cancelled: impl Fn() -> bool + Sync,
    ) -> Option<FindState> {
        const PER_THREAD: usize = 1024 * 1024;
        let query = FindQuery::document(text);
        if self.source.len_bytes() < 2 * PER_THREAD || !self.independent(&query) {
            return self.search(query.text, cancelled);
        }
        let key: Arc<str> = query.text.as_str().into();
        let mut out = Matches::new(query.text.len());
        let mut rest = self.pieces();
        // Begin work immediately. Transient prefixes typed in quick
        // succession often become stale before this worker has scanned
        // even a millisecond of text. Avoid starting seven more threads
        // for a query that the next character is about to supersede.
        let started = std::time::Instant::now();
        for piece in rest.by_ref() {
            if cancelled() {
                return None;
            }
            let hits = piece.search(&query, &key, &mut &cancelled)?;
            piece.append(&mut out, &hits);
            if started.elapsed() >= std::time::Duration::from_micros(900) {
                break;
            }
        }
        let pieces: Vec<_> = rest.collect();
        let mut work = 0;
        for piece in &pieces {
            if cancelled() {
                return None;
            }
            if !piece
                .cache()
                .0
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|h| h.key == key)
            {
                work += piece.len();
                if work >= 8 * PER_THREAD {
                    break;
                }
            }
        }
        let mut results = pieces.iter();
        super::parallel::ordered(
            &pieces,
            (work / PER_THREAD).min(8),
            &cancelled,
            |batch| {
                batch
                    .iter()
                    .map(|p| {
                        if cancelled() {
                            return None;
                        }
                        p.search(&query, &key, &mut &cancelled)
                    })
                    .collect()
            },
            |hits| {
                results
                    .next()
                    .expect("one result per piece")
                    .append(&mut out, &hits)
            },
        )?;
        if cancelled() {
            return None;
        }
        Some(FindState {
            query,
            matches: out,
            active: None,
            truncated: false,
        })
    }

    fn independent(&self, query: &FindQuery) -> bool {
        if query.text.len() > 512 || query.text.contains(['\n', '\r']) {
            return false;
        }
        match &self.visible {
            Some(view) => {
                view.pages.len() > 1
                    && view
                        .pages
                        .windows(2)
                        .all(|p| p[0].data.text.ends_with('\n') || p[1].data.text.starts_with('\n'))
            }
            None => self.raw.0.len() > 1,
        }
    }

    fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        self.visible
            .iter()
            .flat_map(|s| &s.pages)
            .map(Piece::Rendered)
            .chain(self.raw.0.iter().map(|p| Piece::Raw(&self.source, p)))
    }

    pub(super) fn scan(
        &self,
        query: &FindQuery,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Matches> {
        if !self.independent(query) {
            if let Some(view) = &self.visible {
                let matches = document::scan(view.chunks(), query, usize::MAX, &mut *cancelled)?.0;
                return restore(view.parts(), view.len, query, matches, cancelled);
            }
            return Some(document::scan(self.source.chunks(), query, usize::MAX, cancelled)?.0);
        }

        let key: Arc<str> = query.text.as_str().into();
        let mut out = Matches::new(query.text.len());
        for piece in self.pieces() {
            if cancelled() {
                return None;
            }
            let hits = piece.search(query, &key, cancelled)?;
            piece.append(&mut out, &hits);
        }
        Some(out)
    }
}
