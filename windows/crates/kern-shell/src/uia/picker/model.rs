//! Immutable picker state shared with UI Automation. A row belongs to
//! an opening of one list and an item in its original order. A change
//! of rank never transfers a client action to the row that took its place.
use super::*;
use crate::{ListItem, ListOverlay, PickerPage};
use kern_view::Rect;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::uia) enum Part {
    Query,
    List,
    Item { index: usize, hint: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::uia) struct Key {
    pub epoch: u64,
    pub part: Part,
}

impl Key {
    pub fn runtime_id(self) -> [i32; 6] {
        let (kind, index) = match self.part {
            Part::Query => (1, 0),
            Part::List => (2, 0),
            Part::Item { index, .. } => (3, index as u64),
        };
        [
            UiaAppendRuntimeId as i32,
            self.epoch as i32,
            (self.epoch >> 32) as i32,
            kind,
            index as i32,
            (index >> 32) as i32,
        ]
    }
}

#[derive(Clone)]
pub(in crate::uia) struct View {
    pub epoch: u64,
    pub page: PickerPage,
    pub list: ListOverlay,
    pub query: Rect,
    pub rows: Rect,
    pub start: usize,
    pub count: usize,
    pub height: f32,
    pub focus: Part,
    pub focused: bool,
}

impl View {
    pub(in crate::uia) fn capture<M: TextMetrics + Clone>(
        app: &App<M>,
        previous: Option<&Self>,
        requested: Option<(u64, Part)>,
    ) -> Option<Self> {
        let (page, list) = app.picker().filter(|_| !app.settings_open())?;
        let old = previous.filter(|v| v.page == page && v.list.same_items(list));
        let epoch = old.map_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed), |o| o.epoch);
        let (query, rows, start, count, height) = app.picker_geometry();
        let mut v = Self {
            epoch,
            page,
            list: list.clone(),
            query,
            rows,
            start,
            count,
            height,
            focus: Part::Query,
            focused: app.is_focused(),
        };
        v.focus = if let Some((_, focus)) = requested.filter(|r| r.0 == epoch) {
            focus
        } else if let Some(old) = old.filter(|o| o.list.query() == list.query()) {
            if old.list.selected() == list.selected() {
                old.focus
            } else {
                v.selected().unwrap_or(Part::Query)
            }
        } else {
            Part::Query
        };
        Some(v)
    }

    pub fn name(&self) -> &'static str {
        match self.page {
            PickerPage::Files => "Recent files",
            PickerPage::Outline => "Headings",
            PickerPage::Commands => "Commands",
        }
    }

    pub fn status(&self) -> String {
        match self.list.len() {
            0 => self
                .page
                .empty_message(!self.list.query().is_empty())
                .to_owned(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        }
    }

    pub fn key(&self, part: Part) -> Key {
        Key {
            epoch: self.epoch,
            part,
        }
    }

    pub fn row(&self, hint: usize) -> Option<Part> {
        self.list
            .filtered()
            .get(hint)
            .map(|&index| Part::Item { index, hint })
    }

    pub fn selected(&self) -> Option<Part> {
        self.row(self.list.selected()?)
    }

    pub fn resolve(&self, key: Key) -> Option<Part> {
        if key.epoch != self.epoch {
            return None;
        }
        if let Part::Item { index, hint } = key.part {
            if self.list.filtered().get(hint) != Some(&index) {
                let hint = self.list.filtered().iter().position(|&n| n == index)?;
                return Some(Part::Item { index, hint });
            }
        }
        Some(key.part)
    }

    pub fn item(&self, part: Part) -> Option<&ListItem> {
        let Part::Item { index, .. } = part else {
            return None;
        };
        self.list.items().get(index)
    }

    pub fn visible(&self, hint: usize) -> bool {
        (self.start..self.start + self.count).contains(&hint)
    }

    pub fn rect(&self, part: Part) -> Option<Rect> {
        match part {
            Part::Query => Some(self.query),
            Part::List => Some(self.rows),
            Part::Item { hint, .. } if self.visible(hint) => Some(Rect::new(
                self.rows.x,
                self.rows.y + (hint - self.start) as f32 * self.height,
                self.rows.width,
                self.height,
            )),
            _ => None,
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Part> {
        let inside = |r: Rect| r.x <= x && x < r.right() && r.y <= y && y < r.bottom();
        if inside(self.query) {
            Some(Part::Query)
        } else if inside(self.rows) {
            let relative = (y - self.rows.y) / self.height;
            self.row(self.start + (relative as usize))
                .or(Some(Part::List))
        } else {
            None
        }
    }

    pub fn next(&self, part: Part, direction: NavigateDirection) -> Option<Part> {
        match (part, direction) {
            (Part::Query, NavigateDirection_NextSibling) => Some(Part::List),
            (Part::List, NavigateDirection_PreviousSibling) => Some(Part::Query),
            (Part::List, NavigateDirection_FirstChild) => self.row(0),
            (Part::List, NavigateDirection_LastChild) => self.row(self.list.len().checked_sub(1)?),
            (Part::Item { .. }, NavigateDirection_Parent) => Some(Part::List),
            (Part::Item { hint, .. }, NavigateDirection_NextSibling) => self.row(hint + 1),
            (Part::Item { hint, .. }, NavigateDirection_PreviousSibling) => {
                self.row(hint.checked_sub(1)?)
            }
            _ => None,
        }
    }
}
