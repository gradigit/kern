//! Link and local-image editing. A modal dialog runs its own Windows message
//! loop, so a response must still identify the same document and selection.
use super::*;
use kern_core::{parse_inline_tree_in_block, LinkTarget};

/// Immutable input to the link editor. The host can display it and send it
/// back with a change, without re-resolving a range after the dialog closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkDraft {
    generation: u64,
    revision: u64,
    selection: Selection,
    range: Range<usize>,
    existing: bool,
    image: bool,
    label: String,
    raw_label: String,
    address: String,
    title: Option<String>,
}

/// Result of an accepted link dialog. A cancellation sends no event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkChange {
    /// Keep the existing label, dropping the link or image wrapper.
    Remove,
    /// Insert or change one inline target.
    Set {
        /// Visible text or image description.
        label: String,
        /// Link target or local file path.
        address: String,
    },
}

impl LinkDraft {
    /// Visible text of a link, alternative text of an image, or selected text.
    pub fn label(&self) -> &str {
        &self.label
    }
    /// Resolved address. For references this is the shared definition's target.
    pub fn address(&self) -> &str {
        &self.address
    }
    /// Can this link be removed?
    pub fn existing(&self) -> bool {
        self.existing
    }
    /// Is this an image?
    pub fn image(&self) -> bool {
        self.image
    }

    fn markup(&self, change: LinkChange) -> Result<Option<String>, &'static str> {
        let LinkChange::Set { label, address } = change else {
            return Ok(self.existing.then(|| self.raw_label.clone()));
        };
        let address = address.trim();
        if !field(&label) || !field(address) || address.is_empty() {
            return Err("Enter a single-line address and label.");
        }
        if self.existing && label == self.label && address == self.address {
            // Even an explicit OK preserves references, escapes and titles.
            return Ok(None);
        }
        let fallback;
        let label = if label.is_empty() && !self.image {
            fallback = address.to_owned();
            &fallback
        } else {
            &label
        };
        let escaped = escape(label, r"\[]*_~`<>$");
        let body = if *label == self.label {
            &self.raw_label
        } else {
            &escaped
        };
        let prefix = if self.image { "!" } else { "" };
        let title = self
            .title
            .as_ref()
            .map_or_else(String::new, |s| format!(" \"{}\"", escape(s, "\\\"")));
        let target = if address
            .chars()
            .any(|c| c.is_whitespace() || "()<>".contains(c))
        {
            format!("<{}>", escape(address, r"\<>"))
        } else {
            escape(address, r"\")
        };
        // Preserve source formatting in an unchanged label, e.g. **Kern**.
        // If the selection contains syntax that would break a label, retry
        // with escaped plain text. Never apply a malformed, partial link.
        for candidate in [body, &escaped] {
            let text = format!("{prefix}[{candidate}]({target}{title})");
            let tree = parse_inline_tree_in_block(&text, 0);
            if tree
                .links
                .iter()
                .any(|link| link.range == (0..text.len()) && link_url(link) == address)
            {
                return Ok(Some(text));
            }
        }
        Err("This address cannot be represented in a Markdown link.")
    }
}

fn field(s: &str) -> bool {
    !s.contains(['\n', '\r', '\0'])
}

fn escape(text: &str, markers: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for (at, ch) in text.char_indices() {
        if markers.contains(ch) {
            result.push('\\');
        }
        // Keep ordinary query strings readable, but prevent an entity
        // supplied as literal text from being silently decoded.
        if ch == '&' && text.as_bytes()[at..][..text[at..].len().min(34)].contains(&b';') {
            result.push_str("&amp;");
        } else {
            result.push(ch);
        }
    }
    result
}

impl<M: TextMetrics + Clone> App<M> {
    pub(super) fn begin_link(&self, image: bool, effects: &mut Vec<Effect>) {
        if self.find_focused() || self.state.composition().is_some() {
            return;
        }
        let selection = self.state.selection();
        let range = selection.range();
        let mut draft = LinkDraft {
            generation: self.generation(),
            revision: self.state.index().revision(),
            selection,
            range: range.clone(),
            image,
            existing: false,
            label: String::new(),
            raw_label: String::new(),
            address: String::new(),
            title: None,
        };
        let buffer = self.state.index().text_buffer();
        let current = self
            .state
            .link_at(range.start)
            .filter(|link| range.end <= link.range.end);
        if let Some(link) = current {
            let is_image = link.label.start == link.range.start + 2;
            if !image || is_image {
                draft.existing = true;
                draft.image = is_image;
                draft.address = open_url_for(&link);
                draft.title = match link.target {
                    LinkTarget::Inline { title, .. } | LinkTarget::Reference { title, .. } => title,
                };
                draft.range = link.range;
                draft.label = link.text;
                draft.raw_label = buffer
                    .slice_bytes(link.label)
                    .unwrap_or_else(|| draft.label.clone());
            }
        }
        if !draft.existing {
            // A multiline selection cannot fit a one-line label. Do one rope
            // lookup before materializing either representation of it.
            if !range.is_empty()
                && buffer
                    .next_line_byte(range.start)
                    .is_some_and(|end| end <= range.end)
            {
                effects.push(Effect::ShowWarning(
                    "Select text on one line to edit a link.".into(),
                ));
                return;
            }
            draft.raw_label = self.state.selected_source();
            draft.label = self.state.selected_display_text();
            if !image && link_scheme_allowed(&draft.label) {
                draft.address.clone_from(&draft.label);
            }
        }
        if !field(&draft.label)
            || !field(&draft.raw_label)
            || !field(&draft.address)
            || draft.title.as_deref().is_some_and(|title| !field(title))
        {
            effects.push(Effect::ShowWarning(
                "Select text on one line to edit a link.".into(),
            ));
            return;
        }
        effects.push(Effect::EditLink(Box::new(draft)));
    }

    pub(super) fn commit_link(
        &mut self,
        draft: LinkDraft,
        change: LinkChange,
        effects: &mut Vec<Effect>,
    ) {
        if draft.generation != self.generation()
            || draft.revision != self.state.index().revision()
            || draft.selection != self.state.selection()
            || self.state.composition().is_some()
        {
            effects.push(Effect::ShowWarning(
                "The document or selection changed. Reopen the link editor to try again.".into(),
            ));
            return;
        }
        let text = match draft.markup(change) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(message) => {
                effects.push(Effect::ShowWarning(message.into()));
                return;
            }
        };
        let command = if draft.existing {
            Command::ReplaceRange {
                range: draft.range,
                text,
            }
        } else {
            Command::InsertPaste(text)
        };
        let result = self.apply_edit(command, "link");
        self.note_outcome(result, effects);
    }
}
