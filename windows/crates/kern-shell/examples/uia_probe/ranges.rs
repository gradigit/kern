//! Validate the complete cross-process text against an isolated fixture.
//! The report contains only sizes and error codes, never the source text.

use windows::core::{Result, BSTR};
use windows::Win32::UI::Accessibility::{
    IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, TextUnit_Character,
};

pub(super) fn chunks(doc: &IUIAutomationTextRange, mut check: impl FnMut(&[u16])) -> Result<usize> {
    // SAFETY: the caller retains the COM apartment and the range. Only a
    // private clone is advanced, leaving the selection and document alone.
    unsafe {
        let part = doc.Clone()?;
        part.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            doc,
            TextPatternRangeEndpoint_Start,
        )?;
        let mut len = 0;
        loop {
            let n =
                part.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1 << 20)?;
            if n == 0 {
                return Ok(len);
            }
            let slice = part.GetText(-1)?;
            assert!(n > 0 && slice.len() >= n as usize);
            check(&slice);
            len += slice.len();
            part.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                &part,
                TextPatternRangeEndpoint_End,
            )?;
        }
    }
}

pub(super) fn verify(
    doc: &IUIAutomationTextRange,
    value: &IUIAutomationValuePattern,
    path: &std::path::Path,
) -> Result<String> {
    let bytes = std::fs::read(path).expect("read the isolated benchmark fixture");
    let expected = kern_shell::encoding::decode_file_owned(bytes).0.text;
    let mut units = expected.encode_utf16();
    let mut checked = 0;
    let len = chunks(doc, |part| {
        for &unit in part {
            assert!(
                units.next() == Some(unit),
                "mismatch at UTF-16 offset {checked}"
            );
            checked += 1;
        }
    })?;
    assert!(units.next().is_none(), "range ended early at {len}");
    assert_eq!(checked, len);
    let mut entries = vec![format!("chunks={checked}")];
    // SAFETY: both interfaces belong to this probe and the caller's COM
    // apartment remains active. Probe the same text with bounded prefixes
    // and both whole-value APIs. A transport error is reported separately
    // from a successful API call that returned incorrect text.
    unsafe {
        for limit in [1, 2, 4, 5, 6, 7, 8, 10, 12, 15, 16, 24, 32].map(|n| n << 20) {
            if limit >= len {
                break;
            }
            let result = compare(&expected, limit, doc.GetText(limit as i32));
            entries.push(format!("{limit}={result}"));
        }
        entries.push(format!("text={}", compare(&expected, len, doc.GetText(-1))));
        entries.push(format!(
            "value={}",
            compare(&expected, len, value.CurrentValue())
        ));
    }
    Ok(entries.join(" "))
}

fn compare(expected: &str, requested: usize, read: Result<BSTR>) -> String {
    let value = match read {
        Ok(data) => data,
        Err(error) => return format!("{:#x}", error.code().0),
    };
    let mut units = expected.encode_utf16();
    assert!(
        value.len() >= requested,
        "short read of {} for {requested}",
        value.len()
    );
    assert!(
        value[..requested].iter().all(|&u| units.next() == Some(u)),
        "incorrect range text"
    );
    // Kern completes the last surrogate pair when a limit splits one.
    if requested > 0 && matches!(value.get(requested - 1), Some(0xd800..=0xdbff)) {
        assert_eq!(value.len(), requested + 1);
        assert!(Some(value[requested]) == units.next());
    } else {
        assert_eq!(value.len(), requested);
    }
    "ok".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_supports_empty_and_embedded_null_and_completes_pairs() {
        for (limit, expected) in [
            (0, ""),
            (2, "a\0"),
            (3, "a\0🙂"),
            (4, "a\0🙂"),
            (5, "a\0🙂z"),
        ] {
            assert_eq!(compare("a\0🙂z", limit, Ok(expected.into())), "ok");
        }
    }

    #[test]
    #[should_panic(expected = "incorrect range text")]
    fn compare_rejects_equal_length_corruption() {
        compare("abcabc", 6, Ok("acbabc".into()));
    }
}
