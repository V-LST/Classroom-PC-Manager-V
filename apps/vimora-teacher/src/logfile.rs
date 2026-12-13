//! Teacher diagnostics retain the compatible path beside the settings.
use std::path::PathBuf;
use std::sync::OnceLock;

static SINK: OnceLock<vimora_core::diagnostics::Writer> = OnceLock::new();

pub fn path() -> Option<PathBuf> {
    crate::config::dir().map(|d| d.join("teacher.log"))
}

pub fn init() {
    let _ = SINK.set(vimora_core::diagnostics::Writer::new(path(), true));
}

#[derive(Clone, Copy)]
pub struct Tee;

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Tee {
    type Writer = vimora_core::diagnostics::Writer;
    fn make_writer(&'a self) -> Self::Writer {
        SINK.get()
            .cloned()
            .unwrap_or_else(|| vimora_core::diagnostics::Writer::new(None, true))
    }
}
