//! The editor is one fragment root. When a picker opens, its filter
//! and list replace the visible controls of the underlying document.
#![allow(non_upper_case_globals)]
use super::picker::{Key, Part};
use super::*;
use kern_view::Rect;
use windows::Win32::UI::Accessibility::*;

pub(super) fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

pub(super) fn invalid() -> Error {
    Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))
}

pub(super) fn rectangle(origin: (i32, i32), rect: Option<Rect>) -> UiaRect {
    let Some(r) = rect.filter(|r| r.width > 0. && r.height > 0.) else {
        return UiaRect::default();
    };
    UiaRect {
        left: f64::from(origin.0) + f64::from(r.x),
        top: f64::from(origin.1) + f64::from(r.y),
        width: f64::from(r.width),
        height: f64::from(r.height),
    }
}

pub(super) fn runtime_id(id: &[i32]) -> Result<*mut SAFEARRAY> {
    // SAFETY: The vector is exactly the required length and each stored
    // value is a valid i32. Ownership passes to UIA on success.
    unsafe {
        let vector = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
        if vector.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (i, x) in id.iter().enumerate() {
            if let Err(e) = SafeArrayPutElement(vector, &(i as i32), std::ptr::from_ref(x).cast()) {
                let _ = SafeArrayDestroy(vector);
                return Err(e);
            }
        }
        Ok(vector)
    }
}

pub(in crate::uia) fn invalidate(el: &IRawElementProviderSimple) {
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

pub(in crate::uia) fn changed(
    el: &IRawElementProviderSimple,
    id: UIA_PROPERTY_ID,
    mut old: VARIANT,
    mut new: VARIANT,
) {
    // SAFETY: all variants are created by our property helpers. UIA
    // copies them before returning. Clear both owned strings and arrays.
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(el, id, &old, &new);
        let _ = VariantClear(&mut old);
        let _ = VariantClear(&mut new);
    }
}

enum Child {
    Picker(Key),
    Button(buttons::Target),
}

impl DocumentProvider_Impl {
    fn child(&self, key: Child) -> Result<IRawElementProviderFragment> {
        let owner = self.to_interface();
        let shared = &self.get_impl().shared;
        match key {
            Child::Picker(key) => picker::node(&owner, shared, key).cast(),
            Child::Button(target) => buttons::node(&owner, shared, target).cast(),
        }
    }
}

impl IRawElementProviderFragment_Impl for DocumentProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let part = match direction {
            NavigateDirection_FirstChild => Part::Query,
            NavigateDirection_LastChild => Part::List,
            _ => return Err(Error::empty()),
        };
        let key = {
            let s = lock(&self.get_impl().shared);
            if let Some(v) = &s.picker {
                Some(Child::Picker(v.key(part)))
            } else {
                let button = if direction == NavigateDirection_FirstChild {
                    s.buttons.first()
                } else {
                    s.buttons.last()
                };
                button.map(|b| Child::Button(b.target))
            }
        };
        self.child(key.ok_or_else(Error::empty)?)
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // UIA assigns IDs to HWND roots.
        Ok(std::ptr::null_mut())
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let s = lock(&self.get_impl().shared);
        Ok(rectangle(
            s.origin,
            Some(Rect::new(0., 0., s.client.0, s.client.1)),
        ))
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        request::focus(&self.get_impl().shared)
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for DocumentProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let key = {
            let s = lock(&self.get_impl().shared);
            let x = (x - f64::from(s.origin.0)) as f32;
            let y = (y - f64::from(s.origin.1)) as f32;
            if !(0.0..s.client.0).contains(&x) || !(0.0..s.client.1).contains(&y) {
                return Err(Error::empty());
            }
            if let Some(v) = &s.picker {
                v.hit(x, y).map(|p| Child::Picker(v.key(p)))
            } else {
                s.buttons
                    .iter()
                    .find(|b| b.hit(x, y))
                    .map(|b| Child::Button(b.target))
            }
        };
        match key {
            Some(k) => self.child(k),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let key = {
            let s = lock(&self.get_impl().shared);
            if s.focused {
                return Ok(self.to_interface());
            }
            s.picker
                .as_ref()
                .filter(|v| v.focused)
                .map(|v| Child::Picker(v.key(v.focus)))
        };
        self.child(key.ok_or_else(Error::empty)?)
    }
}
