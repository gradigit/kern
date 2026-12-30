//! Exercise real window messages with thread-private wheel preferences.
use super::*;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;

fn wparam(delta: i16, keys: usize) -> WPARAM {
    ((delta as u16 as usize) << 16) | keys
}

#[test]
fn wheel_accumulates_fractional_lines_and_uses_the_same_page_as_the_scrollbar() {
    let window = Window::new("KernVerticalWheel");
    window.show_offscreen();
    let hwnd = window.0;
    // SAFETY: only this thread's disposable editor receives the messages.
    unsafe {
        let line = with_host(hwnd, |h| {
            h.app.handle(Event::Text("Word\n\n".repeat(250)));
            h.app.handle(Event::ScrollBar(ScrollBarEvent::Top));
            h.app.state().metrics().line_height()
        })
        .unwrap();
        let y = || with_host(hwnd, |h| h.app.state().scroll()).unwrap();
        let wheel = |delta| {
            SendMessageW(hwnd, WM_MOUSEWHEEL, wparam(delta, 0), 0);
        };
        wheel::set_for_test(0, 1);
        wheel(-120);
        assert_eq!(y(), 0.);
        wheel::set_for_test(5, 1);
        wheel(-30);
        assert!((y() - 1.25 * line).abs() < 0.01);
        wheel(-90);
        assert!((y() - 5. * line).abs() < 0.01);
        wheel(120);
        assert!(y().abs() < 0.01);
        dispatch(hwnd, Event::ScrollBar(ScrollBarEvent::PageDown));
        let page = y();
        assert!(page > line * 5.);
        dispatch(hwnd, Event::ScrollBar(ScrollBarEvent::Top));
        wheel::set_for_test(u32::MAX, 1);
        wheel(-120);
        assert_eq!(y(), page);
        wheel(60);
        assert_eq!(y(), page / 2.);
        wheel::settings_changed();
    }
}

#[test]
fn both_table_wheel_gestures_honor_horizontal_units_and_preserve_the_document() {
    let window = Window::new("KernHorizontalWheel");
    window.show_offscreen();
    let hwnd = window.0;
    let text = format!(
        "|Column|Two|\n|---|---|\n|{}|tail|\n\n{}",
        "long words ".repeat(42),
        "paragraph\n\n".repeat(160)
    );
    let at = text.find("tail").unwrap();
    // SAFETY: no OS setting is written and no pointer is moved.
    unsafe {
        let (block, mut point, unit) = with_host(hwnd, |h| {
            let mut config = h.app.config().clone();
            config.horizontal_tables = true;
            h.app.handle(Event::SettingsChanged(config));
            h.app.handle(Event::Text(text));
            h.app.state_mut().set_caret(kern_view::Caret::before(0));
            h.app.handle(Event::ScrollBar(ScrollBarEvent::Top));
            let state = h.app.state();
            let layout = state.layout();
            let block = layout.block_at_source(at).unwrap();
            let view = layout.table_viewport(block).unwrap();
            let y = state.line_y(layout.caret_rect(at).unwrap().y) + 3.;
            (
                block,
                POINT {
                    x: view.left.round() as i32 + 6,
                    y: y.round() as i32,
                },
                state.metrics().advance('0'),
            )
        })
        .unwrap();
        assert_ne!(ClientToScreen(hwnd, &mut point), 0);
        let screen = ((point.y as u16 as isize) << 16) | point.x as u16 as isize;
        let x = || {
            with_host(hwnd, |h| {
                assert_eq!(h.app.state().scroll(), 0.);
                h.app.state().layout().table_viewport(block).unwrap().offset
            })
            .unwrap()
        };
        assert_eq!(x(), 0.);
        wheel::set_for_test(3, 0);
        SendMessageW(hwnd, WM_MOUSEHWHEEL, wparam(120, 0), screen);
        SendMessageW(hwnd, WM_MOUSEWHEEL, wparam(-120, 4), screen);
        assert_eq!(x(), 0.);
        wheel::set_for_test(0, 4);
        SendMessageW(hwnd, WM_MOUSEHWHEEL, wparam(60, 0), screen);
        assert!((x() - unit * 2.).abs() < 0.01);
        SendMessageW(hwnd, WM_MOUSEWHEEL, wparam(-60, 4), screen);
        assert!((x() - unit * 4.).abs() < 0.01);
        SendMessageW(hwnd, WM_MOUSEHWHEEL, wparam(-120, 0), screen);
        assert!(x() < 0.01);
        wheel::settings_changed();
    }
}
