//! Windows spelling COM objects live exclusively on the checker thread.
use crate::app::spelling::{Issue, Request};
use std::{collections::HashMap, sync::Arc};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::S_OK,
        Globalization::{
            ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory, CORRECTIVE_ACTION_DELETE,
            CORRECTIVE_ACTION_GET_SUGGESTIONS, CORRECTIVE_ACTION_REPLACE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
    },
};

mod languages;
use languages::{scripts, Dictionary};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful initialization on this thread.
        unsafe { CoUninitialize() }
    }
}

pub(super) struct Provider {
    active: Option<u16>,
    dictionaries: Vec<Dictionary>,
    factory: ISpellCheckerFactory,
    // Release every COM object before uninitializing the apartment.
    _apartment: Apartment,
}

impl Provider {
    pub(super) fn new() -> Option<Self> {
        // SAFETY: this is the worker's own MTA. No interfaces cross threads.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let apartment = Apartment;
            let factory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            Some(Self {
                factory,
                active: None,
                dictionaries: Vec::new(),
                _apartment: apartment,
            })
        }
    }

    pub(super) fn check(
        &mut self,
        language: u16,
        request: &Request,
        current: impl Fn() -> bool,
    ) -> Vec<Issue> {
        if self.active != Some(language) {
            self.dictionaries = Dictionary::installed(&self.factory, language);
            self.active = Some(language);
        }
        if !current() {
            return vec![];
        }
        let (text, boundaries) = encode(&request.text);
        let mut names = [0u16; 1024];
        let input = scripts(&text[..text.len() - 1], &mut names);
        let mut checked = Vec::new();
        for dict in &mut self.dictionaries {
            if !current() {
                return vec![];
            }
            let Some(service) = dict.service(&self.factory, input) else {
                continue;
            };
            if let Some(errors) = scan(service, &text, &current) {
                checked.push((&*dict, errors));
            } else {
                // The out-of-process provider may have restarted.
                self.active = None;
            }
        }
        let mut issues = Vec::new();
        for (which, (dict, errors)) in checked.iter().enumerate() {
            for (span, action) in errors {
                if !current() {
                    return vec![];
                }
                let word = &text[span.clone()];
                let mut buf = [0u16; 96];
                let written = scripts(word, &mut buf);
                // If two languages share a script, accept a word that
                // either recognizes. Give priority to the input language's
                // corrections and only request suggestions for real misses.
                if !dict.accepts(written)
                    || checked[..which].iter().any(|(d, _)| d.accepts(written))
                    || checked[which + 1..]
                        .iter()
                        .any(|(d, other)| d.accepts(written) && !other.contains_key(span))
                {
                    continue;
                }
                let bytes = boundaries[span.start]..boundaries[span.end];
                let Some(mut issue) = request.issue(bytes, Arc::<[String]>::default()) else {
                    continue;
                };
                match action {
                    Action::Fix(s) => issue.choices = Arc::from([s.clone()]),
                    Action::Suggest => issue.dictionary = Some(dict.tag.clone()),
                }
                issues.push(issue);
            }
        }
        issues.sort_unstable_by_key(|i| i.source.start);
        issues
    }

    /// Suggestions can take tens of milliseconds per word. Resolve only
    /// the word the user actually requested, on this same COM thread.
    pub(super) fn suggest(&self, tag: &str, word: &str) -> Arc<[String]> {
        let service = self
            .dictionaries
            .iter()
            .find(|d| d.tag.as_ref() == tag)
            .and_then(Dictionary::checker)
            .cloned()
            .or_else(|| {
                // Another window may have changed the preferred dialect.
                let name = crate::win32::wide(tag);
                // SAFETY: the language name has a trailing nul and is live.
                unsafe { self.factory.CreateSpellChecker(PCWSTR(name.as_ptr())).ok() }
            });
        service.map_or_else(Arc::default, |s| suggestions(&s, word))
    }
}

fn owned(ptr: PWSTR) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: called for one task-allocated string returned by Next or
    // Replacement. Release it even if the text is malformed UTF-16.
    unsafe {
        let value = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        value.filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
    }
}

fn suggestions(service: &ISpellChecker, word: &str) -> Arc<[String]> {
    let input = crate::win32::wide(word);
    let mut list = [PWSTR::null(); 5];
    // SAFETY: the input lives through Suggest. The enumerator receives
    // exactly five output slots and a fetched count for partial results.
    unsafe {
        if let Ok(items) = service.Suggest(PCWSTR(input.as_ptr())) {
            let mut fetched = 0;
            let _ = items.Next(&mut list, Some(&mut fetched));
        }
    }
    let mut choices = Vec::new();
    for s in list.into_iter().filter_map(owned) {
        if s != word && !choices.contains(&s) {
            choices.push(s);
        }
    }
    choices.into()
}

// Store the UTF-8 boundary of each UTF-16 position. A low surrogate is
// deliberately not a legal edit boundary, even when a provider returns it.
fn encode(text: &str) -> (Vec<u16>, Vec<usize>) {
    let mut wide = Vec::with_capacity(text.len() + 1);
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (byte, ch) in text.char_indices() {
        offsets.push(byte);
        if ch.len_utf16() == 2 {
            offsets.push(usize::MAX);
        }
        wide.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
    }
    wide.push(0);
    offsets.push(text.len());
    (wide, offsets)
}

enum Action {
    Fix(String),
    Suggest,
}

fn scan(
    service: &ISpellChecker,
    text: &[u16],
    current: &impl Fn() -> bool,
) -> Option<HashMap<std::ops::Range<usize>, Action>> {
    let mut errors = HashMap::new();
    // SAFETY: all interfaces live on this thread. The input lasts through
    // enumeration, with one trailing nul. Check each returned UTF-16 range.
    unsafe {
        let items = service.Check(PCWSTR(text.as_ptr())).ok()?;
        while current() {
            let mut error = None;
            let status = items.Next(&mut error);
            status.ok().ok()?;
            if status != S_OK {
                break;
            }
            let error = error?;
            let first = error.StartIndex().ok()? as usize;
            let last = first.checked_add(error.Length().ok()? as usize)?;
            if first >= last || last >= text.len() {
                continue;
            }
            let action = match error.CorrectiveAction().ok()? {
                CORRECTIVE_ACTION_REPLACE => error
                    .Replacement()
                    .ok()
                    .and_then(owned)
                    .map_or(Action::Suggest, Action::Fix),
                CORRECTIVE_ACTION_GET_SUGGESTIONS => Action::Suggest,
                CORRECTIVE_ACTION_DELETE => Action::Fix(String::new()),
                _ => continue,
            };
            errors.insert(first..last, action);
        }
    }
    Some(errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, TabbedMetrics};
    use kern_view::MockMetrics;

    #[test]
    #[ignore = "release timings with installed Windows spelling dictionaries"]
    fn viewport_check_timing() {
        use std::hint::black_box;
        use std::time::Instant;

        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test-fixtures/native-editor-benchmark.md");
        let source = std::fs::read_to_string(fixture).unwrap();
        let input = [source.as_str(); 10].join("\n");
        let mut provider = Provider::new().unwrap();
        println!("case,round,bytes,visible,issues,key_us,request_us,dictionary_ms");
        for (label, text) in [
            ("document", input),
            (
                "repeated",
                "A **speling** in a paragraph with langauge, 한국어 and 😀.\n\n".repeat(500),
            ),
            (
                "distinct",
                (0..500)
                    .map(|i| {
                        format!(
                            "practicle{}{} ",
                            (b'a' + (i / 26) as u8) as char,
                            (b'a' + (i % 26) as u8) as char
                        )
                    })
                    .collect(),
            ),
        ] {
            let app = App::from_text(
                TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
                &text,
                1100.,
                780.,
            )
            .with_desktop();
            for round in 0..=5 {
                let timer = Instant::now();
                for _ in 0..1000 {
                    black_box(app.spelling_key().unwrap());
                }
                let key = timer.elapsed().as_secs_f64() * 1000.;
                let timer = Instant::now();
                for _ in 0..100 {
                    black_box(app.spelling_request().unwrap());
                }
                let request = timer.elapsed().as_secs_f64() * 10000.;
                let page = app.spelling_request().unwrap();
                let timer = Instant::now();
                let issues = provider.check(0x0409, &page, || true);
                let elapsed = timer.elapsed().as_secs_f64() * 1000.;
                println!(
                    "{label},{round},{},{},{},{key:.3},{request:.3},{elapsed:.3}",
                    text.len(),
                    page.text.len(),
                    issues.len()
                );
            }
        }
    }

    #[test]
    fn utf16_offsets_never_split_a_surrogate_or_utf8_scalar() {
        let (wide, offsets) = encode("A😀한");
        assert_eq!(wide, "A😀한\0".encode_utf16().collect::<Vec<_>>());
        assert_eq!(offsets, [0, 1, usize::MAX, 5, 8]);
    }

    #[test]
    fn installed_english_provider_checks_a_visible_unicode_fragment() {
        let mut provider = Provider::new().expect("Windows spelling provider factory");
        let english = windows::core::w!("en-US");
        let korean = windows::core::w!("ko-KR");
        eprintln!(
            "Korean spelling available {}",
            unsafe { provider.factory.IsSupported(korean) }
                .unwrap()
                .as_bool()
        );
        let fallback = provider.check(
            0x0412,
            &App::from_text(
                TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
                "Speling 한글 langauge",
                400.,
                400.,
            )
            .with_desktop()
            .spelling_request()
            .unwrap(),
            || true,
        );
        eprintln!("Korean input test {fallback:?}");
        if !unsafe { provider.factory.IsSupported(korean) }
            .unwrap()
            .as_bool()
        {
            assert!(
                fallback.iter().all(|i| i.word != "한글"),
                "An English dictionary marked Korean"
            );
        }
        // SAFETY: literal null-terminated language tag, local COM apartment.
        if !unsafe { provider.factory.IsSupported(english) }
            .unwrap()
            .as_bool()
        {
            eprintln!("English spelling dictionary unavailable");
            return;
        }
        let raw = "😀 café 한글 **mispeling** and [speling](secretfolder.md) with langauge.";
        let app = App::from_text(
            TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            raw,
            700.,
            400.,
        )
        .with_desktop();
        let request = app.spelling_request().unwrap();
        let issues = provider.check(0x0409, &request, || true);
        eprintln!("Test spelling issues {issues:?}");
        assert!(issues.iter().any(|e| matches!(
            e.word.as_str(),
            "mispeling" | "speling" | "langauge"
        ) && (!e.choices.is_empty()
            || e.dictionary
                .as_ref()
                .is_some_and(|d| !provider.suggest(d, &e.word).is_empty()))));
        for e in issues {
            assert_eq!(raw.get(e.source).unwrap(), e.word);
        }
        assert!(provider.check(0x0409, &request, || false).is_empty());
    }
}
