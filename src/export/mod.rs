//! File exports run away from the UI and audio threads. Only publish a finished
//! file, without overwriting an earlier export (including a same-named stem).
pub mod audio;
pub mod midi;
pub mod project;

use crate::model::song::free_path;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::NamedTempFile;

pub fn output(
    folder: &Path,
    name: &str,
    ext: &str,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut NamedTempFile) -> Result<(), String>,
) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut temp = tempfile::Builder::new()
        .suffix(&format!(".{ext}"))
        .tempfile_in(folder)
        .map_err(|e| e.to_string())?;
    write(&mut temp)?;
    if !cancel.load(Ordering::Relaxed) {
        let base = name
            .rsplit_once('.')
            .filter(|(_, suffix)| suffix.eq_ignore_ascii_case(ext))
            .map_or(name, |(base, _)| base);
        let path = free_path(folder, base, ext, "Export");
        temp.persist_noclobber(&path).map_err(|e| format!("{}: {}", path.display(), e.error))?;
    }
    Ok(())
}

struct CheckedWriter<'a, W>(W, &'a AtomicBool);

impl<W: Write> Write for CheckedWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("中止しました"));
        }
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
