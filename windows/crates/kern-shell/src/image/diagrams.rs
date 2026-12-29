//! Shared Mermaid geometry for the metrics pass and all subsequent paints.

use super::*;
use crate::MermaidMode;
use kern_core::mermaid::{Diagram, DiagramKind};
use kern_layout::{layout_diagram, layout_text_diagram, DiagramLayout};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Diagrams {
    mode: MermaidMode,
    threshold: usize,
    pub(super) renderer: Option<Arc<official::Renderer>>,
    recent: VecDeque<Entry>,
}

struct Entry {
    body: Arc<str>,
    metrics: u64,
    width: f32,
    layout: Rc<DiagramLayout>,
}

impl StoreInner {
    pub(super) fn adjust_diagram_width(&mut self, width: f32) {
        if self.diagrams.renderer.is_some()
            && official::bucket(width) != official::bucket(self.max_width)
        {
            Arc::make_mut(self.diagrams.renderer.as_mut().unwrap()).resize(width);
            self.invalidate(|k| matches!(k, CacheKey::Diagram(_)));
        }
    }
}

impl ImageStore {
    pub(crate) fn configure_diagrams(
        &self,
        config: &crate::Config,
        palette: crate::Palette,
    ) -> bool {
        let changed =
            self.set_diagram_mode(config.mermaid_mode, config.mermaid_auto_ascii_threshold);
        let mut inner = self.inner.borrow_mut();
        let renderer =
            if config.mermaid_mode == MermaidMode::OfficialExternal && inner.background.is_some() {
                official::Renderer::configured(
                    &config.official_mermaid,
                    palette.background.relative_luminance() < 0.3,
                    inner.max_width,
                )
            } else {
                None
            };
        if renderer.as_ref() == inner.diagrams.renderer.as_deref() {
            return changed;
        }
        inner.diagrams.renderer = renderer.map(Arc::new);
        inner.invalidate(|k| matches!(k, CacheKey::Diagram(_)));
        true
    }

    fn set_diagram_mode(&self, mode: MermaidMode, threshold: usize) -> bool {
        let mut inner = self.inner.borrow_mut();
        let cache = &mut inner.diagrams;
        let threshold = threshold.max(30);
        if (cache.mode, cache.threshold) == (mode, threshold) {
            return false;
        }
        cache.mode = mode;
        cache.threshold = threshold;
        cache.recent.clear();
        true
    }

    pub(crate) fn diagram_layout<M: TextMetrics + ?Sized>(
        &self,
        metrics: &M,
        diagram: &Diagram,
    ) -> Rc<DiagramLayout> {
        // Query outside the borrow. ImageMetrics includes the store's
        // generation in its fingerprint.
        let fingerprint = metrics.fingerprint().filter(|_| !diagram.source.is_empty());
        let (width, mode, threshold) = {
            let mut inner = self.inner.borrow_mut();
            let width = inner.max_width.min(900. * inner.dpi.max(96) as f32 / 96.);
            let cache = &mut inner.diagrams;
            if let Some(metrics) = fingerprint {
                if let Some(i) = cache.recent.iter().rposition(|entry| {
                    width == entry.width
                        && metrics == entry.metrics
                        && Arc::ptr_eq(&entry.body, &diagram.source)
                }) {
                    if i + 1 != cache.recent.len() {
                        let entry = cache.recent.remove(i).unwrap();
                        cache.recent.push_back(entry);
                    }
                    return Rc::clone(&cache.recent.back().unwrap().layout);
                }
            }
            (width, cache.mode, cache.threshold.max(30))
        };

        let use_text = diagram.kind == DiagramKind::Source
            || match mode {
                MermaidMode::Rich | MermaidMode::OfficialExternal => false,
                MermaidMode::Ascii => true,
                MermaidMode::Auto => diagram.complexity() >= threshold,
            };
        let layout = Rc::new(if use_text {
            layout_text_diagram(diagram, metrics, width)
        } else {
            layout_diagram(diagram, metrics, width)
        });
        if let Some(metrics) = fingerprint {
            let mut inner = self.inner.borrow_mut();
            let recent = &mut inner.diagrams.recent;
            if recent.len() == 32 {
                recent.pop_front();
            }
            recent.push_back(Entry {
                body: diagram.source.clone(),
                metrics,
                width,
                layout: Rc::clone(&layout),
            });
        }
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::mermaid::parse_editor;
    use kern_layout::MockMetrics;

    #[test]
    fn both_passes_share_one_layout_and_refresh_for_every_input() {
        let store = ImageStore::new();
        let diagram = parse_editor("sequenceDiagram\nA->>B: Request\nB-->>A: Response").unwrap();
        let font = MockMetrics::monospace();
        let first = store.diagram_layout(&font, &diagram);
        assert_eq!(first.guides.len(), 2);
        assert!(Rc::ptr_eq(&first, &store.diagram_layout(&font, &diagram)));
        store.set_max_width(352.);
        let smaller = store.diagram_layout(&font, &diagram);
        assert_eq!(smaller.width, 352.);
        assert!(!Rc::ptr_eq(&first, &smaller));
        let threshold = diagram.complexity();
        store.set_diagram_mode(MermaidMode::Auto, threshold);
        let ascii = store.diagram_layout(&font, &diagram);
        assert!(ascii.nodes.is_empty());
        store.set_diagram_mode(MermaidMode::Auto, threshold + 1);
        assert_eq!(store.diagram_layout(&font, &diagram).nodes.len(), 2);
        store.set_diagram_mode(MermaidMode::Ascii, 100);
        assert!(store.diagram_layout(&font, &diagram).nodes.is_empty());
    }
}
