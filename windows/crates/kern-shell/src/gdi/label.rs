//! Measure one UTF-16 buffer, shorten it only at grapheme boundaries,
//! and pass the same units and width to the painter.
use super::{GetTextExtentExPointW, GetTextExtentPoint32W, TextOutW, HDC, SIZE};
use kern_core::buffer::graphemes;

const ELLIPSIS: u16 = '…' as u16;

/// Only the current value of each regular UI label is retained. The
/// owning font is replaced on a DPI change, so widths cannot outlive it.
#[derive(Default)]
pub(super) struct Labels {
    pub(super) file: Slot,
    pub(super) metadata: Slot,
    pub(super) matches: Slot,
    pub(super) summary: String,
}

#[derive(Default)]
pub(super) struct Slot {
    text: String,
    budget: i32,
    label: Label,
}

impl Slot {
    pub(super) fn get(&mut self, dc: HDC, text: &str, budget: i32) -> &Label {
        if self.budget != budget || self.text != text {
            text.clone_into(&mut self.text);
            self.budget = budget;
            self.label = Label::fit_into(dc, text, budget, std::mem::take(&mut self.label.units));
        }
        &self.label
    }
}

/// The caller keeps the same font selected into the paint DC.
#[derive(Default)]
pub(super) struct Label {
    units: Vec<u16>,
    pub(super) width: i32,
}

impl Label {
    pub(super) fn fit(dc: HDC, text: &str, budget: i32) -> Self {
        Self::fit_into(dc, text, budget, Vec::new())
    }

    fn fit_into(dc: HDC, text: &str, budget: i32, mut units: Vec<u16>) -> Self {
        units.clear();
        if text.is_empty() || budget <= 0 {
            return Self { units, width: 0 };
        }
        units.reserve(text.len());
        units.extend(text.encode_utf16());
        let width = measure(dc, &units);
        if width <= budget {
            return Self { units, width };
        }
        let dots = measure(dc, &[ELLIPSIS]);
        if dots > budget {
            units.clear();
            return Self { units, width: 0 };
        }

        // Ask Windows for one prefix estimate instead of measuring every
        // scalar. Fit counts UTF-16 units, including a possible partial
        // cluster. The source supplies the legal stopping points.
        let mut fit = 0;
        let mut size = SIZE::default();
        // SAFETY: this DC is live. Both outputs are valid for the call.
        // No partial-extent array is requested.
        unsafe {
            if GetTextExtentExPointW(
                dc,
                units.as_ptr(),
                units.len() as i32,
                budget - dots,
                &mut fit,
                std::ptr::null_mut(),
                &mut size,
            ) == 0
            {
                fit = 0;
            }
        }
        let len = units.len();
        let fit = (fit.max(0) as usize).min(len - 1);
        let mut end = 0;
        let mut bytes = 0;
        let mut clusters = graphemes(text).peekable();
        while end < fit {
            let Some(cluster) = clusters.peek() else {
                break;
            };
            let next = end + cluster.encode_utf16().count();
            if next > fit {
                break;
            }
            end = next;
            bytes += cluster.len();
            clusters.next();
        }

        // The ellipsis can change kerning or shaping. Verify the actual
        // string we will draw, including the neighboring grapheme if needed.
        let mut prefix_width = |n: usize| {
            if n == 0 {
                return dots;
            }
            let saved = std::mem::replace(&mut units[n], ELLIPSIS);
            let width = measure(dc, &units[..=n]);
            units[n] = saved;
            width
        };
        let mut width = prefix_width(end);
        if width > budget {
            for start in kern_core::buffer::grapheme_starts(&text[..bytes]).rev() {
                end -= text[start..bytes].encode_utf16().count();
                bytes = start;
                width = prefix_width(end);
                if width <= budget {
                    break;
                }
            }
        } else {
            for cluster in clusters {
                let next = end + cluster.encode_utf16().count();
                if next >= len {
                    break;
                }
                let candidate = prefix_width(next);
                if candidate > budget {
                    break;
                }
                width = candidate;
                end = next;
            }
        }
        units.truncate(end);
        units.push(ELLIPSIS);
        Self { units, width }
    }

    pub(super) fn draw(&self, dc: HDC, x: i32, y: i32) {
        if !self.units.is_empty() {
            // SAFETY: the DC is live and owns the selected UI font.
            unsafe {
                TextOutW(dc, x, y, self.units.as_ptr(), self.units.len() as i32);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn text(&self) -> String {
        String::from_utf16(&self.units).unwrap()
    }
}

pub(super) fn measure(dc: HDC, units: &[u16]) -> i32 {
    let mut size = SIZE::default();
    // SAFETY: the caller provides a live DC. GetTextExtentPoint32W
    // measures exactly the supplied UTF-16 units in the selected font.
    unsafe {
        GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut size);
    }
    size.cx
}
