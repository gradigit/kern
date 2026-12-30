//! Use the installed language list and the writing systems reported by
//! Windows. Skip an unsupported script instead of asking an unrelated
//! dictionary to mark every word in it.
use super::{owned, ISpellChecker, ISpellCheckerFactory, PCWSTR, PWSTR};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, GetStringScripts, GetUserDefaultLocaleName, LCIDToLocaleName, LOCALE_SSCRIPTS,
};

pub(super) struct Dictionary {
    pub(super) tag: std::sync::Arc<str>,
    scripts: Vec<u16>,
    service: Option<ISpellChecker>,
}

fn name(id: Option<u16>) -> Option<String> {
    let mut buf = [0u16; 85];
    // SAFETY: the slice supplies its own capacity. Success includes the nul.
    let n = unsafe {
        match id {
            Some(language) => LCIDToLocaleName(u32::from(language), Some(&mut buf), 0),
            None => GetUserDefaultLocaleName(&mut buf),
        }
    };
    (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

/// GetStringScripts and LOCALE_SSCRIPTS both use semicolon-terminated
/// four-letter ISO 15924 codes. Ignore punctuation and combining marks.
pub(super) fn scripts<'a>(text: &[u16], out: &'a mut [u16]) -> &'a [u16] {
    if text.is_empty() {
        return &[];
    }
    // SAFETY: input length is explicit. The returned length includes nul.
    let n = unsafe { GetStringScripts(0, PCWSTR(text.as_ptr()), text.len() as i32, Some(out)) };
    &out[..(n as usize).saturating_sub(1)]
}

fn has(list: &[u16], script: &[u16]) -> bool {
    list.chunks_exact(5).any(|s| s == script)
}

impl Dictionary {
    fn for_locale(tag: &str) -> Option<Self> {
        let name = crate::win32::wide(tag);
        let mut scripts = [0u16; 128];
        // SAFETY: locale name is nul-terminated and output is bounded.
        let n =
            unsafe { GetLocaleInfoEx(PCWSTR(name.as_ptr()), LOCALE_SSCRIPTS, Some(&mut scripts)) };
        (n > 1).then(|| Self {
            tag: tag.into(),
            scripts: scripts[..n as usize - 1].to_vec(),
            service: None,
        })
    }

    pub(super) fn installed(factory: &ISpellCheckerFactory, language: u16) -> Vec<Self> {
        let preferred = name(Some(language));
        let default = name(None);
        let mut names = Vec::new();
        // SAFETY: the enumerator and each returned task-allocated string
        // stay on this worker. Release even a partially filled final batch.
        unsafe {
            let Ok(items) = factory.SupportedLanguages() else {
                return vec![];
            };
            loop {
                let mut list = [PWSTR::null(); 16];
                let mut count = 0;
                let status = items.Next(&mut list, Some(&mut count));
                names.extend(list.into_iter().filter_map(owned));
                if status.is_err() || count < list.len() as u32 {
                    break;
                }
            }
        }
        names.sort_by_key(|tag| {
            if preferred.as_ref() == Some(tag) {
                0
            } else if default.as_ref() == Some(tag) {
                1
            } else {
                2
            }
        });
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for tag in names {
            let Some(dictionary) = Self::for_locale(&tag) else {
                continue;
            };
            // Windows may expose many regional aliases for one language.
            // Prefer the input locale, then the user's default dialect.
            let primary = tag.split('-').next().unwrap_or(&tag).to_ascii_lowercase();
            if seen.insert((primary, dictionary.scripts.clone())) {
                result.push(dictionary);
            }
        }
        result
    }

    pub(super) fn service(
        &mut self,
        factory: &ISpellCheckerFactory,
        scripts: &[u16],
    ) -> Option<&ISpellChecker> {
        if !scripts.chunks_exact(5).any(|s| has(&self.scripts, s)) {
            return None;
        }
        if self.service.is_none() {
            // SAFETY: locale is a live nul-terminated tag from this factory.
            self.service = unsafe {
                factory.CreateSpellChecker(PCWSTR(crate::win32::wide(&self.tag).as_ptr()))
            }
            .ok();
        }
        self.service.as_ref()
    }

    pub(super) fn checker(&self) -> Option<&ISpellChecker> {
        self.service.as_ref()
    }

    pub(super) fn accepts(&self, scripts: &[u16]) -> bool {
        !scripts.is_empty() && scripts.chunks_exact(5).all(|s| has(&self.scripts, s))
    }
}

#[test]
fn windows_script_tables_match_the_writing_system_of_the_word() {
    // Windows exposes locale metadata even when that dictionary isn't
    // installed. This test needs no changes to the user's language list.
    for (tag, supported, other) in [
        ("en-US", "cafe\u{301} — déjà", "한글"),
        ("ko-KR", "한글", "שלום"),
        ("ja-JP", "かな カナ 東京", "العربية"),
        ("zh-CN", "中文", "English"),
        ("ar-SA", "العربية", "日本語"),
        ("he-IL", "שלום", "안녕"),
        ("th-TH", "ภาษาไทย", "Эхо"),
        ("uk-UA", "Київ", "かな"),
    ] {
        let dictionary = Dictionary::for_locale(tag).unwrap();
        for (input, expected) in [(supported, true), (other, false), ("2026 — 🙂", false)] {
            let mut buf = [0; 64];
            let utf16: Vec<u16> = input.encode_utf16().collect();
            let word = scripts(&utf16, &mut buf);
            assert_eq!(
                dictionary.accepts(word),
                expected,
                "{tag} {input} reports {:?}, word scripts {:?}",
                String::from_utf16_lossy(&dictionary.scripts),
                String::from_utf16_lossy(word)
            );
        }
    }
}
