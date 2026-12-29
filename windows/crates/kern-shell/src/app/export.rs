//! Export owns a cheap snapshot of the source. It never participates in
//! Save, autosave, dirty tracking, undo, or file-watch acknowledgements.
use super::*;

pub use kern_core::ExportStyle;

/// An immutable export request. Safe to move to a worker.
pub struct MarkdownExport {
    source: TextBuffer,
    options: kern_core::ExportOptions,
    format: FileMeta,
    path: Option<PathBuf>,
}

impl<M: TextMetrics + Clone> App<M> {
    /// Capture the text and settings in effect when Export was chosen.
    pub fn markdown_export(&self) -> MarkdownExport {
        MarkdownExport {
            source: self.state.index().text_buffer().clone(),
            options: self.config.export_options(),
            format: self.file_meta,
            path: self.path.clone(),
        }
    }
}

impl MarkdownExport {
    /// The suggested sibling name for the exported copy.
    pub fn suggested_path(&self) -> PathBuf {
        let Some(path) = &self.path else {
            return "Untitled - Export.md".into();
        };
        let mut name = path.file_stem().unwrap_or_default().to_owned();
        name.push(" - Export.md");
        path.with_file_name(name)
    }

    /// The format selected in settings.
    pub fn style(&self) -> ExportStyle {
        self.options.style
    }

    /// Override the format in the export dialog only.
    pub fn set_style(&mut self, style: ExportStyle) {
        self.options.style = style;
    }

    /// Retain the document's encoding and line ending. The regular encoder
    /// upgrades Latin-1 when a portable checkbox needs Unicode.
    pub fn bytes(&self) -> Vec<u8> {
        let text = kern_core::export_markdown(&self.source, self.options);
        if self.format == FileMeta::default() {
            text.into_bytes()
        } else {
            encode(&text, &self.format)
        }
    }

    /// Write an independent file. The original file and other live
    /// documents are ineligible even through symlinks.
    pub fn write(&self, path: &Path, open: &[PathBuf]) -> std::io::Result<()> {
        let key = |p: &Path| recent_key(&crate::file::resolve(p).to_string_lossy());
        let target = key(path);
        if self.path.iter().chain(open).any(|file| key(file) == target) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Choose a different name for the copy. This document is open in Kern.",
            ));
        }
        crate::file::write_atomic_bytes(path, &self.bytes())
    }
}
