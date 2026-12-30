//! Exact comparison with the last saved document. Each edit preserves
//! a prefix and a suffix. Their intersection across edits bounds the
//! only bytes we need to compare when the lengths match again.
use super::{BlockIndex, TextBuffer};

#[derive(Debug)]
pub(super) struct SavePoint {
    text: TextBuffer,
    revision: Option<u64>,
    prefix: usize,
    suffix: usize,
}

impl SavePoint {
    pub fn clean(index: &BlockIndex) -> Self {
        let text = index.text_buffer();
        Self {
            text: text.clone(),
            revision: Some(index.revision()),
            prefix: text.len_bytes(),
            suffix: text.len_bytes(),
        }
    }

    pub fn text(&self) -> &TextBuffer {
        &self.text
    }

    /// A write may have completed on an earlier version of this file.
    pub fn saved(text: TextBuffer) -> Self {
        Self {
            text,
            revision: None,
            prefix: 0,
            suffix: 0,
        }
    }

    /// An embedding host may change or replace the editor directly.
    pub fn forget_edits(&mut self) {
        self.revision = None;
    }

    pub fn differs(&mut self, index: &BlockIndex) -> bool {
        let current = index.text_buffer();
        let len = current.len_bytes();
        let single = self.revision.and_then(|n| n.checked_add(1)) == Some(index.revision());
        if let Some(edit) = index.last_edit().filter(|_| single) {
            self.prefix = self.prefix.min(edit.byte_range.start);
            self.suffix = self
                .suffix
                .min(len - (edit.byte_range.start + edit.inserted.len()));
        } else {
            self.prefix = 0;
            self.suffix = 0;
        }
        self.revision = Some(index.revision());
        if len != self.text.len_bytes() {
            return true;
        }
        let same = if self.prefix == 0 && self.suffix == 0 {
            current.eq_buffer(&self.text)
        } else {
            let end = len - self.suffix;
            self.prefix == end || current.eq_span(&self.text, self.prefix..end)
        };
        if same {
            self.prefix = len;
            self.suffix = len;
        }
        !same
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::rng::SplitMix64;

    #[test]
    fn only_changed_bytes_can_differ_even_when_the_lengths_match() {
        let text = format!("{}한글{}", "prefix ".repeat(2000), " tail".repeat(2000));
        let mut index = BlockIndex::source(&text);
        let mut mark = SavePoint::clean(&index);
        let at = text.find('한').unwrap();
        index.apply_edit(at..at + 1, "문");
        assert!(mark.differs(&index));
        assert_eq!(mark.prefix, at);
        assert_eq!(mark.suffix, text.len() - at - 3);
        index.apply_edit(at + 1..at + 2, "장");
        assert!(mark.differs(&index));
        assert_eq!(mark.suffix, text.len() - at - 6);
        index.apply_edit(at..at + 2, "한글");
        assert!(!mark.differs(&index));
        assert_eq!(mark.prefix, text.len());
        index.apply_edit(0..1, "Q");
        index.apply_edit(at..at, "");
        assert!(
            mark.differs(&index),
            "missed revisions must compare the full text"
        );
        index.apply_edit(0..1, "p");
        assert!(!mark.differs(&index));
    }

    #[test]
    fn a_late_write_and_a_replaced_editor_cannot_use_previous_bounds() {
        let mut index = BlockIndex::source("abc");
        index.apply_edit(0..1, "z");
        let sent = index.text_buffer().clone();
        index.apply_edit(2..3, "d");
        let mut mark = SavePoint::saved(sent);
        assert!(mark.differs(&index));
        index.apply_edit(2..3, "c");
        assert!(!mark.differs(&index));
        mark.forget_edits();
        let mut other = BlockIndex::source("bad");
        other.apply_edit(0..1, "q");
        other.apply_edit(0..1, "r");
        other.apply_edit(0..1, "s");
        other.apply_edit(0..1, "z");
        assert!(mark.differs(&other));
    }

    #[test]
    fn incremental_dirty_matches_full_bytes_with_edits_skips_and_in_flight_saves() {
        let mut rng = SplitMix64::new(0x5741_5645);
        let values = [
            "", "a", "b", "\n", "\u{301}", "😀", "이", "zz", "\r\n", "👋🏿",
        ];
        let mut index = BlockIndex::source(&"안녕 xy\n".repeat(300));
        let mut mark = SavePoint::clean(&index);
        let mut pending = None;
        for i in 0..1400 {
            if i % 13 == 0 {
                mark = SavePoint::clean(&index);
            }
            if i % 17 == 0 {
                pending = Some(index.text_buffer().clone());
            }
            if i % 19 == 0 {
                if let Some(sent) = pending.take() {
                    mark = SavePoint::saved(sent);
                }
            }
            if i % 37 == 0 {
                mark.forget_edits();
            }
            let pos = rng.below(index.text_buffer().len_chars() + 1);
            let end = (pos + rng.below(4)).min(index.text_buffer().len_chars());
            let old = index.text_buffer().slice(pos..end);
            let value = values[rng.below(values.len())];
            index.apply_edit(pos..end, value);
            if i % 11 == 0 {
                continue;
            }
            assert_eq!(
                mark.differs(&index),
                index.text_buffer().to_string() != mark.text().to_string(),
                "edit {i}"
            );
            if i % 3 != 0 {
                index.apply_edit(pos..pos + value.chars().count(), &old);
                assert_eq!(
                    mark.differs(&index),
                    index.text_buffer().to_string() != mark.text().to_string(),
                    "undo {i}"
                );
            }
        }
    }
}
