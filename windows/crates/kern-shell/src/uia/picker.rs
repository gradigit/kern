//! UIA fragments for the filter, result list and its items. Resolve every
//! node against the latest published view. Only requested rows allocate
//! COM objects, even when the document contains thousands of headings.
#![allow(non_upper_case_globals)]
use super::*;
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

pub(super) use super::fragment::unavailable;
use super::fragment::{changed, invalid, invalidate, rectangle, runtime_id};

pub(super) fn node(
    owner: &IRawElementProviderSimple,
    shared: &Shared,
    key: Key,
) -> IRawElementProviderSimple {
    PickerNode {
        owner: owner.clone(),
        shared: shared.clone(),
        key,
    }
    .into()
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
        runtime_id(&id)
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
