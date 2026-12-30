//! Image widgets end to end through the headless app: a local PNG paints into
//! its widget cell, failures paint the placeholder, tall images reserve height
//! and the shared store is decoded once.

mod common;

use std::path::Path;

use common::scratch;
use kern_shell::{App, Event, ImageMetrics, ImageStore, LinePaint};
use kern_view::MockMetrics;

/// Standard CRC-32 (PNG's chunk checksum).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Append one PNG chunk (`length type data crc`).
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// A minimal 8-bit RGBA PNG (filter 0 rows, zlib-compressed IDAT).
fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * row..(y + 1) * row]);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A solid `width` x `height` image of one color, written to `dir/name`.
fn write_image(
    dir: &Path,
    name: &str,
    width: u32,
    height: u32,
    color: [u8; 4],
) -> std::path::PathBuf {
    let pixels: Vec<u8> = color
        .iter()
        .copied()
        .cycle()
        .take(width as usize * height as usize * 4)
        .collect();
    let path = dir.join(name);
    std::fs::write(&path, encode_png(width, height, &pixels)).expect("write png");
    path
}

/// An app over `text` with an image store rooted at `dir`.
fn app_with_images(text: &str, dir: &Path) -> (App<ImageMetrics<MockMetrics>>, ImageStore) {
    let store = ImageStore::new();
    store.set_document_dir(Some(dir.to_path_buf()));
    // The app's viewport is 400 wide with no readable column: scale images to
    // exactly the column the layout will use.
    store.set_max_width(400.0);
    let metrics = ImageMetrics::new(MockMetrics::monospace(), store.clone());
    let app = App::from_text(metrics, text, 400.0, 200.0).with_image_store(store.clone());
    (app, store)
}

fn line_with_image(plan: &kern_shell::PaintPlan) -> &LinePaint {
    plan.lines
        .iter()
        .find(|line| !line.images.is_empty())
        .expect("a line paints an image")
}

/// A scratch directory for one test, created under cargo's target tmp dir.
fn image_dir(name: &str) -> std::path::PathBuf {
    let dir = scratch(name);
    std::fs::create_dir_all(&dir).expect("create image dir");
    dir
}

#[test]
fn saving_after_scrolling_does_not_reflow_or_pull_the_page_back_to_the_caret() {
    let dir = image_dir("images-save-scroll");
    let (mut app, store) = app_with_images("", &dir);
    app.open_text(dir.join("long.md"), &"paragraph\n\n".repeat(150));
    app.handle(Event::Resize {
        width: 320.0,
        height: 200.0,
    });
    app.handle(Event::Wheel(800.0));
    let scroll = app.state().scroll();
    assert!(scroll > 200.0);
    let generation = store.generation();
    for request in [Event::Save, Event::SaveAsPath(Some(dir.join("copy.md")))] {
        app.handle(request);
        app.handle(Event::Saved);
        assert_eq!(store.generation(), generation);
        assert_eq!(app.state().scroll(), scroll);
    }
}

#[test]
fn save_as_in_a_different_directory_remeasures_relative_images() {
    let dir = image_dir("images-save-move");
    let other = image_dir("images-save-destination");
    write_image(&dir, "local.png", 10, 20, [255; 4]);
    write_image(&other, "local.png", 10, 75, [255; 4]);
    let (mut app, _) = app_with_images("", &dir);
    app.open_text(dir.join("doc.md"), "title\n\n![alt](local.png)");
    assert_eq!(
        line_with_image(&app.paint_plan()).images[0].rect.height,
        20.0
    );
    app.handle(Event::SaveAsPath(Some(other.join("doc.md"))));
    app.handle(Event::Saved);
    assert_eq!(
        line_with_image(&app.paint_plan()).images[0].rect.height,
        75.0
    );
}

#[test]
fn a_local_png_paints_into_its_widget_cell() {
    let dir = image_dir("images-ready");
    write_image(&dir, "red.png", 4, 2, [255, 0, 0, 255]);
    let text = "before\n\n![a red square](red.png)\n\nafter";
    let (app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(painted.images.len(), 1);
    let image = &painted.images[0];
    assert_eq!(image.alt, "a red square");
    assert!(image.source.ends_with("red.png"), "{}", image.source);
    assert_eq!((image.image.width, image.image.height), (4, 2));
    assert_eq!(image.rect.x, painted.x);
    assert_eq!(image.rect.y, painted.y);
    assert_eq!(image.rect.width, 4.0);
    assert_eq!(image.rect.height, 2.0);
    // The widget is painted, never its placeholder text.
    assert!(
        !painted.runs.iter().any(|run| run.text.contains('\u{FFFC}')),
        "{:?}",
        painted.runs
    );
    // A short image does not shrink the line.
    assert_eq!(painted.height, 20.0);
}

#[test]
fn a_missing_image_paints_the_placeholder_text() {
    let dir = image_dir("images-missing");
    let text = "before\n\n![gone](missing.png)\n\nafter";
    let (app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.images.is_empty()));
    let placeholder = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter())
        .find(|run| run.style == kern_shell::Style::Widget)
        .expect("the widget paints a placeholder");
    assert_eq!(placeholder.text, "[image: gone]");
    // Its measured advance is the text's own width, so it fits its cell.
    assert_eq!(
        placeholder.width,
        placeholder.text.chars().count() as f32 * 8.0
    );
}

#[test]
fn a_remote_image_is_a_placeholder_and_never_reads() {
    let dir = image_dir("images-remote");
    let text = "![net](https://example.com/a.png)";
    let (app, store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.images.is_empty()));
    let stats = store.stats();
    assert_eq!(stats.decodes, 0);
    assert_eq!(stats.failures, 0, "a scheme is rejected before any read");
}

#[test]
fn a_tall_image_reserves_height_and_shifts_later_lines() {
    let dir = image_dir("images-tall");
    write_image(&dir, "tall.png", 2, 60, [0, 128, 255, 255]);
    let text = "before\n\n![tall](tall.png)\n\nafter";
    let (app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(painted.height, 60.0, "the image line is 60px tall");
    assert_eq!(painted.images[0].rect.height, 60.0);
    let after = plan
        .lines
        .iter()
        .find(|line| line.y > painted.y)
        .expect("a line after the image");
    assert_eq!(after.y, 80.0, "20 (before) + 60 (image)");
}

#[test]
fn the_shared_store_decodes_each_image_once() {
    let dir = image_dir("images-cache");
    write_image(&dir, "once.png", 4, 4, [1, 2, 3, 255]);
    let text = "before\n\n![once](once.png)";
    let (app, store) = app_with_images(text, &dir);
    let _ = app.paint_plan();
    let first = store.stats();
    assert_eq!(first.decodes, 1, "layout and paint share one decode");
    // Painting reads the layout snapshot: it never decodes again.
    let _ = app.paint_plan();
    let second = store.stats();
    assert_eq!(second.decodes, 1);
    assert_eq!(second.hits, first.hits, "paint does no fresh lookup");
}

#[test]
fn the_painted_cell_is_pinned_to_the_layout() {
    use kern_shell::Event;

    let dir = image_dir("images-pinned");
    let path = write_image(&dir, "pin.png", 4, 4, [9, 9, 9, 255]);
    let text = "before\n\n![pin](pin.png)\n\nafter";
    let (mut app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(painted.height, 20.0);
    assert_eq!(painted.images[0].rect.height, 4.0);

    // The file changes under the same layout: the painted cell must not move
    // or stretch to the new pixels.
    write_image(&dir, "pin.png", 4, 100, [9, 9, 9, 255]);
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(
        painted.height, 20.0,
        "the reserved line height is unchanged"
    );
    assert_eq!(painted.images[0].rect.height, 4.0, "the pinned cell");
    assert_eq!(painted.images[0].image.height, 4, "the pinned pixels");

    // A real re-layout (a width change re-wraps every block) picks up the new
    // image and reserves its height.
    app.handle(Event::Resize {
        width: 401.0,
        height: 200.0,
    });
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(painted.height, 100.0);
    assert_eq!(painted.images[0].rect.height, 100.0);
    assert_eq!(painted.images[0].image.height, 100);
    assert_eq!(
        painted.images[0].source,
        path.display().to_string(),
        "the source is the resolved local path"
    );
}

#[test]
fn a_wide_image_reserves_the_column_and_keeps_its_source_pixels() {
    let dir = image_dir("images-column");
    write_image(&dir, "wide.png", 500, 10, [0, 0, 255, 255]);
    let text = "before\n\n![wide](wide.png)";
    // The app column is 400 (see `app_with_images`).
    let (app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    let painted = line_with_image(&plan);
    assert_eq!(painted.images[0].rect.width, 400.0, "scaled to the column");
    assert_eq!(painted.images[0].rect.height, 8.0);
    assert_eq!(
        painted.images[0].image.width, 500,
        "the cache keeps the source pixels; the painter stretches them"
    );
}

#[test]
fn a_heading_placeholder_is_shaped_like_it_was_measured() {
    let dir = image_dir("images-heading");
    let text = "before\n\n# ![x](missing.png)";
    let (app, _store) = app_with_images(text, &dir);
    let plan = app.paint_plan();
    let placeholder = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter())
        .find(|run| run.style == kern_shell::Style::Widget)
        .expect("placeholder");
    assert_eq!(placeholder.text, "[image: x]");
    assert_eq!(
        placeholder.shape,
        kern_layout::ShapeStyle::REGULAR,
        "measured regular, so shaped regular even on a heading line"
    );
}

#[test]
fn an_untitled_document_cannot_resolve_a_relative_path() {
    let store = ImageStore::new();
    let metrics = ImageMetrics::new(MockMetrics::monospace(), store.clone());
    let app =
        App::from_text(metrics, "before\n\n![x](a.png)", 400.0, 200.0).with_image_store(store);
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.images.is_empty()));
    let placeholder = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter())
        .find(|run| run.style == kern_shell::Style::Widget)
        .expect("placeholder");
    assert_eq!(placeholder.text, "[image: x]");
}

#[test]
fn image_in_a_table_scales_to_its_column_and_stays_clickable_after_reflow() {
    use kern_shell::TabbedMetrics;
    let dir = image_dir("table-layout");
    write_image(&dir, "red.png", 480, 240, [255, 0, 0, 255]);
    let text="| Photo | Description |\n| --- | --- |\n| ![item](red.png) | Text beside the photograph |\n";
    let store = ImageStore::new();
    store.set_document_dir(Some(dir));
    let metrics = ImageMetrics::new(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        store.clone(),
    );
    let mut app = App::from_text(metrics, text, 500., 780.).with_image_store(store);
    let mut previous = 0.;
    for w in [215., 340., 480., 680.] {
        app.handle(Event::Resize {
            width: w,
            height: 780.,
        });
        let layout = app.state().layout();
        let divider = layout.table_dividers(0).unwrap()[0] + app.state().inset();
        let plan = app.paint_plan();
        let line = line_with_image(&plan);
        let rect = line.images[0].rect;
        assert!(rect.right() <= divider && rect.bottom() <= line.y + line.height);
        assert!((rect.width - rect.height * 2.).abs() < 1.);
        assert!(rect.width >= previous, "{w} {previous} {rect:?}");
        previous = rect.width;
        for x in [rect.x + 1., rect.right() - 1.] {
            assert!(app.link_at_point(x, rect.y + rect.height / 2.).is_some());
        }
        assert_eq!(app.text(), text);
    }
}

type BackgroundApp = App<ImageMetrics<kern_shell::TabbedMetrics<MockMetrics>>>;

fn background_app(
    dir: &Path,
    text: &str,
) -> (BackgroundApp, ImageStore, std::sync::mpsc::Receiver<()>) {
    let (wake, notices) = std::sync::mpsc::channel();
    let store = ImageStore::background(move || {
        let _ = wake.send(());
    });
    store.set_document_dir(Some(dir.to_owned()));
    store.set_max_width(400.);
    let metrics = ImageMetrics::new(
        kern_shell::TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        store.clone(),
    );
    let app = App::from_text(metrics, text, 400., 250.).with_image_store(store.clone());
    (app, store, notices)
}

fn ready(app: &mut BackgroundApp, notices: &std::sync::mpsc::Receiver<()>) {
    notices
        .recv_timeout(std::time::Duration::from_secs(6))
        .expect("worker wake");
    app.handle(Event::ImagesReady);
}

#[test]
fn visible_images_load_once_and_remeasure_only_their_own_blocks() {
    for paragraphs in [55, 2_000] {
        let dir = image_dir("async-visible");
        write_image(&dir, "local.png", 40, 100, [88; 4]);
        let text = format!(
            "intro\n\n![a](local.png) ![b](local.png)\n\nnext\n\n{}![c](offscreen.png)",
            "more\n\n".repeat(paragraphs)
        );
        let (mut app, store, notices) = background_app(&dir, &text);
        assert_eq!(store.stats().misses, 0, "layout must do no IO");
        let plan = app.paint_plan();
        assert!(plan.lines.iter().all(|line| line.images.is_empty()));
        let _ = app.paint_plan();
        assert_eq!(store.stats().misses, 1);
        let unchanged = app.state().layout().block_generation(2);
        let previous = app.state().layout().block_generation(1);
        app.handle(Event::Wheel(380.));
        let scroll_before = app.state().scroll();
        let height = app.state().layout().block(1).unwrap().height;
        let caret = app.state().caret();
        ready(&mut app, &notices);
        assert_eq!(app.state().caret(), caret);
        assert_eq!(app.state().layout().block_generation(2), unchanged);
        assert_ne!(app.state().layout().block_generation(1), previous);
        let delta = app.state().layout().block(1).unwrap().height - height;
        assert!(delta > 50.);
        assert!((app.state().scroll() - (scroll_before + delta)).abs() < 0.001);
        app.state_mut().scroll_to(0.);
        let painted = app.paint_plan();
        let line = line_with_image(&painted);
        assert_eq!(line.images.len(), 2);
        assert_eq!(line.images[0].rect.height, 100.);
        assert!(std::rc::Rc::ptr_eq(
            &line.images[0].image,
            &line.images[1].image
        ));
        assert_eq!(store.stats().decodes, 1);
        assert_eq!(app.text(), text);
    }
}

#[test]
fn a_worker_reply_never_seals_typing_or_breaks_a_table() {
    let dir = image_dir("async-table");
    write_image(&dir, "local.png", 480, 240, [77; 4]);
    let text = "intro\n\n| Photo | Title |\n| --- | --- |\n| ![item](local.png) | A photo |\n";
    let (mut app, store, notices) = background_app(&dir, text);
    let _ = app.paint_plan();
    app.handle(Event::Text("x".into()));
    ready(&mut app, &notices);
    app.handle(Event::Text("y".into()));
    assert!(app.text().starts_with("xy"));
    let plan = app.paint_plan();
    let rect = line_with_image(&plan).images[0].rect;
    assert!(
        rect.right() <= app.state().layout().table_dividers(1).unwrap()[0] + app.state().inset()
    );
    assert!(app
        .link_at_point(rect.x + 1., rect.y + rect.height / 2.)
        .is_some());
    app.state_mut().apply(kern_view::Command::Undo);
    assert_eq!(app.text(), text);
    assert_eq!(store.stats().decodes, 1);
}

#[test]
fn a_folder_change_drops_even_an_already_queued_decode() {
    let dir = image_dir("async-old");
    let other = image_dir("async-new");
    write_image(&dir, "local.png", 32, 32, [11; 4]);
    write_image(&other, "local.png", 44, 88, [22; 4]);
    let text = "intro\n\n![x](local.png)";
    let (mut app, _, notices) = background_app(&dir, text);
    let _ = app.paint_plan();
    notices
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    app.open_text(other.join("doc.md"), text);
    app.handle(Event::ImagesReady);
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.images.is_empty()));
    ready(&mut app, &notices);
    let painted = app.paint_plan();
    let image = &line_with_image(&painted).images[0].image;
    assert_eq!(image.height, 88);
    assert_eq!(image.rgba[0], 22);
}

#[test]
fn web_loading_defaults_off_and_never_turns_a_path_into_a_request() {
    let text = "hello\n\n![x](https://example.invalid/a) ![f](ftp://example.invalid/a)";
    let (app, store, _) = background_app(Path::new("."), text);
    assert!(!app.config().remote_images);
    let _ = app.paint_plan();
    assert_eq!(store.stats().misses, 0);
}

#[test]
fn blocked_preview_paths_do_not_queue_work_or_change_markdown_even_with_web_enabled() {
    let parent = image_dir("preview-scope");
    let dir = parent.join("docs");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = write_image(&parent, "neighbor.png", 22, 17, [10; 4]);
    let absolute = outside.to_string_lossy().replace('\\', "/");
    let text = format!("intro\n\n![top](<{absolute}>) ![out](../neighbor.png) ![encoded](%2E%2E%2Fneighbor.png)\n\n![web](HTTP://127.0.0.1:1/test) ![file](file:///pictures/one.png)");
    let (mut app, store, _) = background_app(&dir, &text);
    let mut config = app.config().clone();
    config.remote_images = true;
    app.handle(Event::SettingsChanged(config));
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.images.is_empty()));
    assert_eq!(store.stats().misses, 0);
    assert_eq!(app.text(), text);
    assert!(!app.is_dirty());
}

#[test]
fn a_late_image_expands_the_same_column_on_other_resident_table_pages() {
    let dir = image_dir("paged-table-async");
    write_image(&dir, "wide.png", 480, 240, [77; 4]);
    let source = format!(
        "| Photo | Title |\n| --- | --- |\n| ![item](wide.png) | A photo |\n{}",
        "| short | More |\n".repeat(2400)
    );
    let (mut app, _, notices) = background_app(&dir, &source);
    let mut config = app.config().clone();
    config.horizontal_tables = true;
    app.handle(Event::SettingsChanged(config));
    app.state_mut().set_viewport_height(3000.);
    let _ = app.paint_plan();
    let old = app.state().layout().table_dividers(1).unwrap()[0];
    ready(&mut app, &notices);
    let layout = app.state().layout();
    let photo = layout.table_dividers(0).unwrap();
    let more = layout.table_dividers(1).unwrap();
    assert!(photo[0] > old + 100.);
    assert_eq!(photo, more);
    assert_eq!(layout.table_width(0), layout.table_width(1));
    assert_eq!(app.text(), source);
    assert!(!app.is_dirty());
}
