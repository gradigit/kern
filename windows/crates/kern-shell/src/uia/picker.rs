//! UIA fragments for the filter, result list and its items. Resolve every
//! node against the latest published view. Only requested rows allocate
//! COM objects, even when the document contains thousands of headings.
#![allow(non_upper_case_globals)]
use super::*;
use kern_view::Rect;
use windows::Win32::UI::Accessibility::*;

mod events;
mod model;
mod patterns;
pub(super) use events::{publish, Changes};
pub(super) use model::{Key, Part, View};

pub(super) enum Action {
    Filter(String),
    Select,
    Invoke,
    Focus,
}

pub(super) fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn invalid() -> Error {
    Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))
}

fn rectangle(origin: (i32, i32), rect: Option<Rect>) -> UiaRect {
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

fn node(owner: &IRawElementProviderSimple, shared: &Shared, key: Key) -> IRawElementProviderSimple {
    PickerNode {
        owner: owner.clone(),
        shared: shared.clone(),
        key,
    }
    .into()
}

impl DocumentProvider_Impl {
    fn child(&self, key: Key) -> Result<IRawElementProviderFragment> {
        node(&self.to_interface(), &self.get_impl().shared, key).cast()
    }
}

impl IRawElementProviderFragment_Impl for DocumentProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let part = match direction {
            NavigateDirection_FirstChild => Part::Query,
            NavigateDirection_LastChild => Part::List,
            _ => return Err(Error::empty()),
        };
        let key = lock(&self.get_impl().shared)
            .picker
            .as_ref()
            .map(|v| v.key(part));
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
            s.picker
                .as_ref()
                .and_then(|v| v.hit(x, y).map(|p| v.key(p)))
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
                .map(|v| v.key(v.focus))
        };
        self.child(key.ok_or_else(Error::empty)?)
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IValueProvider,
    ISelectionProvider,
    ISelectionItemProvider,
    IInvokeProvider,
    IScrollProvider,
    IScrollItemProvider
)]
struct PickerNode {
    owner: IRawElementProviderSimple,
    shared: Shared,
    key: Key,
}

impl PickerNode {
    fn view(&self) -> Result<(View, Part)> {
        let s = lock(&self.shared);
        let v = s.picker.as_ref().ok_or_else(unavailable)?;
        let part = v.resolve(self.key).ok_or_else(unavailable)?;
        Ok((v.clone(), part))
    }

    fn sibling(&self, part: Part) -> IRawElementProviderSimple {
        node(&self.owner, &self.shared, Key { part, ..self.key })
    }

    fn act(&self, action: Action) -> Result<()> {
        request::picker(&self.shared, self.key, action)
    }
}

impl IRawElementProviderSimple_Impl for PickerNode_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let (_, part) = self.get_impl().view()?;
        match (part, pattern) {
            (Part::Query, UIA_ValuePatternId) => self.to_interface::<IValueProvider>().cast(),
            (Part::List, UIA_SelectionPatternId) => {
                self.to_interface::<ISelectionProvider>().cast()
            }
            (Part::List, UIA_ScrollPatternId) => self.to_interface::<IScrollProvider>().cast(),
            (Part::Item { .. }, UIA_SelectionItemPatternId) => {
                self.to_interface::<ISelectionItemProvider>().cast()
            }
            (Part::Item { .. }, UIA_InvokePatternId) => {
                self.to_interface::<IInvokeProvider>().cast()
            }
            (Part::Item { .. }, UIA_ScrollItemPatternId) => {
                self.to_interface::<IScrollItemProvider>().cast()
            }
            _ => Err(Error::empty()),
        }
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let (v, part) = self.get_impl().view()?;
        Ok(match id {
            UIA_FrameworkIdPropertyId => variant_bstr("Kern"),
            UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId
            | UIA_IsKeyboardFocusablePropertyId
            | UIA_IsEnabledPropertyId => variant_bool(true),
            UIA_HasKeyboardFocusPropertyId => variant_bool(v.focused && part == v.focus),
            UIA_IsOffscreenPropertyId => {
                variant_bool(!v.rect(part).is_some_and(|r| r.width > 0. && r.height > 0.))
            }
            UIA_AutomationIdPropertyId => match part {
                Part::Query => variant_bstr("KernPickerQuery"),
                Part::List => variant_bstr("KernPickerResults"),
                Part::Item { index, .. } => variant_bstr(format!("KernPickerItem{index}")),
            },
            UIA_ControlTypePropertyId => variant_i4(
                match part {
                    Part::Query => UIA_EditControlTypeId,
                    Part::List => UIA_ListControlTypeId,
                    Part::Item { .. } => UIA_ListItemControlTypeId,
                }
                .0,
            ),
            UIA_NamePropertyId => match part {
                Part::Query => variant_bstr(format!("Filter {}", v.name().to_ascii_lowercase())),
                Part::List => variant_bstr(v.name()),
                Part::Item { .. } => {
                    let item = v.item(part).ok_or_else(unavailable)?;
                    if v.page == crate::PickerPage::Files {
                        variant_bstr(item.haystack())
                    } else {
                        variant_bstr(item.label.trim_start_matches(' '))
                    }
                }
            },
            UIA_LevelPropertyId
                if v.page == crate::PickerPage::Outline && matches!(part, Part::Item { .. }) =>
            {
                let label = &v.item(part).ok_or_else(unavailable)?.label;
                variant_i4(1 + ((label.len() - label.trim_start_matches(' ').len()) / 2) as i32)
            }
            UIA_AcceleratorKeyPropertyId if v.page == crate::PickerPage::Commands => v
                .item(part)
                .and_then(|i| i.detail.as_deref())
                .map(variant_bstr)
                .unwrap_or_default(),
            UIA_ItemStatusPropertyId if part == Part::List => variant_bstr(v.status()),
            UIA_ValueValuePropertyId if part == Part::Query => variant_bstr(v.list.query()),
            UIA_ValueIsReadOnlyPropertyId if part == Part::Query => variant_bool(false),
            UIA_SelectionItemIsSelectedPropertyId if matches!(part, Part::Item { .. }) => {
                variant_bool(v.selected() == Some(part))
            }
            UIA_PositionInSetPropertyId => match part {
                Part::Item { hint, .. } => variant_i4((hint + 1).min(i32::MAX as usize) as i32),
                _ => VARIANT::default(),
            },
            UIA_SizeOfSetPropertyId if matches!(part, Part::Item { .. }) => {
                variant_i4(v.list.len().min(i32::MAX as usize) as i32)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for PickerNode_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let this = self.get_impl();
        let (v, part) = this.view()?;
        if direction == NavigateDirection_Parent && !matches!(part, Part::Item { .. }) {
            return this.owner.cast();
        }
        this.sibling(v.next(part, direction).ok_or_else(Error::empty)?)
            .cast()
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = self.get_impl().key.runtime_id();
        // SAFETY: The vector is exactly the required length and each stored
        // value is a valid i32. Ownership passes to UIA on success.
        unsafe {
            let vector = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
            if vector.is_null() {
                return Err(Error::from_hresult(E_OUTOFMEMORY));
            }
            for (i, x) in id.iter().enumerate() {
                if let Err(e) =
                    SafeArrayPutElement(vector, &(i as i32), std::ptr::from_ref(x).cast())
                {
                    let _ = SafeArrayDestroy(vector);
                    return Err(e);
                }
            }
            Ok(vector)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let this = self.get_impl();
        let s = lock(&this.shared);
        let v = s.picker.as_ref().ok_or_else(unavailable)?;
        let part = v.resolve(this.key).ok_or_else(unavailable)?;
        Ok(rectangle(s.origin, v.rect(part)))
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        self.get_impl().act(Action::Focus)
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        self.get_impl().owner.cast()
    }
}
