//! Listen only below the disposable editor. Count notifications without
//! querying the provider from a callback or storing document contents.
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Arc,
};
use windows::{
    core::{implement, Ref},
    Win32::System::{Com::SAFEARRAY, Variant::VARIANT},
};
use windows_core::IUnknownImpl;

#[derive(Default)]
struct Counts {
    selection: AtomicUsize,
    invoked: AtomicUsize,
    values: AtomicUsize,
    lists: AtomicUsize,
}

#[implement(
    IUIAutomationEventHandler,
    IUIAutomationStructureChangedEventHandler,
    IUIAutomationPropertyChangedEventHandler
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
impl IUIAutomationPropertyChangedEventHandler_Impl for Listener_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        id: UIA_PROPERTY_ID,
        _value: &VARIANT,
    ) -> Result<()> {
        if id == UIA_ValueValuePropertyId {
            self.get_impl().0.values.fetch_add(1, Relaxed);
        }
        Ok(())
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
            uia.AddPropertyChangedEventHandlerNativeArray(
                el,
                TreeScope_Subtree,
                None,
                &prop,
                &[UIA_ValueValuePropertyId],
            )?;
            uia.AddStructureChangedEventHandler(el, TreeScope_Subtree, None, &structure)?;
        }
        Ok(sub)
    }

    pub(super) fn invoked(&self) {
        let count = || self.counts.invoked.load(Relaxed);
        let start = Instant::now();
        while count() < 2 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("Picker.Invoked={}", count());
        assert!(count() >= 2, "missing command or heading activation event");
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
