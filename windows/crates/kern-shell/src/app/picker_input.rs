//! Composition belongs to the active filter until the IME commits or cancels.

use super::*;
use kern_view::Rect;

impl<M: TextMetrics + Clone> App<M> {
    pub(super) fn drop_picker_input(&mut self) -> bool {
        if self.picker.preedit.take().is_some() {
            self.dropped_composition = true;
            return true;
        }
        false
    }

    pub(super) fn picker_composition(
        &mut self,
        event: CompositionEvent,
        effects: &mut Vec<Effect>,
    ) {
        self.picker.press = None;
        match event {
            CompositionEvent::Start => self.picker.preedit = Some(String::new()),
            CompositionEvent::Update(mut text) => {
                text.retain(|c| !c.is_control());
                self.picker.preedit = Some(text);
            }
            CompositionEvent::Commit(text) => {
                self.picker.preedit = None;
                self.picker.overlay.append_query(&text);
            }
            CompositionEvent::Cancel => self.picker.preedit = None,
        }
        effects.push(Effect::Repaint);
    }

    /// Reserve room for the count and prompt, then the pending input. Even
    /// when the prefix is elided the user can see what they are composing.
    pub(super) fn picker_header(
        &self,
        layout: &OverlayLayout,
        count: &str,
    ) -> (String, Option<Rect>) {
        let measure = |s: &str| self.control_width(s);
        let marker = measure("> ");
        let available =
            (layout.rect.width - 2. * layout.text_margin - marker - measure(" ") - measure(count))
                .max(0.);
        let query = self.picker.overlay.query();
        let Some(pending) = &self.picker.preedit else {
            return (input_tail(query, available, measure).0, None);
        };
        let (suffix, width) = input_tail(pending, available, measure);
        let (mut rendered, prefix) = input_tail(query, available - width, measure);
        let left = layout.rect.x + layout.text_margin + marker + prefix;
        let top = layout.rect.y + layout.padding;
        let cell = Rect::new(left, top, width, self.control_height());
        rendered.push_str(&suffix);
        (rendered, Some(cell))
    }

    /// Anchor IMM to the same cell as the visible underline.
    #[cfg(windows)]
    pub(crate) fn native_picker_input(&self) -> Option<Rect> {
        self.picker.preedit.as_ref()?;
        let overlay = &self.picker.overlay;
        let count = format!("{}/{}", overlay.len(), overlay.items().len());
        let cell = self.picker_header(&self.overlay_layout(), &count).1?;
        Some(Rect::new(
            cell.x.round(),
            cell.y.round(),
            cell.width,
            cell.height,
        ))
    }

    #[cfg(windows)]
    pub(crate) fn composition_abandoned(&self) -> bool {
        self.dropped_composition
    }
}

/// Filters append and remove text at the end. Keep that edge in view.
/// Grow a suffix geometrically, then fit whole graphemes using the exact
/// font advance of the displayed string, including kerning. A pasted query
/// can be much longer than any visible row or a single GDI text run.
fn input_tail(text: &str, budget: f32, measure: impl Fn(&str) -> f32) -> (String, f32) {
    if text.is_empty() || budget <= 0. || !budget.is_finite() {
        return (String::new(), 0.);
    }
    const SHORT: usize = 256;
    if text.len() <= SHORT {
        let full = measure(text);
        if full <= budget {
            return (text.to_owned(), full);
        }
    }
    let mut offsets = kern_core::buffer::grapheme_starts(text).rev();
    let mut starts = vec![text.len()];
    let mut probe = String::from("…");
    let mut low = 0;
    let mut high = 16;
    loop {
        starts.extend(offsets.by_ref().take(high + 1 - starts.len()));
        if starts.last() == Some(&0) {
            if text.len() > SHORT {
                let full = measure(text);
                if full <= budget {
                    return (text.to_owned(), full);
                }
            }
            high = starts.len() - 1;
            break;
        }
        probe.truncate('…'.len_utf8());
        probe.push_str(&text[starts[high]..]);
        if measure(&probe) > budget {
            break;
        }
        low = high;
        high *= 2;
    }
    while high > low + 1 {
        let mid = low + (high - low) / 2;
        probe.truncate('…'.len_utf8());
        probe.push_str(&text[starts[mid]..]);
        if measure(&probe) <= budget {
            low = mid;
        } else {
            high = mid;
        }
    }
    probe.truncate('…'.len_utf8());
    probe.push_str(&text[starts[low]..]);
    let width = measure(&probe);
    if width > budget {
        (String::new(), 0.)
    } else {
        (probe, width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_tail_keeps_only_whole_clusters_and_measures_near_the_end() {
        let cluster = "👩🏽‍💻e\u{301}가";
        let full = cluster.repeat(512);
        let measured = Cell::new(0);
        let advance = |s: &str| {
            measured.set(measured.get() + s.len());
            kern_core::buffer::grapheme_starts(s).count() as f32
        };
        for text in [cluster, full.as_str()] {
            let starts = std::iter::once(text.len())
                .chain(kern_core::buffer::grapheme_starts(text).rev())
                .collect::<Vec<_>>();
            for budget in [0, 1, 2, 3, 4, 16, 17, 18, 32, 63, 64, 65, 100, 4096] {
                measured.set(0);
                let (visible, width) = input_tail(text, budget as f32, advance);
                let expected = if budget == 0 {
                    String::new()
                } else if budget >= starts.len() - 1 {
                    text.to_string()
                } else {
                    format!("…{}", &text[starts[budget - 1]..])
                };
                assert_eq!(visible, expected);
                assert_eq!(width, advance(&visible));
                if budget <= 32 && text.len() > 256 {
                    assert!(measured.get() < text.len() / 3, "resized the entire input");
                }
            }
        }
    }
}
