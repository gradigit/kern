//! The UI Automation provider for the Win32 host.
//!
//! The editor is custom-drawn, so it is invisible to assistive technology
//! unless it hands UIA a provider itself. The window procedure answers
//! `WM_GETOBJECT` for the UIA root object with
//! [`UiaReturnRawElementProvider`], and this module is that provider: the
//! fragment root for the editor window.
//!
//! - [`DocumentProvider`] is the element and its patterns in one COM object:
//!   `IRawElementProviderSimple` (name "Kern document", the Document control
//!   type, keyboard focusability, server-side provider options),
//!   `IValueProvider` over the document text and
//!   `ITextProvider`/`ITextProvider2` (document range, selection, visible
//!   ranges, caret). UIA ties a pattern to its element by COM identity, so
//!   they are the same object.
//! - Visible task checkboxes expose Toggle. Copy code buttons expose Invoke.
//!   Both are children of the corresponding Markdown text ranges.
//! - As a fragment root the document exposes the current [picker] through
//!   two children, an editable filter and a selectable list. Each result
//!   is a child of the list. The document stays readable but becomes
//!   read-only until the picker closes.
//! - [`TextRange`] is the minimal `ITextRangeProvider`/`ITextRangeProvider2`
//!   the text pattern creates (text, endpoints, expansion, movement, search).
//!
//! Every object reads the shared [`Published`] the host keeps current after
//! each event; the range arithmetic lives in [`crate::a11y`]. Focus, selection
//! and text changes are raised as UIA events by [`A11yHost::publish`].
//!
//! Failure policy: a COM method that cannot produce its object returns
//! [`Error::empty`], which is `S_OK` with a null out pointer - the UIA
//! convention for "nothing here" - and every event call's error is ignored.
//! Nothing in this module panics: a poisoned snapshot lock is recovered, and
//! malformed offsets are clamped to the text.
//!
//! Threading: the provider is created in `WM_GETOBJECT` on the window's UI
//! thread and does not set `ProviderOptions_UseComThreading`, so UIA marshals
//! every call back to that thread. The COM objects are still free-threaded by
//! construction (windows-rs marks them agile), so the shared snapshot and each
//! range's endpoints are behind `Mutex`es: AddRef/Release and calls may come
//! from any thread.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::a11y::visible::{AccessibleText, VisibleText};
use windows::core::{implement, Error, IUnknown, Interface, Ref, Result, BOOL, BSTR, HRESULT};
use windows::Win32::Foundation::{E_OUTOFMEMORY, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Ole::{
    SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayGetVartype,
};
use windows::Win32::System::Variant::{
    VariantClear, VARIANT, VARIANT_0, VARIANT_0_0, VT_ARRAY, VT_BOOL, VT_BSTR, VT_I4, VT_R8,
    VT_UNKNOWN,
};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderAdviseEvents, IRawElementProviderAdviseEvents_Impl,
    UIA_AutomationPropertyChangedEventId, UiaClientsAreListening, UIA_EVENT_ID,
};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderFragment, IRawElementProviderFragmentRoot, UiaHostProviderFromHwnd,
};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ITextProvider, ITextProvider2,
    ITextProvider2_Impl, ITextProvider_Impl, ITextRangeProvider, ITextRangeProvider2,
    ITextRangeProvider2_Impl, ITextRangeProvider_Impl, IValueProvider, IValueProvider_Impl,
    ProviderOptions, ProviderOptions_ServerSideProvider, SupportedTextSelection,
    SupportedTextSelection_Single, TextPatternRangeEndpoint, TextPatternRangeEndpoint_End,
    TextUnit, TextUnit_Character, TextUnit_Document, TextUnit_Format, TextUnit_Line, TextUnit_Page,
    TextUnit_Paragraph, TextUnit_Word, UIA_AutomationFocusChangedEventId,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_FrameworkIdPropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId, UIA_IsReadOnlyAttributeId,
    UIA_NamePropertyId, UIA_TextPattern2Id, UIA_TextPatternId, UIA_Text_TextChangedEventId,
    UIA_Text_TextSelectionChangedEventId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
    UiaGetReservedNotSupportedValue, UiaPoint, UiaRaiseAutomationEvent,
    UiaRaiseAutomationPropertyChangedEvent, UiaReturnRawElementProvider, UiaRootObjectId,
    UIA_E_INVALIDOPERATION, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows_core::IUnknownImpl;

use crate::a11y::{
    A11yChanges, A11yTracker, DocumentElement, RangeEndpoint, TextSpan, TextUnitKind,
};
use crate::app::{AccessibleAction, App};
mod bstr;
mod buttons;
mod delivery;
mod fragment;
mod picker;
mod request;
pub(crate) use delivery::{deliver, destroyed, shutdown};
use kern_view::TextMetrics;
pub(crate) use request::REQUEST;

/// The editor element's provider: one per window, created on first request.
type Shared = Arc<Mutex<Published>>;

#[derive(Default)]
struct Published {
    window: usize,
    pending: Vec<request::Request>,
    text: Arc<AccessibleText>,
    anchor: usize,
    active: usize,
    focused: bool,
    viewport: VisibleText,
    client: (f32, f32),
    buttons: Vec<buttons::Button>,
    picker: Option<picker::View>,
    picker_focus: Option<(u64, picker::Part)>,
    origin: (i32, i32),
    value_listeners: usize,
    bounds_listeners: usize,
}

impl Published {
    fn read_only(&self) -> bool {
        self.window == 0 || self.picker.is_some()
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.active)..self.anchor.max(self.active)
    }
}

/// Lock the shared snapshot, recovering from a poisoned lock.
///
/// A provider call that panicked while holding the lock must not disable
/// accessibility for the rest of the session: the snapshot is a plain value,
/// so the poison is discarded and the data used as it is.
fn lock(shared: &Shared) -> MutexGuard<'_, Published> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The object id of a UIA root request (`UiaRootObjectId`).
pub fn root_object_id() -> i32 {
    UiaRootObjectId
}

/// Hand `provider` to UIA for a `WM_GETOBJECT` root request and return the
/// `LRESULT` the window procedure must return.
///
/// # Safety
///
/// `hwnd` must be a live window.
pub unsafe fn return_root(
    hwnd: *mut c_void,
    wparam: usize,
    lparam: isize,
    provider: &IRawElementProviderSimple,
) -> isize {
    delivery::used();
    let hwnd = windows::Win32::Foundation::HWND(hwnd);
    // SAFETY: the caller guarantees the window; the provider is live for the
    // call (the host keeps its own reference).
    unsafe {
        UiaReturnRawElementProvider(
            hwnd,
            windows::Win32::Foundation::WPARAM(wparam),
            windows::Win32::Foundation::LPARAM(lparam),
            provider,
        )
        .0
    }
}

/// The host-side accessibility bridge.
///
/// Before a UIA client asks for the provider this is empty and costs nothing.
/// [`root_provider`](Self::root_provider) creates the provider (and the
/// snapshot it reads) on the first `WM_GETOBJECT`;
/// [`publish`](Self::publish) then keeps the snapshot current and
/// raises the change events.
#[derive(Default)]
pub struct A11yHost {
    window: usize,
    bridge: Option<A11yBridge>,
    origin: (i32, i32),
}

struct A11yBridge {
    shared: Shared,
    element: IRawElementProviderSimple,
    /// What was last published, for change detection.
    tracker: A11yTracker,
    /// The document revision of the published text: the host skips
    /// materializing the text for events that did not edit it.
    revision: u64,
    /// The document generation of the published text: a fresh block index
    /// restarts the revision, so an open/new is only visible here.
    generation: u64,
}

impl A11yHost {
    pub(crate) fn set_origin(&mut self, x: i32, y: i32) {
        self.origin = (x, y);
        if let Some(bridge) = &self.bridge {
            bridge.update_origin(self.origin);
        }
    }

    /// The fragment-root provider, created on first use.
    ///
    /// `None` never happens today (the COM allocation cannot fail), but the
    /// caller falls back to default handling instead of unwrapping.
    pub fn root_provider<M: TextMetrics + Clone>(
        &mut self,
        app: &App<M>,
    ) -> Option<IRawElementProviderSimple> {
        let bridge = self.bridge.get_or_insert_with(|| {
            let state = app.state();
            let snapshot = Published {
                window: self.window,
                pending: Vec::new(),
                text: Arc::new(AccessibleText::new(state.index().text_buffer())),
                anchor: state.selection().anchor.offset,
                active: state.selection().head.offset,
                focused: app.is_focused() && !app.modal_open(),
                client: (state.width(), app.client_height()),
                buttons: buttons::capture(app),
                picker: picker::View::capture(app, None, None),
                picker_focus: None,
                viewport: VisibleText::capture(state),
                origin: self.origin,
                value_listeners: 0,
                bounds_listeners: 0,
            };
            let mut tracker = A11yTracker::default();
            tracker.update(false, snapshot.anchor, snapshot.active, snapshot.focused);
            let shared: Shared = Arc::new(Mutex::new(snapshot));
            let element: IRawElementProviderSimple = DocumentProvider {
                shared: shared.clone(),
            }
            .into();
            A11yBridge {
                shared,
                element,
                tracker,
                revision: app.state().index().revision(),
                generation: app.generation(),
            }
        });
        Some(bridge.element.clone())
    }

    /// Publish the app state after one event and return what to announce.
    ///
    /// A no-op until a client has asked for the provider (`None`). The
    /// document uses a copy-on-write snapshot. A selection or scroll change
    /// updates just the visible rows and the caret metadata.
    ///
    /// This performs no COM or UIA call: the caller runs
    /// [`A11yNotification::raise`] **after** it has dropped its borrow of the
    /// host. UIA event delivery can pump the STA and re-enter the window
    /// procedure, and a second `&mut Host` must never alias the first.
    pub fn publish<M: TextMetrics + Clone>(&mut self, app: &App<M>) -> Option<A11yNotification> {
        let bridge = self.bridge.as_mut()?;
        let revision = app.state().index().revision();
        let generation = app.generation();
        let selection = app.state().selection();
        let focused = app.is_focused() && !app.modal_open();
        let text_changed =
            crate::a11y::text_changed(bridge.revision, revision, bridge.generation, generation);
        let changes = bridge.tracker.update(
            text_changed,
            selection.anchor.offset,
            selection.head.offset,
            focused,
        );
        // Scrolling and reflow can change visible ranges even if the
        // document, selection and focus did not change.
        let viewport = VisibleText::capture(app.state());
        let buttons = buttons::capture(app);
        let (picker, controls);
        let value = {
            let mut snapshot = lock(&bridge.shared);
            snapshot.viewport = viewport;
            snapshot.client = (app.state().width(), app.client_height());
            picker = picker::publish(&bridge.shared, &mut snapshot, app);
            controls = buttons::publish(
                &bridge.shared,
                &mut snapshot,
                buttons,
                text_changed.then(|| app.state().index().text_buffer()),
                None,
            );
            if changes.is_empty() && picker.is_none() && controls.is_none() {
                return None;
            }
            snapshot.anchor = selection.anchor.offset;
            snapshot.active = selection.head.offset;
            snapshot.focused = focused;
            if text_changed {
                bridge.revision = revision;
                bridge.generation = generation;
                let next = Arc::new(AccessibleText::new(app.state().index().text_buffer()));
                let old = std::mem::replace(&mut snapshot.text, next.clone());
                (snapshot.value_listeners > 0).then_some((old, next))
            } else {
                None
            }
        };
        Some(A11yNotification {
            element: bridge.element.clone(),
            changes,
            focused,
            picker,
            controls,
            value,
        })
    }
}

/// One accessibility change to announce, collected while the host is
/// borrowed and delivered after the borrow ends (see
/// [`A11yHost::publish`]).
pub struct A11yNotification {
    /// The element the events are raised from.
    element: IRawElementProviderSimple,
    /// What changed.
    changes: A11yChanges,
    /// The new keyboard-focus state when it changed.
    focused: bool,
    picker: Option<Box<picker::Changes>>,
    controls: Option<Box<buttons::Changes>>,
    /// The Value property's text before and after when the document changed.
    value: Option<(Arc<AccessibleText>, Arc<AccessibleText>)>,
}

impl A11yNotification {
    /// Raise the UIA events. Must run outside the host borrow.
    ///
    /// Errors are ignored: UIA may not be listening, and a notification must
    /// never disturb the editor.
    pub fn raise(self) {
        // SAFETY: the element is a live COM object owned by the bridge; the
        // calls only enqueue notifications.
        unsafe {
            if !UiaClientsAreListening().as_bool() {
                return;
            }
            if let Some(update) = self.controls {
                update.raise(&self.element);
            }
            if let Some(update) = self.picker {
                update.raise(&self.element);
            }
            if self.changes.focus {
                if self.focused {
                    let _ =
                        UiaRaiseAutomationEvent(&self.element, UIA_AutomationFocusChangedEventId);
                } else {
                    // Focus left this element: it does not become the focused
                    // element, so the property changed instead of the focus
                    // event.
                    let old = variant_bool(true);
                    let new = variant_bool(false);
                    let _ = UiaRaiseAutomationPropertyChangedEvent(
                        &self.element,
                        UIA_HasKeyboardFocusPropertyId,
                        &old,
                        &new,
                    );
                }
            }
            if self.changes.selection {
                let _ =
                    UiaRaiseAutomationEvent(&self.element, UIA_Text_TextSelectionChangedEventId);
            }
            if self.changes.text {
                let _ = UiaRaiseAutomationEvent(&self.element, UIA_Text_TextChangedEventId);
            }
            if let Some((old, new)) = self.value {
                // A full before/after Value pair is needed only for a
                // client subscribed to that property. TextPattern clients
                // can read a single range without flattening either rope.
                let (Ok(old), Ok(new)) = (old.value(), new.value()) else {
                    return;
                };
                let mut old = variant_bstr(old);
                let mut new = variant_bstr(new);
                let _ = UiaRaiseAutomationPropertyChangedEvent(
                    &self.element,
                    UIA_ValueValuePropertyId,
                    &old,
                    &new,
                );
                // The variants own BSTRs that Rust never drops: free them now
                // that UIA has copied them.
                let _ = VariantClear(&mut old);
                let _ = VariantClear(&mut new);
            }
        }
    }
}

// -- the element ------------------------------------------------------------

/// The editor's fragment-root element.
///
/// The element and every pattern it supports are one COM object: UIA ties a
/// pattern to its element by COM identity, so `GetPatternProvider` hands out
/// this same object cast to the pattern interface rather than a separate
/// object.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderAdviseEvents,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    IValueProvider,
    ITextProvider,
    ITextProvider2
)]
struct DocumentProvider {
    shared: Shared,
}

/// A range over the live snapshot, belonging to `element`.
fn range(
    shared: &Shared,
    element: IRawElementProviderSimple,
    span: TextSpan,
) -> ITextRangeProvider {
    TextRange {
        shared: shared.clone(),
        span: Mutex::new(span),
        element,
    }
    .into()
}

// UIA supplies a vector of property IDs or an unfiltered request.
// An unfamiliar filter can include any property.
fn wants_property(event: UIA_EVENT_ID, ids: *const SAFEARRAY, property: UIA_PROPERTY_ID) -> bool {
    if event != UIA_AutomationPropertyChangedEventId {
        return false;
    }
    // SAFETY: UIA owns the array for this call. Only read 1D VT_I4
    // elements, each into a properly sized i32.
    unsafe {
        if ids.is_null()
            || SafeArrayGetDim(ids) != 1
            || SafeArrayGetVartype(ids).ok() != Some(VT_I4)
        {
            return true;
        }
        let (Ok(first), Ok(last)) = (SafeArrayGetLBound(ids, 1), SafeArrayGetUBound(ids, 1)) else {
            return true;
        };
        if last < first {
            return true;
        }
        (first..=last).any(|i| {
            let mut id = 0i32;
            SafeArrayGetElement(ids, &i, (&mut id as *mut i32).cast()).is_err() || id == property.0
        })
    }
}

impl IRawElementProviderAdviseEvents_Impl for DocumentProvider_Impl {
    fn AdviseEventAdded(&self, event: UIA_EVENT_ID, ids: *const SAFEARRAY) -> Result<()> {
        let value = wants_property(event, ids, UIA_ValueValuePropertyId);
        let bounds = wants_property(event, ids, UIA_BoundingRectanglePropertyId);
        if value || bounds {
            let mut data = lock(&self.get_impl().shared);
            data.value_listeners = data.value_listeners.saturating_add(value as usize);
            data.bounds_listeners = data.bounds_listeners.saturating_add(bounds as usize);
        }
        Ok(())
    }

    fn AdviseEventRemoved(&self, event: UIA_EVENT_ID, ids: *const SAFEARRAY) -> Result<()> {
        let value = wants_property(event, ids, UIA_ValueValuePropertyId);
        let bounds = wants_property(event, ids, UIA_BoundingRectanglePropertyId);
        if value || bounds {
            let mut data = lock(&self.get_impl().shared);
            data.value_listeners = data.value_listeners.saturating_sub(value as usize);
            data.bounds_listeners = data.bounds_listeners.saturating_sub(bounds as usize);
        }
        Ok(())
    }
}

impl IRawElementProviderSimple_Impl for DocumentProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        // A server-side provider: UIA calls us in this process. No
        // `UseComThreading`: calls are marshaled to the UI thread (see the
        // module docs).
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
        if patternid == UIA_TextPatternId {
            return self.to_interface::<ITextProvider>().cast();
        }
        // TextPattern2 is a distinct pattern id: clients ask for it to reach
        // GetCaretRange and RangeFromAnnotation.
        if patternid == UIA_TextPattern2Id {
            return self.to_interface::<ITextProvider2>().cast();
        }
        if patternid == UIA_ValuePatternId {
            return self.to_interface::<IValueProvider>().cast();
        }
        // Not supported: S_OK with a null interface (the generated ABI
        // leaves the out pointer null for this error).
        Err(Error::empty())
    }

    // The windows crate names these constants in mixed case; they are the
    // natural patterns here.
    #[allow(non_upper_case_globals)]
    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let focused = lock(&self.get_impl().shared).focused;
        let element = DocumentElement::new();
        Ok(match propertyid {
            UIA_NamePropertyId => variant_bstr(element.name()),
            UIA_ControlTypePropertyId => variant_i4(element.control_type()),
            UIA_IsKeyboardFocusablePropertyId => variant_bool(element.is_keyboard_focusable()),
            UIA_IsControlElementPropertyId => variant_bool(element.is_control_element()),
            UIA_IsContentElementPropertyId => variant_bool(element.is_content_element()),
            UIA_IsEnabledPropertyId => variant_bool(true),
            UIA_IsOffscreenPropertyId => variant_bool(false),
            UIA_HasKeyboardFocusPropertyId => variant_bool(focused),
            UIA_AutomationIdPropertyId => variant_bstr("KernDocument"),
            UIA_ClassNamePropertyId => variant_bstr("KernShellWindow"),
            UIA_FrameworkIdPropertyId => variant_bstr("Kern"),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        let hwnd = lock(&self.get_impl().shared).window;
        if hwnd == 0 {
            return Err(Error::empty());
        }
        // SAFETY: the bridge publishes its owning editor HWND. No snapshot
        // lock is held across this call into UI Automation.
        unsafe { UiaHostProviderFromHwnd(windows::Win32::Foundation::HWND(hwnd as _)) }
    }
}

impl ITextProvider_Impl for DocumentProvider_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let shared = &self.get_impl().shared;
        let span = {
            let snapshot = lock(shared);
            // Ranges are ordered: a backwards selection is the same span (the
            // caret is separately available from GetCaretRange).
            let selected = snapshot.range();
            TextSpan::new(
                snapshot.text.utf16(selected.start),
                snapshot.text.utf16(selected.end),
            )
        };
        let element = self.to_interface::<IRawElementProviderSimple>();
        range_array(vec![range(shared, element, span)])
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        let shared = &self.get_impl().shared;
        let span = {
            let snapshot = lock(shared);
            let bytes = snapshot.viewport.visible();
            TextSpan::new(
                snapshot.text.utf16(bytes.start),
                snapshot.text.utf16(bytes.end),
            )
        };
        let element = self.to_interface::<IRawElementProviderSimple>();
        range_array(vec![range(shared, element, span)])
    }

    fn RangeFromChild(
        &self,
        childelement: Ref<'_, IRawElementProviderSimple>,
    ) -> Result<ITextRangeProvider> {
        let shared = &self.get_impl().shared;
        let span = buttons::child_span(shared, childelement.ok()?)?;
        Ok(range(shared, self.to_interface(), span))
    }

    fn RangeFromPoint(&self, point: &UiaPoint) -> Result<ITextRangeProvider> {
        let shared = &self.get_impl().shared;
        let at = {
            let snapshot = lock(shared);
            let (x, y) = snapshot.origin;
            let byte = snapshot.viewport.hit(
                (point.x - f64::from(x)) as f32,
                (point.y - f64::from(y)) as f32,
            );
            snapshot.text.utf16(byte)
        };
        let element = self.to_interface::<IRawElementProviderSimple>();
        Ok(range(shared, element, TextSpan::new(at, at)))
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        let shared = &self.get_impl().shared;
        let span = {
            let snapshot = lock(shared);
            snapshot.text.document()
        };
        let element = self.to_interface::<IRawElementProviderSimple>();
        Ok(range(shared, element, span))
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}

impl ITextProvider2_Impl for DocumentProvider_Impl {
    fn RangeFromAnnotation(
        &self,
        _annotationelement: Ref<'_, IRawElementProviderSimple>,
    ) -> Result<ITextRangeProvider> {
        // Annotations are not modeled: null with S_OK.
        Err(Error::empty())
    }

    fn GetCaretRange(&self, isactive: *mut BOOL) -> Result<ITextRangeProvider> {
        let shared = &self.get_impl().shared;
        let (span, focused) = {
            let snapshot = lock(shared);
            let caret = snapshot.text.utf16(snapshot.active);
            (TextSpan::new(caret, caret), snapshot.focused)
        };
        if !isactive.is_null() {
            // SAFETY: the caller provides a valid out pointer for the BOOL.
            unsafe { *isactive = focused.into() };
        }
        let element = self.to_interface::<IRawElementProviderSimple>();
        Ok(range(shared, element, span))
    }
}

// -- the value pattern ------------------------------------------------------

impl IValueProvider_Impl for DocumentProvider_Impl {
    fn SetValue(&self, val: &windows::core::PCWSTR) -> Result<()> {
        use windows::Win32::Foundation::E_INVALIDARG;
        if val.is_null() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        // SAFETY: IValueProvider passes a null-terminated UTF-16 string
        // valid for this call. Own it before crossing to the editor.
        let text = String::from_utf16(unsafe { val.as_wide() })
            .map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        request::submit(&self.get_impl().shared, false, |_| {
            AccessibleAction::SetValue(text)
        })
    }

    fn Value(&self) -> Result<BSTR> {
        let text = lock(&self.get_impl().shared).text.clone();
        text.value()
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok((lock(&self.get_impl().shared).read_only()).into())
    }
}

// -- the text range ---------------------------------------------------------

/// The minimal `ITextRangeProvider`: a UTF-16 span over the live snapshot.
///
/// The endpoints are adjusted in place by the movement methods, so the object
/// needs interior mutability: the span is behind a `Mutex` (the windows-rs
/// objects are free-threaded, so a plain `Cell` would be a data race when UIA
/// calls from more than one thread).
#[implement(ITextRangeProvider, ITextRangeProvider2)]
struct TextRange {
    shared: Shared,
    span: Mutex<TextSpan>,
    /// The element this range belongs to.
    element: IRawElementProviderSimple,
}

impl TextRange {
    /// The endpoints of this range.
    fn span(&self) -> TextSpan {
        *self.span.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replace the endpoints.
    fn set_span(&self, span: TextSpan) {
        *self.span.lock().unwrap_or_else(PoisonError::into_inner) = span;
    }

    /// The endpoints of another range created by this provider.
    fn target_span(target: &ITextRangeProvider) -> Result<TextSpan> {
        // Ranges are the only objects handed to clients from this provider:
        // asking a foreign object for our implementation is a type error, not
        // a crash.
        let outer = target.cast_object_ref::<TextRange>()?;
        Ok(outer.get_impl().span())
    }
}

impl ITextRangeProvider_Impl for TextRange_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        let range = self.get_impl();
        Ok(TextRange {
            shared: range.shared.clone(),
            span: Mutex::new(range.span()),
            element: range.element.clone(),
        }
        .into())
    }

    fn Compare(&self, range: Ref<'_, ITextRangeProvider>) -> Result<BOOL> {
        let target = TextRange::target_span(range.ok()?)?;
        Ok((self.get_impl().span() == target).into())
    }

    fn CompareEndpoints(
        &self,
        endpoint: TextPatternRangeEndpoint,
        targetrange: Ref<'_, ITextRangeProvider>,
        targetendpoint: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let target = TextRange::target_span(targetrange.ok()?)?;
        Ok(self.get_impl().span().compare_endpoints(
            endpoint_kind(endpoint),
            target,
            endpoint_kind(targetendpoint),
        ))
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        let range = self.get_impl();
        let text = lock(&range.shared).text.clone();
        let mut span = range.span();
        span = text.expand(span, unit_kind(unit));
        range.set_span(span);
        Ok(())
    }

    fn FindAttribute(
        &self,
        _attributeid: windows::Win32::UI::Accessibility::UIA_TEXTATTRIBUTE_ID,
        _val: &VARIANT,
        _backward: BOOL,
    ) -> Result<ITextRangeProvider> {
        // No formatting model: null with S_OK.
        Err(Error::empty())
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignorecase: BOOL,
    ) -> Result<ITextRangeProvider> {
        let range = self.get_impl();
        let needle = text.to_string();
        let found = {
            let text = lock(&range.shared).text.clone();
            text.find(
                range.span(),
                &needle,
                backward.as_bool(),
                ignorecase.as_bool(),
            )
        };
        let found = found.ok_or_else(Error::empty)?;
        Ok(TextRange {
            shared: range.shared.clone(),
            span: Mutex::new(found),
            element: range.element.clone(),
        }
        .into())
    }

    #[allow(non_upper_case_globals)]
    fn GetAttributeValue(
        &self,
        attributeid: windows::Win32::UI::Accessibility::UIA_TEXTATTRIBUTE_ID,
    ) -> Result<VARIANT> {
        Ok(match attributeid {
            UIA_IsReadOnlyAttributeId => variant_bool(lock(&self.get_impl().shared).read_only()),
            // The contract: an unsupported attribute is the reserved
            // NotSupported value, not an empty variant.
            _ => {
                // SAFETY: the reserved value is a process-wide singleton that
                // UIA owns; the returned reference is handed to the client
                // inside a variant.
                match unsafe { UiaGetReservedNotSupportedValue() } {
                    Ok(value) => variant_unknown(&value),
                    Err(_) => VARIANT::default(),
                }
            }
        })
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        let range = self.get_impl();
        let (rectangles, (x, y)) = {
            let snapshot = lock(&range.shared);
            let bytes = snapshot.text.bytes(range.span());
            (snapshot.viewport.rectangles(bytes), snapshot.origin)
        };
        rectangles_array(&rectangles, (x, y))
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        Ok(self.get_impl().element.clone())
    }

    fn GetText(&self, maxlength: i32) -> Result<BSTR> {
        let range = self.get_impl();
        let text = lock(&range.shared).text.clone();
        text.range_value(range.span(), maxlength)
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        let range = self.get_impl();
        let text = lock(&range.shared).text.clone();
        let mut span = range.span();
        let moved = text.move_span(&mut span, unit_kind(unit), count);
        range.set_span(span);
        Ok(moved)
    }

    fn MoveEndpointByUnit(
        &self,
        endpoint: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let range = self.get_impl();
        let text = lock(&range.shared).text.clone();
        let mut span = range.span();
        let moved = text.move_endpoint(&mut span, endpoint_kind(endpoint), unit_kind(unit), count);
        range.set_span(span);
        Ok(moved)
    }

    fn MoveEndpointByRange(
        &self,
        endpoint: TextPatternRangeEndpoint,
        targetrange: Ref<'_, ITextRangeProvider>,
        targetendpoint: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let target = TextRange::target_span(targetrange.ok()?)?;
        let range = self.get_impl();
        let mut span = range.span();
        span.set_endpoint(
            endpoint_kind(endpoint),
            target.endpoint(endpoint_kind(targetendpoint)),
        );
        range.set_span(span);
        Ok(())
    }

    fn Select(&self) -> Result<()> {
        let range = self.get_impl();
        let span = range.span();
        request::submit(&range.shared, false, |text| {
            AccessibleAction::Select(text.bytes(span))
        })
    }

    fn AddToSelection(&self) -> Result<()> {
        // Single-selection control: multiple selections are not supported.
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn ScrollIntoView(&self, aligntotop: BOOL) -> Result<()> {
        let range = self.get_impl();
        let span = range.span();
        request::submit(&range.shared, false, |text| AccessibleAction::Scroll {
            range: text.bytes(span),
            top: aligntotop.as_bool(),
        })
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        buttons::children(self.get_impl())
    }
}

impl ITextRangeProvider2_Impl for TextRange_Impl {
    fn ShowContextMenu(&self) -> Result<()> {
        let range = self.get_impl();
        let span = range.span();
        request::submit(&range.shared, true, |text| {
            let at = text.bytes(span).start;
            AccessibleAction::Select(at..at)
        })
    }
}

// -- helpers ----------------------------------------------------------------

/// Map a UIA endpoint to the model's.
fn endpoint_kind(endpoint: TextPatternRangeEndpoint) -> RangeEndpoint {
    if endpoint == TextPatternRangeEndpoint_End {
        RangeEndpoint::End
    } else {
        RangeEndpoint::Start
    }
}

/// Map a UIA text unit to the model's.
#[allow(non_upper_case_globals)]
fn unit_kind(unit: TextUnit) -> TextUnitKind {
    match unit {
        TextUnit_Character => TextUnitKind::Character,
        TextUnit_Format => TextUnitKind::Format,
        TextUnit_Word => TextUnitKind::Word,
        TextUnit_Line => TextUnitKind::Line,
        TextUnit_Paragraph => TextUnitKind::Paragraph,
        TextUnit_Page => TextUnitKind::Page,
        TextUnit_Document => TextUnitKind::Document,
        _ => TextUnitKind::Character,
    }
}

/// An empty one-dimensional SAFEARRAY of `element` type.
fn empty_array(element: windows::Win32::System::Variant::VARENUM) -> Result<*mut SAFEARRAY> {
    // SAFETY: the array owns its data; an empty vector is a valid array.
    unsafe {
        let array = SafeArrayCreateVector(element, 0, 0);
        if array.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        Ok(array)
    }
}

/// One `VT_UNKNOWN` SAFEARRAY holding text ranges or selected elements.
///
/// Each range is stored as its `IUnknown` interface pointer: `SafeArrayPutElement`
/// takes its own reference for the array, and the array's destructor releases
/// it (OleAut releases interface-typed elements), so nothing here leaks or
/// double-frees.
fn range_array<T: Interface>(ranges: Vec<T>) -> Result<*mut SAFEARRAY> {
    // SAFETY: the array is created here and destroyed on every failure path;
    // the element pointers stay valid while the array holds them.
    unsafe {
        let array = SafeArrayCreateVector(VT_UNKNOWN, 0, ranges.len() as u32);
        if array.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (index, range) in ranges.into_iter().enumerate() {
            let unknown: IUnknown = match range.cast() {
                Ok(u) => u,
                Err(error) => {
                    let _ = SafeArrayDestroy(array);
                    return Err(error);
                }
            };
            let position = index as i32;
            if let Err(error) =
                SafeArrayPutElement(array, &position, unknown.as_raw() as *const c_void)
            {
                let _ = SafeArrayDestroy(array);
                return Err(error);
            }
        }
        Ok(array)
    }
}

fn rectangles_array(rectangles: &[kern_view::Rect], (x, y): (i32, i32)) -> Result<*mut SAFEARRAY> {
    // SAFETY: each VT_R8 element is initialized from a live f64 and the
    // newly allocated array is destroyed on every failed insertion.
    unsafe {
        let array = SafeArrayCreateVector(VT_R8, 0, (rectangles.len() * 4) as u32);
        if array.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (i, r) in rectangles.iter().enumerate() {
            let values = [
                f64::from(r.x) + f64::from(x),
                f64::from(r.y) + f64::from(y),
                f64::from(r.width),
                f64::from(r.height),
            ];
            for (j, value) in values.iter().enumerate() {
                let pos = (4 * i + j) as i32;
                if let Err(e) = SafeArrayPutElement(array, &pos, (value as *const f64).cast()) {
                    let _ = SafeArrayDestroy(array);
                    return Err(e);
                }
            }
        }
        Ok(array)
    }
}

fn variant_bounds(rect: kern_view::Rect, origin: (i32, i32)) -> VARIANT {
    let Ok(array) = rectangles_array(&[rect], origin) else {
        return VARIANT::default();
    };
    let mut inner = VARIANT_0_0 {
        vt: VT_R8 | VT_ARRAY,
        ..VARIANT_0_0::default()
    };
    inner.Anonymous.parray = array;
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

fn variant_f64(value: f64) -> VARIANT {
    let mut inner = VARIANT_0_0 {
        vt: VT_R8,
        ..VARIANT_0_0::default()
    };
    inner.Anonymous.dblVal = value;
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

/// A `VARIANT` holding an `i32`.
fn variant_i4(value: i32) -> VARIANT {
    let mut inner = VARIANT_0_0 {
        vt: VT_I4,
        ..VARIANT_0_0::default()
    };
    // The type tag matches the union field written (writing a union field is
    // safe; reading it would not be).
    inner.Anonymous.lVal = value;
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

/// A `VARIANT` holding a `bool`.
fn variant_bool(value: bool) -> VARIANT {
    let mut inner = VARIANT_0_0 {
        vt: VT_BOOL,
        ..VARIANT_0_0::default()
    };
    inner.Anonymous.boolVal = if value { VARIANT_TRUE } else { VARIANT_FALSE };
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

/// A `VARIANT` holding a `BSTR`.
fn variant_bstr(value: impl Into<BSTR>) -> VARIANT {
    let mut inner = VARIANT_0_0 {
        vt: VT_BSTR,
        ..VARIANT_0_0::default()
    };
    // The type tag matches the union field written; the BSTR is owned by the
    // variant and freed when the receiver clears it (`ManuallyDrop` keeps
    // Rust from freeing it twice).
    inner.Anonymous.bstrVal = ManuallyDrop::new(value.into());
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

/// A `VARIANT` holding an `IUnknown`.
fn variant_unknown(value: &IUnknown) -> VARIANT {
    let mut inner = VARIANT_0_0 {
        vt: VT_UNKNOWN,
        ..VARIANT_0_0::default()
    };
    inner.Anonymous.punkVal = ManuallyDrop::new(Some(value.clone()));
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(inner),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetUBound};
    use windows::Win32::UI::Accessibility::TextPatternRangeEndpoint_Start;

    use crate::app::Event;

    /// COM initialized for the test thread (tests run on their own threads).
    struct Com(());

    impl Com {
        fn new() -> Self {
            // SAFETY: paired with CoUninitialize in Drop on the same thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            Self(())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: balances the CoInitializeEx of this thread.
            unsafe { CoUninitialize() };
        }
    }

    /// A provider over `text` with the selection `anchor..active`.
    fn provider(text: &str, anchor: usize, active: usize) -> IRawElementProviderSimple {
        let shared = Arc::new(Mutex::new(Published {
            text: Arc::new(AccessibleText::new(&text.into())),
            anchor,
            active,
            focused: true,
            ..Published::default()
        }));
        DocumentProvider { shared }.into()
    }

    #[test]
    fn the_element_identity_is_a_focusable_document() {
        let _com = Com::new();
        let element = provider("hello", 0, 0);
        // SAFETY: the COM object is live (COM initialized above).
        unsafe {
            assert_eq!(
                element.ProviderOptions().unwrap(),
                ProviderOptions_ServerSideProvider
            );
            let name = element.GetPropertyValue(UIA_NamePropertyId).unwrap();
            assert_eq!(name.Anonymous.Anonymous.vt, VT_BSTR);
            assert_eq!(
                name.Anonymous.Anonymous.Anonymous.bstrVal.to_string(),
                crate::a11y::DOCUMENT_NAME
            );
            let control = element.GetPropertyValue(UIA_ControlTypePropertyId).unwrap();
            assert_eq!(control.Anonymous.Anonymous.vt, VT_I4);
            assert_eq!(
                control.Anonymous.Anonymous.Anonymous.lVal,
                crate::a11y::DOCUMENT_CONTROL_TYPE
            );
            let focusable = element
                .GetPropertyValue(UIA_IsKeyboardFocusablePropertyId)
                .unwrap();
            assert_eq!(
                focusable.Anonymous.Anonymous.Anonymous.boolVal,
                VARIANT_TRUE
            );
            // A fragment root: null host provider with S_OK.
            let host = element.HostRawElementProvider();
            assert!(host.is_err());
            assert_eq!(host.unwrap_err().code(), windows::core::HRESULT(0));
            // An unsupported pattern: null with S_OK (not a failure).
            let pattern = element.GetPatternProvider(UIA_PATTERN_ID(12345));
            let error = pattern.unwrap_err();
            assert_eq!(error.code(), windows::core::HRESULT(0));
        }
    }

    #[test]
    fn the_text_pattern_exposes_the_document_and_selection() {
        let _com = Com::new();
        let element = provider("hello world", 6, 6);
        // SAFETY: the COM object is live (COM initialized above).
        unsafe {
            let text: ITextProvider = element
                .GetPatternProvider(UIA_TextPatternId)
                .unwrap()
                .cast()
                .unwrap();
            let document = text.DocumentRange().unwrap();
            assert_eq!(document.GetText(-1).unwrap().to_string(), "hello world");
            assert_eq!(
                text.SupportedTextSelection().unwrap(),
                SupportedTextSelection_Single
            );
            // The selection array holds exactly one range.
            let selection = text.GetSelection().unwrap();
            assert_eq!(SafeArrayGetUBound(selection, 1).unwrap(), 0);
            SafeArrayDestroy(selection).unwrap();
            // A child range is refused as null with S_OK, not as a crash.
            assert!(text.RangeFromChild(&element).is_err());
        }
    }

    #[test]
    fn full_reads_work_inside_the_provider_beyond_64_mib_of_utf16() {
        // Isolate the provider from UI Automation's cross-process channel.
        let _com = Com::new();
        let raw = "한🙂end\n".repeat(5_500_000);
        let element = provider(&raw, 0, 0);
        drop(raw);
        // SAFETY: the COM apartment and all interfaces outlive the calls.
        unsafe {
            let text: ITextProvider = element.cast().unwrap();
            let range = text.DocumentRange().unwrap();
            let expected = 7 * 5_500_000;
            let len = range.GetText(-1).unwrap().len();
            assert_eq!(len, expected);
            let value: IValueProvider = element.cast().unwrap();
            assert_eq!(value.Value().unwrap().len(), expected);
            assert_eq!(
                range
                    .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, -1)
                    .unwrap(),
                -1
            );
            assert_eq!(range.GetText(-1).unwrap().len(), expected - 1);
        }
    }

    #[test]
    fn ranges_read_compare_and_move() {
        let _com = Com::new();
        let shared = Arc::new(Mutex::new(Published {
            text: Arc::new(AccessibleText::new(&"hello world".into())),
            anchor: 0,
            active: 0,
            focused: true,
            ..Published::default()
        }));
        let element = provider("hello world", 0, 0);
        let range = super::range(&shared, element.clone(), TextSpan::new(6, 11));
        let document = super::range(&shared, element, TextSpan::document("hello world"));
        // SAFETY: the ranges are live COM objects (COM initialized above).
        unsafe {
            assert_eq!(range.GetText(-1).unwrap().to_string(), "world");
            assert_eq!(
                range
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_Start,
                        &document,
                        TextPatternRangeEndpoint_Start
                    )
                    .unwrap(),
                1
            );
            assert_eq!(
                range
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_End,
                        &document,
                        TextPatternRangeEndpoint_End
                    )
                    .unwrap(),
                0
            );
            assert!(!range.Compare(&document).unwrap().as_bool());
            assert!(range.Compare(&range.Clone().unwrap()).unwrap().as_bool());
            // A non-degenerate range collapses, moves and expands to one unit.
            assert_eq!(range.Move(TextUnit_Character, -2).unwrap(), -2);
            assert_eq!(range.GetText(-1).unwrap().to_string(), "o");
        }
    }

    #[test]
    fn a_detached_value_pattern_cannot_edit_and_rejects_null_input() {
        let _com = Com::new();
        let element = provider("hello world", 0, 0);
        // SAFETY: the COM object is live (COM initialized above).
        unsafe {
            let value: IValueProvider = element
                .GetPatternProvider(UIA_ValuePatternId)
                .unwrap()
                .cast()
                .unwrap();
            assert_eq!(value.Value().unwrap().to_string(), "hello world");
            assert!(value.IsReadOnly().unwrap().as_bool());
            let set = value.SetValue(windows::core::PCWSTR::null());
            assert!(set.is_err());
            assert_eq!(
                set.unwrap_err().code(),
                windows::Win32::Foundation::E_INVALIDARG
            );
        }
    }

    #[test]
    fn ranges_from_different_providers_compare_by_offsets() {
        let _com = Com::new();
        let shared_a = Arc::new(Mutex::new(Published::default()));
        let shared_b = Arc::new(Mutex::new(Published::default()));
        let a = super::range(&shared_a, provider("", 0, 0), TextSpan::new(2, 4));
        let b = super::range(&shared_b, provider("", 0, 0), TextSpan::new(6, 8));
        // SAFETY: both ranges are live COM objects (COM initialized above).
        unsafe {
            assert_eq!(
                a.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &b,
                    TextPatternRangeEndpoint_Start
                )
                .unwrap(),
                -1
            );
            assert_eq!(
                a.CompareEndpoints(
                    TextPatternRangeEndpoint_End,
                    &b,
                    TextPatternRangeEndpoint_Start
                )
                .unwrap(),
                -1
            );
            assert_eq!(
                b.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &a,
                    TextPatternRangeEndpoint_End
                )
                .unwrap(),
                1
            );
        }
    }

    #[test]
    fn the_selection_range_is_normalized() {
        let _com = Com::new();
        // A backwards selection: the anchor after the head (Shift+Left).
        let element = provider("hello world", 8, 2);
        // SAFETY: the COM object is live (COM initialized above).
        unsafe {
            let text: ITextProvider = element
                .GetPatternProvider(UIA_TextPatternId)
                .unwrap()
                .cast()
                .unwrap();
            let document = text.DocumentRange().unwrap();
            let selection = text.GetSelection().unwrap();
            let index = 0;
            let mut raw: *mut c_void = std::ptr::null_mut();
            SafeArrayGetElement(selection, &index, &mut raw as *mut _ as *mut c_void).unwrap();
            // The array element is the range's IUnknown: QI it for the
            // interface (the identity pointer is not the range vtable).
            let unknown = IUnknown::from_raw(raw);
            let range: ITextRangeProvider = unknown.cast().unwrap();
            // Ordered 2..8: the start is the lower end, not the caret (8).
            let prefix = document.Clone().unwrap();
            prefix
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    &range,
                    TextPatternRangeEndpoint_Start,
                )
                .unwrap();
            assert_eq!(prefix.GetText(-1).unwrap().to_string(), "he");
            assert_eq!(range.GetText(-1).unwrap().to_string(), "llo wo");
            SafeArrayDestroy(selection).unwrap();
        }
    }

    #[test]
    fn screen_geometry_and_value_subscriptions_follow_the_live_document() {
        let _com = Com::new();
        let mut app = App::from_text(
            MockMetrics::monospace(),
            &"한🙂A\n\n".repeat(250),
            400.,
            128.,
        );
        let mut host = A11yHost::default();
        host.set_origin(100, 200);
        let element = host.root_provider(&app).unwrap();
        let provider: ITextProvider = element.cast().unwrap();
        let events: IRawElementProviderAdviseEvents = element.cast().unwrap();
        let shared = host.bridge.as_ref().unwrap().shared.clone();
        // SAFETY: COM is initialized on this thread, the providers and
        // returned arrays remain live until their last read.
        unsafe {
            let doc = provider.DocumentRange().unwrap();
            let bounds = doc.GetBoundingRectangles().unwrap();
            let count = SafeArrayGetUBound(bounds, 1).unwrap() + 1;
            assert!(count > 0 && count % 4 == 0 && count < 250 * 4);
            let mut xy = [0f64; 2];
            for (i, value) in xy.iter_mut().enumerate() {
                SafeArrayGetElement(bounds, &(i as i32), (value as *mut f64).cast()).unwrap();
            }
            SafeArrayDestroy(bounds).unwrap();
            assert!(xy[0] >= 100. && xy[1] >= 200.);
            let at = provider
                .RangeFromPoint(UiaPoint {
                    x: xy[0],
                    y: xy[1] + 1.,
                })
                .unwrap();
            assert_eq!(
                at.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &doc,
                    TextPatternRangeEndpoint_Start
                )
                .unwrap(),
                0
            );
            assert_eq!(doc.GetText(2).unwrap().to_string(), "한🙂");
            events
                .AdviseEventAdded(UIA_AutomationPropertyChangedEventId, std::ptr::null())
                .unwrap();
            app.handle(Event::Text("!".into()));
            let notification = host.publish(&app).unwrap();
            let (old, new) = notification.value.unwrap();
            assert_eq!(old.read(TextSpan::new(0, 1), -1), "한");
            assert_eq!(new.read(TextSpan::new(0, 1), -1), "!");
            events
                .AdviseEventRemoved(UIA_AutomationPropertyChangedEventId, std::ptr::null())
                .unwrap();
            app.handle(Event::Text("?".into()));
            assert!(host.publish(&app).unwrap().value.is_none());
            app.state_mut().scroll_to(f32::INFINITY);
            assert!(host.publish(&app).is_none());
            assert!(lock(&shared).viewport.visible().start > 0);
        }
    }

    #[test]
    fn picker_focus_hit_testing_and_identity_follow_the_painted_window() {
        use windows::Win32::UI::Accessibility::{
            NavigateDirection_FirstChild as First, NavigateDirection_LastChild as Last,
            NavigateDirection_NextSibling as Next, UIA_E_ELEMENTNOTAVAILABLE,
        };
        let _com = Com::new();
        let mut app = App::from_text(
            MockMetrics::monospace(),
            "# A\n\n## B\n\n## B\n",
            440.,
            260.,
        );
        let mut host = A11yHost::default();
        host.set_origin(-998, 475);
        let element = host.root_provider(&app).unwrap();
        let doc: IRawElementProviderFragment = element.cast().unwrap();
        let root: IRawElementProviderFragmentRoot = element.cast().unwrap();
        app.handle(Event::Focus(true));
        app.handle(Event::OutlineRequested);
        assert!(host.publish(&app).unwrap().picker.is_some());
        assert!(host.publish(&app).is_none());
        // SAFETY: initialized COM on this thread. Every returned runtime
        // array is consumed here and destroyed before returning.
        unsafe {
            let id = |node: &IRawElementProviderFragment| {
                let array = node.GetRuntimeId().unwrap();
                assert_eq!(SafeArrayGetVartype(array).unwrap(), VT_I4);
                let mut values = [0i32; 6];
                assert_eq!(SafeArrayGetUBound(array, 1).unwrap(), 5);
                for (n, value) in values.iter_mut().enumerate() {
                    SafeArrayGetElement(array, &(n as i32), std::ptr::from_mut(value).cast())
                        .unwrap();
                }
                SafeArrayDestroy(array).unwrap();
                values
            };
            let query = doc.Navigate(First).unwrap();
            assert_eq!(id(&root.GetFocus().unwrap()), id(&query));
            let list = query.Navigate(Next).unwrap();
            let second = list.Navigate(First).unwrap().Navigate(Next).unwrap();
            let third = list.Navigate(Last).unwrap();
            assert_ne!(
                id(&second),
                id(&third),
                "duplicate heading titles must stay distinct"
            );
            let paint = app.paint_plan().overlay.unwrap();
            let row = &paint.rows[1];
            let rect = second.BoundingRectangle().unwrap();
            assert!((rect.top - f64::from(row.y) - 475.).abs() < 0.01);
            assert!((rect.left - f64::from(paint.rect.x) + 998.).abs() < 0.01);
            let hit = root
                .ElementProviderFromPoint(rect.left + 8., rect.top + rect.height * 0.5)
                .unwrap();
            assert_eq!(id(&hit), id(&second));

            app.handle(Event::OverlaySelect {
                position: 1,
                activate: false,
            });
            host.publish(&app).unwrap();
            assert_eq!(id(&root.GetFocus().unwrap()), id(&second));
            app.handle(Event::OverlayQueryChanged("B".into()));
            host.publish(&app).unwrap();
            assert_eq!(id(&root.GetFocus().unwrap()), id(&query));
            assert_eq!(id(&list.Navigate(First).unwrap()), id(&second));
            assert_eq!(id(&list.Navigate(Last).unwrap()), id(&third));
            app.handle(Event::OverlayCancel);
            host.publish(&app).unwrap();
            app.handle(Event::OutlineRequested);
            host.publish(&app).unwrap();
            let fresh = doc.Navigate(Last).unwrap().Navigate(Last).unwrap();
            assert_ne!(id(&fresh), id(&third));
            assert_eq!(
                third.BoundingRectangle().unwrap_err().code(),
                HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)
            );
            drop(host);
            assert!(fresh.BoundingRectangle().is_err());
        }
    }

    #[test]
    fn publishing_reports_changes_without_delivering_them() {
        let _com = Com::new();
        let mut app = App::from_text(MockMetrics::monospace(), "hello", 400.0, 240.0);
        let mut host = A11yHost::default();
        // No client has asked for the provider: nothing is published.
        assert!(host.publish(&app).is_none());
        let element = host.root_provider(&app).expect("the provider is created");
        // SAFETY: the element is a live COM object.
        assert_eq!(
            unsafe { element.ProviderOptions().unwrap() },
            ProviderOptions_ServerSideProvider
        );
        // Nothing changed since the provider was created.
        assert!(host.publish(&app).is_none());
        // An edit publishes the new text and a text change...
        app.state_mut().set_caret(kern_view::Caret::before(5));
        app.handle(Event::Text("!".into()));
        let notification = host.publish(&app).expect("the edit is published");
        assert!(notification.changes.text);
        let shared = &host.bridge.as_ref().unwrap().shared;
        assert!(notification.value.is_none());
        assert!(lock(shared).text.buffer.eq_str("hello!"));
        // Delivering it is a separate step (A11yNotification::raise), never
        // part of publish - the test cannot raise here: the provider is not
        // connected to the UIA core in a unit test.
        // A caret move publishes a selection change.
        app.handle(Event::Key(KeyEvent {
            key: Key::Left,
            modifiers: Modifiers::default(),
        }));
        let notification = host.publish(&app).expect("the move is published");
        assert!(notification.changes.selection);
        assert!(!notification.changes.text);
        // Loss of focus is a focus change, announced as a property change
        // rather than a focus event (the element did not become focused).
        app.handle(Event::Focus(false));
        let notification = host.publish(&app).expect("the focus change is published");
        assert!(notification.changes.focus);
        assert!(!notification.focused);
        // Nothing changes twice: the same state publishes nothing.
        assert!(host.publish(&app).is_none());
    }
}
