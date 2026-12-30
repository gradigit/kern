//! Check the native control tree from outside the editor. In particular,
//! an edit's accessible name must still identify it once it has a value.
use windows::core::Result;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern, TreeScope_Children,
    UIA_ComboBoxControlTypeId as COMBO, UIA_EditControlTypeId as EDIT,
    UIA_ListControlTypeId as LIST, UIA_ValuePatternId,
};

pub(super) fn check(uia: &IUIAutomation, root: &IUIAutomationElement, group: &str) -> Result<()> {
    let expected = match group {
        "find" => vec![
            ("1001", "Find", EDIT, Some("first")),
            ("1002", "Replace", EDIT, Some("next")),
        ],
        "link" => vec![
            ("2101", "Text", EDIT, Some("Label")),
            ("2102", "Address", EDIT, Some("https://example.org")),
        ],
        "image" => vec![
            ("2101", "Description", EDIT, Some("An image")),
            ("2102", "Path", EDIT, Some("Photos/My picture.png")),
        ],
        "settings" => vec![
            ("2201", "Categories", LIST, None),
            ("2301", "Color theme", COMBO, None),
            ("2304", "Font family", COMBO, None),
            ("2307", "Font size", COMBO, None),
        ],
        "attachments" => vec![
            ("2505", "CLI command", EDIT, None),
            ("2507", "Puppeteer JSON", EDIT, None),
        ],
        _ => panic!("unknown control test"),
    };
    // SAFETY: the probe owns its COM apartment, root and child references.
    unsafe {
        let controls = root.FindAll(TreeScope_Children, &uia.CreateTrueCondition()?)?;
        let mut found = Vec::new();
        for i in 0..controls.Length()? {
            let field = controls.GetElement(i)?;
            let id = field.CurrentAutomationId()?.to_string();
            let Some((_, label, kind, content)) = expected.iter().find(|item| item.0 == id) else {
                continue;
            };
            let name = field.CurrentName()?.to_string();
            println!("Field={id} Name={name}");
            assert_eq!(field.CurrentControlType()?, *kind);
            assert_eq!(name, *label);
            if *kind == EDIT {
                // The stock Win32 proxy may derive a Name without returning
                // a separate LabeledBy element (S_OK with a null pointer).
                match field.CurrentLabeledBy() {
                    Ok(caption) => assert_eq!(caption.CurrentName()?.to_string(), *label),
                    Err(e) if e.code().is_ok() => println!("No separate caption for {id}"),
                    Err(e) => return Err(e),
                }
            }
            let bounds = field.CurrentBoundingRectangle()?;
            assert!(bounds.right > bounds.left && bounds.bottom > bounds.top);
            if let Some(want) = content {
                assert!(field.CurrentIsKeyboardFocusable()?.as_bool());
                let value: IUIAutomationValuePattern =
                    field.GetCurrentPatternAs(UIA_ValuePatternId)?;
                assert!(!value.CurrentIsReadOnly()?.as_bool());
                assert!(value.CurrentValue()? == *want, "Unexpected {label} value");
            }
            found.push(id);
        }
        for (id, label, _, _) in expected {
            assert_eq!(
                found.iter().filter(|n| n.as_str() == id).count(),
                1,
                "Missing or duplicate {label}"
            );
        }
    }
    println!("Controls={group}");
    Ok(())
}
