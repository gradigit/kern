//! Listen only below the disposable editor. Count notifications without
//! querying the provider from a callback or storing document contents.
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Arc,
};
use std::time::{Duration, Instant};
use std::{ffi::c_void, mem::ManuallyDrop};
use windows::core::{Interface, Result};
use windows::Win32::UI::Accessibility::*;
use windows::{
    core::{implement, Ref},
    Win32::System::{Com::SAFEARRAY, Variant::VARIANT},
};
use windows_core::{interface, IUnknown, IUnknownImpl, IUnknown_Vtbl, HRESULT};

// COM owns the [in] value. windows 0.61.3's generated implementation
// adapter takes VARIANT by value, then drops the caller's copy after the
// handler returns. That releases BSTRs and SAFEARRAYs still owned by UIA.
// Use the same COM layout with a borrowed payload at the callback boundary.
#[interface("40cd37d4-c756-4b0c-8c6f-bddfeeb13b50")]
unsafe trait IBorrowedPropertyHandler: IUnknown {
    fn handle_property_changed_event(
        &self,
        sender: *mut c_void,
        property: UIA_PROPERTY_ID,
        value: ManuallyDrop<VARIANT>,
    ) -> HRESULT;
}

const _: () = assert!(
    IBorrowedPropertyHandler::IID.to_u128()
        == IUIAutomationPropertyChangedEventHandler::IID.to_u128()
);

#[derive(Default)]
struct Counts {
    selection: AtomicUsize,
    invoked: AtomicUsize,
    values: AtomicUsize,
    lists: AtomicUsize,
    toggles: AtomicUsize,
    moves: AtomicUsize,
}

#[implement(
    IUIAutomationEventHandler,
    IUIAutomationStructureChangedEventHandler,
    IBorrowedPropertyHandler
)]
struct Listener(Arc<Counts>);

impl IUIAutomationEventHandler_Impl for Listener_Impl {
    fn HandleAutomationEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        id: UIA_EVENT_ID,
    ) -> Result<()> {
        if id == UIA_SelectionItem_ElementSelectedEventId {
            self.get_impl().0.selection.fetch_add(1, Relaxed);
        } else if id == UIA_Invoke_InvokedEventId {
            self.get_impl().0.invoked.fetch_add(1, Relaxed);
        }
        Ok(())
    }
}
impl IUIAutomationStructureChangedEventHandler_Impl for Listener_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime: *const SAFEARRAY,
    ) -> Result<()> {
        if kind == StructureChangeType_ChildrenInvalidated {
            self.get_impl().0.lists.fetch_add(1, Relaxed);
        }
        Ok(())
    }
}
impl IBorrowedPropertyHandler_Impl for Listener_Impl {
    unsafe fn handle_property_changed_event(
        &self,
        _sender: *mut c_void,
        id: UIA_PROPERTY_ID,
        _value: ManuallyDrop<VARIANT>,
    ) -> HRESULT {
        if id == UIA_ValueValuePropertyId {
            self.get_impl().0.values.fetch_add(1, Relaxed);
        } else if id == UIA_ToggleToggleStatePropertyId {
            self.get_impl().0.toggles.fetch_add(1, Relaxed);
        } else if id == UIA_BoundingRectanglePropertyId {
            self.get_impl().0.moves.fetch_add(1, Relaxed);
        }
        HRESULT(0)
    }
}

pub(super) struct Subscription {
    uia: IUIAutomation,
    counts: Arc<Counts>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: this probe created its own UIA client and is still on
        // the same COM apartment that subscribed to these events.
        unsafe {
            let _ = self.uia.RemoveAllEventHandlers();
        }
    }
}

impl Subscription {
    pub(super) fn new(uia: &IUIAutomation, el: &IUIAutomationElement) -> Result<Self> {
        Self::subscribe(uia, el, TreeScope_Subtree, &[UIA_ValueValuePropertyId])
    }

    pub(super) fn tasks(uia: &IUIAutomation, el: &IUIAutomationElement) -> Result<Self> {
        Self::subscribe(
            uia,
            el,
            // The native editor HWND moves too. Only a child notification
            // proves that the rendered controls published their new bounds.
            TreeScope_Children,
            &[
                UIA_ToggleToggleStatePropertyId,
                UIA_BoundingRectanglePropertyId,
            ],
        )
    }

    fn subscribe(
        uia: &IUIAutomation,
        el: &IUIAutomationElement,
        scope: TreeScope,
        properties: &[UIA_PROPERTY_ID],
    ) -> Result<Self> {
        let sub = Self {
            uia: uia.clone(),
            counts: Arc::default(),
        };
        let selection: IUIAutomationEventHandler = Listener(sub.counts.clone()).into();
        let structure: IUIAutomationStructureChangedEventHandler = selection.cast()?;
        let prop: IUIAutomationPropertyChangedEventHandler = selection.cast()?;
        // SAFETY: UIA owns the callback interfaces until removed on Drop.
        unsafe {
            uia.AddAutomationEventHandler(
                UIA_SelectionItem_ElementSelectedEventId,
                el,
                TreeScope_Subtree,
                None,
                &selection,
            )?;
            uia.AddAutomationEventHandler(
                UIA_Invoke_InvokedEventId,
                el,
                TreeScope_Subtree,
                None,
                &selection,
            )?;
            uia.AddPropertyChangedEventHandlerNativeArray(el, scope, None, &prop, properties)?;
            uia.AddStructureChangedEventHandler(el, TreeScope_Subtree, None, &structure)?;
        }
        Ok(sub)
    }

    fn wait(&self, name: &str, counter: &AtomicUsize, expected: usize) {
        let start = Instant::now();
        while counter.load(Relaxed) < expected && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let count = counter.load(Relaxed);
        println!("{name}={count}");
        assert!(count >= expected, "missing {name} notification");
    }

    pub(super) fn toggled(&self) {
        self.wait("Tasks.Toggled", &self.counts.toggles, 1);
    }

    pub(super) fn moved(&self) {
        self.wait("Tasks.Moved", &self.counts.moves, 1);
    }

    pub(super) fn invoked(&self) {
        self.wait("Picker.Invoked", &self.counts.invoked, 2);
    }

    pub(super) fn verify(&self) {
        let events = || {
            [
                self.counts.selection.load(Relaxed),
                self.counts.values.load(Relaxed),
                self.counts.lists.load(Relaxed),
            ]
        };
        let start = Instant::now();
        while events().contains(&0) && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let counts = events();
        println!(
            "Picker.Events selection={} filter={} structure={}",
            counts[0], counts[1], counts[2]
        );
        assert!(!counts.contains(&0), "missing UIA event");
    }
}
