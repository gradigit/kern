//! Collect cheap snapshots on the window thread. All UIA calls happen
//! during deferred delivery, outside the snapshot and host borrows.
use super::*;

pub(in crate::uia) struct Changes {
    shared: Shared,
    before: Option<View>,
    after: Option<View>,
    invoked: Option<usize>,
}

pub(in crate::uia) fn publish<M: TextMetrics + Clone>(
    shared: &Shared,
    s: &mut Published,
    app: &App<M>,
) -> Option<Box<Changes>> {
    let before = s.picker.take();
    s.picker = View::capture(app, before.as_ref(), s.picker_focus.take());
    match (&before, &s.picker) {
        (None, None) => return None,
        (Some(a), Some(b))
            if a.epoch == b.epoch
                && a.list.query() == b.list.query()
                && a.list.selected() == b.list.selected()
                && a.focus == b.focus
                && a.focused == b.focused
                && a.count == b.count
                && a.start == b.start =>
        {
            return None
        }
        _ => {}
    }
    Some(Box::new(Changes {
        shared: shared.clone(),
        before,
        after: s.picker.clone(),
        invoked: app.picker_invoked(),
    }))
}

fn invalidate(el: &IRawElementProviderSimple) {
    // SAFETY: ChildrenInvalidated has no child runtime ID.
    unsafe {
        let _ = UiaRaiseStructureChangedEvent(
            el,
            StructureChangeType_ChildrenInvalidated,
            std::ptr::null_mut(),
            0,
        );
    }
}

fn changed(
    el: &IRawElementProviderSimple,
    id: UIA_PROPERTY_ID,
    mut old: VARIANT,
    mut new: VARIANT,
) {
    // SAFETY: all variants are created by our property helpers. UIA
    // copies them before returning, then we release each owned BSTR.
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(el, id, &old, &new);
        let _ = VariantClear(&mut old);
        let _ = VariantClear(&mut new);
    }
}

impl Changes {
    pub(in crate::uia) fn raise(&self, owner: &IRawElementProviderSimple) {
        if let Some((before, position)) = self.before.as_ref().zip(self.invoked) {
            if let Some(part) = before.row(position) {
                // The action already closed this page. UIA walks from the
                // event source to its parent to find subtree subscribers.
                // Let it read the former list during delivery only. This
                // snapshot has no HWND, so it cannot accept any input.
                let origin = lock(&self.shared).origin;
                let retired = Arc::new(Mutex::new(Published {
                    origin,
                    picker: Some(before.clone()),
                    ..Published::default()
                }));
                let invoked = node(owner, &retired, before.key(part));
                // SAFETY: both parent and item are live during this call.
                unsafe {
                    let _ = UiaRaiseAutomationEvent(&invoked, UIA_Invoke_InvokedEventId);
                }
                lock(&retired).picker = None;
            }
        }
        let Some(v) = self.after.as_ref() else {
            invalidate(owner);
            return;
        };
        let before = self.before.as_ref().filter(|b| b.epoch == v.epoch);
        let at = |p: Part| node(owner, &self.shared, v.key(p));
        let list = at(Part::List);
        if let Some(old) = before {
            if old.list.query() != v.list.query() {
                invalidate(&list);
                changed(
                    &at(Part::Query),
                    UIA_ValueValuePropertyId,
                    variant_bstr(old.list.query()),
                    variant_bstr(v.list.query()),
                );
                if old.list.len() != v.list.len() {
                    changed(
                        &list,
                        UIA_ItemStatusPropertyId,
                        variant_bstr(old.status()),
                        variant_bstr(v.status()),
                    );
                }
            }
            if old.percent() != v.percent() {
                changed(
                    &list,
                    UIA_ScrollVerticalScrollPercentPropertyId,
                    variant_f64(old.percent()),
                    variant_f64(v.percent()),
                );
            }
        } else {
            invalidate(owner);
        }
        // SAFETY: providers own the shared snapshot. No lock or host
        // borrow is held across an automation event.
        unsafe {
            if before.is_none_or(|b| b.selected() != v.selected()) {
                if let Some(part) = v.selected() {
                    let _ = UiaRaiseAutomationEvent(
                        &at(part),
                        UIA_SelectionItem_ElementSelectedEventId,
                    );
                } else {
                    let _ = UiaRaiseAutomationEvent(&list, UIA_Selection_InvalidatedEventId);
                }
            }
            if v.focused && before.is_none_or(|b| !b.focused || b.focus != v.focus) {
                let _ = UiaRaiseAutomationEvent(&at(v.focus), UIA_AutomationFocusChangedEventId);
            }
        }
    }
}
