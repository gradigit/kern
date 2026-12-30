//! Visible controls embedded in the editor's document fragment, ordered
//! by source byte. Copy spans the logical code block. Each checkbox
//! occupies just its Markdown marker, separate from the task label.
#![allow(non_upper_case_globals)]

use super::fragment::{changed, invalid, invalidate, rectangle, runtime_id, unavailable};
use super::*;
use crate::{BlockPaint, CodeTarget};
use kern_view::Rect;
use std::ops::Range;
use windows::Win32::UI::Accessibility::*;

mod task;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Target {
    Copy(CodeTarget),
    Task {
        generation: u64,
        revision: u64,
        offset: usize,
    },
}

#[derive(PartialEq)]
pub(super) struct Button {
    pub target: Target,
    rect: Rect,
    name: String,
    bytes: Range<usize>,
    // The source line around the task marker, or the code block itself.
    context: Range<usize>,
    // "Copied" feedback for code, ToggleState for a task.
    active: bool,
}

impl Button {
    pub(super) fn hit(&self, x: f32, y: f32) -> bool {
        (self.rect.x..self.rect.right()).contains(&x)
            && (self.rect.y..self.rect.bottom()).contains(&y)
    }

    fn clipped(mut self, height: f32) -> Option<Self> {
        let bottom = self.rect.bottom().min(height);
        self.rect.y = self.rect.y.max(0.);
        self.rect.height = bottom - self.rect.y;
        (self.rect.height > 0.).then_some(self)
    }
}

pub(super) fn capture<M: TextMetrics + Clone>(app: &App<M>) -> Vec<Button> {
    let state = app.state();
    let index = state.index();
    if app.modal_open() || index.is_source() || !state.metrics().document_layout() {
        return Vec::new();
    }
    let layout = state.layout();
    let view = state.viewport();
    let code = app.has_code_controls();
    view.lines
        .filter_map(|n| {
            let row = layout.line(n)?;
            let y = state.line_y(row.y) - view.top;
            let button = if code && row.line == 0 && index.blocks()[row.block].starts_block() {
                code_button(app, &row, y)
            } else {
                None
            };
            button
                .or_else(|| {
                    let map = layout.block_display_map(row.block)?;
                    task::capture(app, &row, &map, y)
                })?
                .clipped(state.viewport_height())
        })
        .collect()
}

fn code_button<M: TextMetrics + Clone>(
    app: &App<M>,
    row: &kern_layout::LineBox,
    y: f32,
) -> Option<Button> {
    let BlockPaint::CodeHeader {
        language,
        copy,
        copied,
    } = app.code_header(row, y)?
    else {
        return None;
    };
    let target = app.code_target(row.block)?;
    let index = app.state().index();
    let last = index.logical_blocks(row.block).end - 1;
    let bytes = index.block_byte_range(row.block)?.start..index.block_byte_range(last)?.end;
    let name = if language.is_empty() {
        "Copy code".to_owned()
    } else {
        format!("Copy code — {language}")
    };
    Some(Button {
        target: Target::Copy(target),
        rect: copy,
        name,
        context: bytes.clone(),
        bytes,
        active: copied,
    })
}

impl Published {
    pub(super) fn button(&self, target: Target) -> Option<&Button> {
        self.buttons.iter().find(|b| b.target == target)
    }
}

struct Movement {
    target: Target,
    before: (Rect, (i32, i32)),
    after: (Rect, (i32, i32)),
}

pub(super) struct Changes {
    shared: Shared,
    structure: bool,
    status: Vec<(Target, bool)>,
    moved: Vec<Movement>,
    invoked: Option<Target>,
}

pub(super) fn publish(
    shared: &Shared,
    s: &mut Published,
    mut next: Vec<Button>,
    edited: Option<&kern_core::TextBuffer>,
    invoked: Option<CodeTarget>,
) -> Option<Box<Changes>> {
    if s.buttons.is_empty() && next.is_empty() {
        return None;
    }
    // Both snapshots are already in document order. Walk the previous
    // page once, even when every visible row is a task.
    let mut previous = s.buttons.iter().peekable();
    let mut status = Vec::new();
    let mut moved = Vec::new();
    for new in &mut next {
        while previous
            .peek()
            .is_some_and(|old| old.bytes.start < new.bytes.start)
        {
            previous.next();
        }
        let Some(&old) = previous
            .peek()
            .filter(|old| old.bytes.start == new.bytes.start)
        else {
            continue;
        };
        // Keep an outstanding Toggle provider usable when its box changes
        // state, including [] expanding to [x]. A replacement at the same
        // byte with different text gets a new runtime ID.
        if let (Target::Task { generation: a, .. }, Target::Task { generation: b, .. }) =
            (old.target, new.target)
        {
            if a == b
                && old.name == new.name
                && edited.is_none_or(|text| task::same_source(old, &s.text.buffer, new, text))
            {
                new.target = old.target;
            }
        }
        if old.target == new.target {
            if old.active != new.active {
                status.push((new.target, new.active));
            }
            if s.bounds_listeners != 0 && old.rect != new.rect {
                moved.push(Movement {
                    target: new.target,
                    before: (old.rect, s.origin),
                    after: (new.rect, s.origin),
                });
            }
        }
    }
    let structure = !s
        .buttons
        .iter()
        .map(|b| b.target)
        .eq(next.iter().map(|b| b.target));
    s.buttons = next;
    let invoked = invoked.map(Target::Copy).filter(|t| s.button(*t).is_some());
    if !structure && status.is_empty() && moved.is_empty() && invoked.is_none() {
        return None;
    }
    Some(Box::new(Changes {
        shared: shared.clone(),
        structure,
        status,
        moved,
        invoked,
    }))
}

fn toggle_state(checked: bool) -> ToggleState {
    if checked {
        ToggleState_On
    } else {
        ToggleState_Off
    }
}

fn property(target: Target, value: bool) -> (UIA_PROPERTY_ID, VARIANT) {
    match target {
        Target::Copy(_) => (UIA_ItemStatusPropertyId, status(value)),
        Target::Task { .. } => (
            UIA_ToggleToggleStatePropertyId,
            variant_i4(toggle_state(value).0),
        ),
    }
}

fn status(copied: bool) -> VARIANT {
    variant_bstr(if copied { "Copied" } else { "" })
}

impl Changes {
    pub(super) fn raise(&self, owner: &IRawElementProviderSimple) {
        if self.structure {
            invalidate(owner);
        }
        for &(t, active) in &self.status {
            let el = node(owner, &self.shared, t);
            let (id, old) = property(t, !active);
            changed(&el, id, old, property(t, active).1);
        }
        for m in &self.moved {
            let el = node(owner, &self.shared, m.target);
            changed(
                &el,
                UIA_BoundingRectanglePropertyId,
                variant_bounds(m.before.0, m.before.1),
                variant_bounds(m.after.0, m.after.1),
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
        let controls = publish(&b.shared, &mut lock(&b.shared), next, None, invoked);
        b.notify_controls(controls);
    }
}

impl A11yBridge {
    pub(super) fn update_origin(&self, origin: (i32, i32)) {
        let mut state = lock(&self.shared);
        let previous = std::mem::replace(&mut state.origin, origin);
        if previous == origin || state.bounds_listeners == 0 || state.buttons.is_empty() {
            return;
        }
        let moved = state
            .buttons
            .iter()
            .map(|b| Movement {
                target: b.target,
                before: (b.rect, previous),
                after: (b.rect, origin),
            })
            .collect();
        drop(state);
        self.notify_controls(Some(Box::new(Changes {
            shared: self.shared.clone(),
            structure: false,
            status: Vec::new(),
            moved,
            invoked: None,
        })));
    }

    fn notify_controls(&self, controls: Option<Box<Changes>>) {
        if controls.is_some() {
            A11yNotification {
                element: self.element.clone(),
                changes: A11yChanges::default(),
                focused: false,
                picker: None,
                controls,
                value: None,
            }
            .defer();
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider
)]
struct ButtonElement {
    owner: IRawElementProviderSimple,
    shared: Shared,
    target: Target,
}

pub(super) fn node(
    owner: &IRawElementProviderSimple,
    shared: &Shared,
    target: Target,
) -> IRawElementProviderSimple {
    ButtonElement {
        owner: owner.clone(),
        shared: shared.clone(),
        target,
    }
    .into()
}

pub(super) fn child_span(shared: &Shared, child: &IRawElementProviderSimple) -> Result<TextSpan> {
    let child = child.cast_object_ref::<ButtonElement>()?;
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

impl IRawElementProviderSimple_Impl for ButtonElement_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        match (self.get_impl().target, id) {
            (Target::Copy(_), UIA_InvokePatternId) => self.to_interface::<IInvokeProvider>().cast(),
            (Target::Task { .. }, UIA_TogglePatternId) => {
                self.to_interface::<IToggleProvider>().cast()
            }
            _ => Err(Error::empty()),
        }
    }
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let this = self.get_impl();
        let s = lock(&this.shared);
        let b = s.button(this.target).ok_or_else(unavailable)?;
        Ok(match id {
            UIA_NamePropertyId => variant_bstr(b.name.as_str()),
            UIA_AutomationIdPropertyId => variant_bstr(match this.target {
                Target::Copy(t) => format!("KernCopyCode{}", t.first),
                Target::Task { offset, .. } => format!("KernTask{offset}"),
            }),
            UIA_FrameworkIdPropertyId => variant_bstr("Kern"),
            UIA_ControlTypePropertyId => variant_i4(match this.target {
                Target::Copy(_) => UIA_ButtonControlTypeId.0,
                Target::Task { .. } => UIA_CheckBoxControlTypeId.0,
            }),
            UIA_HelpTextPropertyId if matches!(this.target, Target::Copy(_)) => {
                variant_bstr("Copy this block without Markdown markers.")
            }
            UIA_ItemStatusPropertyId if matches!(this.target, Target::Copy(_)) => status(b.active),
            UIA_ToggleToggleStatePropertyId if matches!(this.target, Target::Task { .. }) => {
                variant_i4(toggle_state(b.active).0)
            }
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

impl IRawElementProviderFragment_Impl for ButtonElement_Impl {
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
        let (kind, generation, revision, n) = match self.get_impl().target {
            Target::Copy(t) => (4, t.generation, t.revision, t.first as u64),
            Target::Task {
                generation,
                revision,
                offset,
            } => (5, generation, revision, offset as u64),
        };
        runtime_id(&[
            UiaAppendRuntimeId as i32,
            kind,
            generation as i32,
            (generation >> 32) as i32,
            revision as i32,
            (revision >> 32) as i32,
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

impl IInvokeProvider_Impl for ButtonElement_Impl {
    fn Invoke(&self) -> Result<()> {
        let this = self.get_impl();
        let Target::Copy(_) = this.target else {
            return Err(invalid());
        };
        request::button(&this.shared, this.target)
    }
}

impl IToggleProvider_Impl for ButtonElement_Impl {
    fn Toggle(&self) -> Result<()> {
        let this = self.get_impl();
        let Target::Task { .. } = this.target else {
            return Err(invalid());
        };
        request::button(&this.shared, this.target)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let this = self.get_impl();
        let Target::Task { .. } = this.target else {
            return Err(invalid());
        };
        let state = lock(&this.shared);
        let button = state.button(this.target).ok_or_else(unavailable)?;
        Ok(toggle_state(button.active))
    }
}
