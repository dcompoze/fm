use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use file_format::FileFormat;
use log::error;
use tokio::task::JoinSet;
use tokio::time;

use crate::files::File;

#[derive(Default)]
pub struct FormatCache {
    entries: HashMap<PathBuf, Arc<Entry>>,
    tasks: JoinSet<()>,
}

struct Entry {
    id: (u64, u64),
    modified: Option<SystemTime>,
    size: u64,
    label: OnceLock<String>,
}

impl FormatCache {
    fn entry(&self, file: &File) -> Option<&Arc<Entry>> {
        let meta = &file.metadata;
        self.entries.get(&file.path).filter(|entry| {
            entry.id == (meta.dev(), meta.ino())
                && entry.modified == meta.modified().ok()
                && entry.size == meta.len()
        })
    }

    pub fn get(&self, file: &File) -> Option<String> {
        self.entry(file)?.label.get().cloned()
    }

    fn request(&mut self, file: &File) {
        let meta = &file.metadata;
        if !meta.is_file() || self.entry(file).is_some() {
            return;
        }
        let entry = Arc::new(Entry {
            id: (meta.dev(), meta.ino()),
            modified: meta.modified().ok(),
            size: meta.len(),
            label: OnceLock::new(),
        });
        let path = file.path.clone();
        self.entries.insert(path.clone(), entry.clone());
        self.tasks.spawn_blocking(move || {
            entry.label.get_or_init(|| Self::detect_format(&path));
        });
    }

    pub async fn update(&mut self, root: &File, selected: Option<usize>) -> Option<()> {
        let result = tokio::select! {
            Some(result) = self.tasks.join_next() => result,
            _ = time::sleep(Duration::from_millis(100)), if self.tasks.len() < 2 => {
                if let Some(file) = selected.and_then(|index| root.iter().nth(index + 1)) {
                    self.request(file);
                }
                self.tasks.join_next().await?
            }
        };
        if let Err(error) = result {
            error!("File format detection failed: {error}");
        }
        Some(())
    }

    fn detect_format(path: &Path) -> String {
        let mut header = vec![0; 64 * 1024];
        let size = fs::File::open(path)
            .and_then(|mut file| file.read(&mut header))
            .unwrap_or_default();
        Self::format_label(path, &header[..size])
    }

    fn format_label(path: &Path, header: &[u8]) -> String {
        let format = FileFormat::from_bytes(header);
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        let label = match format {
            FileFormat::ArbitraryBinaryData | FileFormat::Empty => {
                if extension.is_empty() || extension.chars().any(char::is_whitespace) {
                    return "unknown".into();
                }
                extension.to_ascii_lowercase()
            }
            _ => format.extension().to_owned(),
        };
        if matches!(label.as_str(), "gz" | "bz2" | "xz" | "zst" | "lz" | "lzma")
            && extension.eq_ignore_ascii_case(&label)
            && path
                .file_stem()
                .and_then(|stem| Path::new(stem).extension())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tar"))
        {
            return format!("tar.{label}");
        }
        label
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[test]
    fn contents_take_priority_over_extensions() {
        let png = b"\x89PNG\r\n\x1a\n";
        for (name, header, expected) in [
            ("image.mkv", png.as_slice(), "png"),
            ("image", png, "png"),
            ("file.DAT", b"\x00\xff", "dat"),
            ("file", b"\x00\xff", "unknown"),
            ("empty", b"", "unknown"),
        ] {
            assert_eq!(FormatCache::format_label(Path::new(name), header), expected);
        }
    }

    #[tokio::test]
    async fn cached_formats_survive_tree_reloads() -> io::Result<()> {
        let mut cache = FormatCache::default();
        let file = File::load("Cargo.toml".into())?;
        cache.request(&file);
        let mut reloaded = File::load(file.path.clone())?;
        cache.request(&reloaded);
        assert_eq!(cache.tasks.len(), 1);
        cache.tasks.join_next().await.transpose()?;
        assert_eq!(cache.get(&reloaded).as_deref(), Some("txt"));
        reloaded.metadata = fs::metadata("README.md")?;
        assert!(cache.get(&reloaded).is_none());
        Ok(())
    }
}
