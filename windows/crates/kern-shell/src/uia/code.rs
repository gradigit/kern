//! Code buttons exposed through the editor fragment. These children
//! represent visible controls. The text range for each is the original
//! Markdown block, including any pages that are currently off screen.
#![allow(non_upper_case_globals)]

use super::fragment::{changed, invalid, invalidate, rectangle, runtime_id, unavailable};
use super::*;
use crate::{BlockPaint, CodeTarget};
use kern_view::Rect;
use std::ops::Range;
use windows::Win32::UI::Accessibility::*;

#[derive(PartialEq)]
pub(super) struct Button {
    pub target: CodeTarget,
    rect: Rect,
    name: String,
    bytes: Range<usize>,
    copied: bool,
}

impl Button {
    pub(super) fn hit(&self, x: f32, y: f32) -> bool {
        (self.rect.x..self.rect.right()).contains(&x)
            && (self.rect.y..self.rect.bottom()).contains(&y)
    }
}

pub(super) fn capture<M: TextMetrics + Clone>(app: &App<M>) -> Vec<Button> {
    if !app.has_code_controls() {
        return Vec::new();
    }
    let state = app.state();
    let layout = state.layout();
    let view = state.viewport();
    view.lines
        .filter_map(|n| {
            let row = layout.line(n)?;
            if row.line != 0 || !state.index().blocks()[row.block].starts_block() {
                return None;
            }
            let BlockPaint::CodeHeader {
                language,
                mut copy,
                copied,
            } = app.code_header(&row, state.line_y(row.y) - view.top)?
            else {
                return None;
            };
            let bottom = copy.bottom().min(state.viewport_height());
            copy.y = copy.y.max(0.);
            copy.height = bottom - copy.y;
            if copy.height <= 0. {
                return None;
            }
            let target = app.code_target(row.block)?;
            let index = state.index();
            let last = index.logical_blocks(row.block).end - 1;
            let bytes = index.block_byte_range(row.block)?.start..index.block_byte_range(last)?.end;
            let name = if language.is_empty() {
                "Copy code".to_owned()
            } else {
                format!("Copy code — {language}")
            };
            Some(Button {
                target,
                rect: copy,
                name,
                bytes,
                copied,
            })
        })
        .collect()
}

impl Published {
    pub(super) fn button(&self, target: CodeTarget) -> Option<&Button> {
        self.buttons.iter().find(|b| b.target == target)
    }
}

pub(super) struct Changes {
    shared: Shared,
    structure: bool,
    status: Vec<(CodeTarget, bool)>,
    invoked: Option<CodeTarget>,
}

pub(super) fn publish(
    shared: &Shared,
    s: &mut Published,
    next: Vec<Button>,
    invoked: Option<CodeTarget>,
) -> Option<Box<Changes>> {
    if s.buttons.is_empty() && next.is_empty() {
        return None;
    }
    let structure = !s
        .buttons
        .iter()
        .map(|b| b.target)
        .eq(next.iter().map(|b| b.target));
    let status: Vec<_> = next
        .iter()
        .filter_map(|b| {
            let old = s.button(b.target)?;
            (old.copied != b.copied).then_some((b.target, b.copied))
        })
        .collect();
    s.buttons = next;
    let invoked = invoked.filter(|t| s.button(*t).is_some());
    if !structure && status.is_empty() && invoked.is_none() {
        return None;
    }
    Some(Box::new(Changes {
        shared: shared.clone(),
        structure,
        status,
        invoked,
    }))
}

fn status(copied: bool) -> VARIANT {
    variant_bstr(if copied { "Copied" } else { "" })
}

impl Changes {
    pub(super) fn raise(&self, owner: &IRawElementProviderSimple) {
        if self.structure {
            invalidate(owner);
        }
        for &(t, copied) in &self.status {
            let el = node(owner, &self.shared, t);
            changed(
                &el,
                UIA_ItemStatusPropertyId,
                status(!copied),
                status(copied),
            );
        }
        if let Some(t) = self.invoked {
            let el = node(owner, &self.shared, t);
            // SAFETY: the live COM child keeps its owner and snapshot.
            unsafe {
                let _ = UiaRaiseAutomationEvent(&el, UIA_Invoke_InvokedEventId);
            }
        }
    }
}

impl A11yHost {
    /// Hover and clipboard feedback can change independently of an app
    /// event. Don't rebuild the visible text or consult COM while borrowed.
    pub(crate) fn publish_code<M: TextMetrics + Clone>(
        &self,
        app: &App<M>,
        invoked: Option<CodeTarget>,
    ) {
        let Some(b) = &self.bridge else { return };
        let next = capture(app);
        let code = publish(&b.shared, &mut lock(&b.shared), next, invoked);
        if code.is_some() {
            A11yNotification {
                element: b.element.clone(),
                changes: A11yChanges::default(),
                focused: false,
                picker: None,
                code,
                value: None,
            }
            .defer();
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider
)]
struct CopyButton {
    owner: IRawElementProviderSimple,
    shared: Shared,
    target: CodeTarget,
}

pub(super) fn node(
    owner: &IRawElementProviderSimple,
    shared: &Shared,
    target: CodeTarget,
) -> IRawElementProviderSimple {
    CopyButton {
        owner: owner.clone(),
        shared: shared.clone(),
        target,
    }
    .into()
}

pub(super) fn child_span(shared: &Shared, child: &IRawElementProviderSimple) -> Result<TextSpan> {
    let child = child.cast_object_ref::<CopyButton>()?;
    let button = child.get_impl();
    if !Arc::ptr_eq(shared, &button.shared) {
        return Err(invalid());
    }
    let s = lock(shared);
    let range = &s.button(button.target).ok_or_else(unavailable)?.bytes;
    Ok(TextSpan::new(
        s.text.utf16(range.start),
        s.text.utf16(range.end),
    ))
}

pub(super) fn children(range: &TextRange) -> Result<*mut SAFEARRAY> {
    let span = range.span();
    let targets = {
        let s = lock(&range.shared);
        let bytes = s.text.bytes(span);
        s.buttons
            .iter()
            .filter(|b| b.bytes.start < bytes.end && b.bytes.end > bytes.start && !bytes.is_empty())
            .map(|b| b.target)
            .collect::<Vec<_>>()
    };
    range_array(
        targets
            .into_iter()
            .map(|t| node(&range.element, &range.shared, t))
            .collect(),
    )
}

impl IRawElementProviderSimple_Impl for CopyButton_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        if id == UIA_InvokePatternId {
            self.to_interface::<IInvokeProvider>().cast()
        } else {
            Err(Error::empty())
        }
    }
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let this = self.get_impl();
        let s = lock(&this.shared);
        let b = s.button(this.target).ok_or_else(unavailable)?;
        Ok(match id {
            UIA_NamePropertyId => variant_bstr(b.name.as_str()),
            UIA_AutomationIdPropertyId => {
                variant_bstr(format!("KernCopyCode{}", this.target.first))
            }
            UIA_FrameworkIdPropertyId => variant_bstr("Kern"),
            UIA_ControlTypePropertyId => variant_i4(UIA_ButtonControlTypeId.0),
            UIA_HelpTextPropertyId => variant_bstr("Copy this block without Markdown markers."),
            UIA_ItemStatusPropertyId => status(b.copied),
            UIA_IsContentElementPropertyId
            | UIA_IsControlElementPropertyId
            | UIA_IsEnabledPropertyId => variant_bool(true),
            UIA_IsKeyboardFocusablePropertyId
            | UIA_HasKeyboardFocusPropertyId
            | UIA_IsOffscreenPropertyId => variant_bool(false),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for CopyButton_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let this = self.get_impl();
        let sibling = {
            let s = lock(&this.shared);
            let i = s
                .buttons
                .iter()
                .position(|b| b.target == this.target)
                .ok_or_else(unavailable)?;
            match direction {
                NavigateDirection_Parent => None,
                NavigateDirection_PreviousSibling if i > 0 => Some(s.buttons[i - 1].target),
                NavigateDirection_NextSibling if i + 1 < s.buttons.len() => {
                    Some(s.buttons[i + 1].target)
                }
                _ => return Err(Error::empty()),
            }
        };
        if let Some(t) = sibling {
            node(&this.owner, &this.shared, t).cast()
        } else {
            this.owner.cast()
        }
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let this = self.get_impl();
        let s = lock(&this.shared);
        Ok(rectangle(
            s.origin,
            Some(s.button(this.target).ok_or_else(unavailable)?.rect),
        ))
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let t = self.get_impl().target;
        let n = t.first as u64;
        runtime_id(&[
            UiaAppendRuntimeId as i32,
            4,
            t.generation as i32,
            (t.generation >> 32) as i32,
            t.revision as i32,
            (t.revision >> 32) as i32,
            n as i32,
            (n >> 32) as i32,
        ])
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        Err(invalid())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        self.get_impl().owner.cast()
    }
}

impl IInvokeProvider_Impl for CopyButton_Impl {
    fn Invoke(&self) -> Result<()> {
        let this = self.get_impl();
        request::copy_code(&this.shared, this.target)
    }
}
