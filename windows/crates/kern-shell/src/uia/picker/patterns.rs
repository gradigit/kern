//! Pattern calls run on UIA's schedule. Validate the element against the
//! same view used for the answer. Queued actions revalidate at dispatch.
use super::*;
use windows::{core::PCWSTR, Win32::Foundation::E_INVALIDARG};

impl PickerNode {
    fn list(&self) -> Result<View> {
        let (v, p) = self.view()?;
        (p == Part::List).then_some(v).ok_or_else(invalid)
    }

    fn row(&self) -> Result<(View, Part, usize)> {
        let (v, p) = self.view()?;
        let Part::Item { hint, .. } = p else {
            return Err(invalid());
        };
        Ok((v, p, hint))
    }

    fn query(&self) -> Result<View> {
        let (v, p) = self.view()?;
        (p == Part::Query).then_some(v).ok_or_else(invalid)
    }

    fn scroll(&self, v: View, start: usize) -> Result<()> {
        if v.start == start {
            return Ok(());
        }
        // The wheel, Page keys and painted viewport all follow selection.
        let position = if start == 0 {
            0
        } else if start == v.max_start() {
            v.list.len() - 1
        } else {
            start + v.count / 2
        };
        let part = v.row(position).ok_or_else(invalid)?;
        request::picker(&self.shared, v.key(part), Action::Select)
    }
}

impl IValueProvider_Impl for PickerNode_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        if value.is_null() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let this = self.get_impl();
        this.query()?;
        // SAFETY: UIA supplies a terminated UTF-16 string valid for this call.
        let s = String::from_utf16(unsafe { value.as_wide() })
            .map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        this.act(Action::Filter(s))
    }
    fn Value(&self) -> Result<BSTR> {
        Ok(self.get_impl().query()?.list.query().into())
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        self.get_impl().query()?;
        Ok(false.into())
    }
}

impl ISelectionProvider_Impl for PickerNode_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let this = self.get_impl();
        match this.list()?.selected() {
            Some(part) => range_array(vec![this.sibling(part)]),
            None => empty_array(VT_UNKNOWN),
        }
    }
    fn CanSelectMultiple(&self) -> Result<BOOL> {
        self.get_impl().list()?;
        Ok(false.into())
    }
    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok((!self.get_impl().list()?.list.is_empty()).into())
    }
}

impl ISelectionItemProvider_Impl for PickerNode_Impl {
    fn Select(&self) -> Result<()> {
        let this = self.get_impl();
        this.row()?;
        this.act(Action::Select)
    }
    fn AddToSelection(&self) -> Result<()> {
        if self.IsSelected()?.as_bool() {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        if self.IsSelected()?.as_bool() {
            Err(invalid())
        } else {
            Ok(())
        }
    }
    fn IsSelected(&self) -> Result<BOOL> {
        let (v, part, _) = self.get_impl().row()?;
        Ok((v.selected() == Some(part)).into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let this = self.get_impl();
        this.row()?;
        Ok(this.sibling(Part::List))
    }
}

impl IInvokeProvider_Impl for PickerNode_Impl {
    fn Invoke(&self) -> Result<()> {
        let this = self.get_impl();
        this.row()?;
        this.act(Action::Invoke)
    }
}

impl IScrollItemProvider_Impl for PickerNode_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        let this = self.get_impl();
        let (v, _, hint) = this.row()?;
        if v.visible(hint) {
            Ok(())
        } else if v.count == 0 {
            Err(invalid())
        } else {
            this.act(Action::Select)
        }
    }
}

impl View {
    fn max_start(&self) -> usize {
        if self.count == 0 {
            0
        } else {
            self.list.len().saturating_sub(self.count)
        }
    }

    pub(super) fn percent(&self) -> f64 {
        if self.max_start() == 0 {
            UIA_ScrollPatternNoScroll
        } else {
            100.0 * self.start as f64 / self.max_start() as f64
        }
    }
}

impl IScrollProvider_Impl for PickerNode_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        let this = self.get_impl();
        let v = this.list()?;
        if horizontal != ScrollAmount_NoAmount {
            return Err(invalid());
        }
        if vertical == ScrollAmount_NoAmount {
            return Ok(());
        }
        if v.max_start() == 0 {
            return Err(invalid());
        }
        let start = match vertical {
            ScrollAmount_LargeDecrement => v.start.saturating_sub(v.count),
            ScrollAmount_LargeIncrement => v.start + v.count,
            ScrollAmount_SmallDecrement => v.start.saturating_sub(1),
            ScrollAmount_SmallIncrement => v.start + 1,
            _ => return Err(Error::from_hresult(E_INVALIDARG)),
        }
        .min(v.max_start());
        this.scroll(v, start)
    }
    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        let this = self.get_impl();
        let v = this.list()?;
        if horizontal != UIA_ScrollPatternNoScroll {
            return Err(invalid());
        }
        if vertical == UIA_ScrollPatternNoScroll {
            return Ok(());
        }
        if !(0.0..=100.0).contains(&vertical) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        if v.max_start() == 0 {
            return Err(invalid());
        }
        let start = (vertical * v.max_start() as f64 / 100.).round() as usize;
        this.scroll(v, start)
    }
    fn HorizontalScrollPercent(&self) -> Result<f64> {
        self.get_impl().list()?;
        Ok(UIA_ScrollPatternNoScroll)
    }
    fn HorizontalViewSize(&self) -> Result<f64> {
        self.get_impl().list()?;
        Ok(100.0)
    }
    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        self.get_impl().list()?;
        Ok(false.into())
    }
    fn VerticalScrollPercent(&self) -> Result<f64> {
        Ok(self.get_impl().list()?.percent())
    }
    fn VerticalViewSize(&self) -> Result<f64> {
        let v = self.get_impl().list()?;
        Ok(if v.max_start() == 0 {
            100.0
        } else {
            100.0 * v.count as f64 / v.list.len() as f64
        })
    }
    fn VerticallyScrollable(&self) -> Result<BOOL> {
        Ok((self.get_impl().list()?.max_start() > 0).into())
    }
}
