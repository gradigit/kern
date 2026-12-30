//! A single-line literal cannot cross a visible line break. Reuse match
//! groups only when that is true at every split. Multi-line queries still
//! take the continuous scanner, including combining marks across chunks.
use super::{document, restore, FindQuery, Matches, Projection, Sections};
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

impl Projection {
    fn search(
        &self,
        query: &FindQuery,
        key: &Arc<str>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Arc<Matches>> {
        if let Some(last) = self.last_query.0.lock().unwrap().as_ref() {
            if last.key == *key {
                return Some(Arc::clone(&last.matches));
            }
        }
        let matches = document::scan(self.chunks(), query, usize::MAX, &mut *cancelled)?.0;
        let results = Arc::new(restore(
            self.parts.iter(),
            self.text.len(),
            query,
            matches,
            cancelled,
        )?);
        // Do not keep a second large partial-token array for pathological
        // cases such as millions of matches inside generated formula symbols.
        *self.last_query.0.lock().unwrap() =
            (results.heap_bytes() <= self.text.len() / 2).then(|| Hits {
                key: Arc::clone(key),
                matches: Arc::clone(&results),
            });
        Some(results)
    }
}

impl Sections {
    pub fn search(
        &self,
        query: &FindQuery,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Matches> {
        if self.pages.len() < 2
            || query.text.len() > 512
            || query.text.contains(['\n', '\r'])
            || self
                .pages
                .windows(2)
                .any(|p| !p[0].data.text.ends_with('\n') && !p[1].data.text.starts_with('\n'))
        {
            let matches = document::scan(self.chunks(), query, usize::MAX, &mut *cancelled)?.0;
            return restore(self.parts(), self.len, query, matches, cancelled);
        }

        let key: Arc<str> = query.text.as_str().into();
        let mut out = Matches::new(query.text.len());
        for s in &self.pages {
            if cancelled() {
                return None;
            }
            let hits = s.data.search(query, &key, cancelled)?;
            out.append(&hits, s.origin, s.source.start, s.offset);
        }
        Some(out)
    }
}
