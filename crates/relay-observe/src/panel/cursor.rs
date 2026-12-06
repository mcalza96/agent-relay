//! Incremental log cursor: refreshes cost new events only.
//!
//! The design of RUST-80: the panel reads projections with a cursor over
//! the last event seen instead of rebuilding state on every refresh.
//! Each tracked source keeps its byte offset; a refresh opens only the
//! sources that grew and yields the appended rows. A quiet refresh reads
//! zero bytes in at most one metadata pass per source and never more
//! than three content reads in total.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Cost of one refresh, mirroring `costo: {bytes, ...}` of the photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RefreshCost {
    /// New content bytes read across all sources.
    pub bytes: u64,
    /// Content reads performed (opens that found new data).
    pub reads: u32,
}

/// One tracked source: path plus the offset already consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    path: PathBuf,
    offset: u64,
}

/// Cursor over a set of append-only log files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    sources: Vec<Source>,
}

impl Cursor {
    /// Tracks `names` under `dir`, starting before the first byte.
    pub fn new(dir: &Path, names: &[&str]) -> Cursor {
        Cursor {
            sources: names
                .iter()
                .map(|n| Source {
                    path: dir.join(n),
                    offset: 0,
                })
                .collect(),
        }
    }

    /// Source paths in tracking order.
    pub fn sources(&self) -> Vec<PathBuf> {
        self.sources.iter().map(|s| s.path.clone()).collect()
    }

    /// Reads rows appended since the last refresh, grouped per source.
    ///
    /// Missing sources read as empty. A quiet refresh returns no rows
    /// with zero bytes and zero reads.
    pub fn refresh(&mut self, max_reads: u32) -> (BTreeMap<String, Vec<String>>, RefreshCost) {
        let mut rows: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut cost = RefreshCost::default();
        for source in &mut self.sources {
            let Ok(mut file) = File::open(&source.path) else {
                rows.insert(name_of(&source.path), Vec::new());
                continue;
            };
            let Ok(end) = file.seek(SeekFrom::End(0)) else {
                rows.insert(name_of(&source.path), Vec::new());
                continue;
            };
            if end <= source.offset {
                rows.insert(name_of(&source.path), Vec::new());
                continue;
            }
            if cost.reads >= max_reads {
                rows.insert(name_of(&source.path), Vec::new());
                continue;
            }
            if file.seek(SeekFrom::Start(source.offset)).is_err() {
                rows.insert(name_of(&source.path), Vec::new());
                continue;
            }
            let mut buf = Vec::new();
            match file.read_to_end(&mut buf) {
                Ok(n) if n > 0 => {
                    cost.bytes += n as u64;
                    cost.reads += 1;
                    source.offset = end;
                    let text = String::from_utf8_lossy(&buf);
                    rows.insert(
                        name_of(&source.path),
                        text.lines().map(str::to_string).collect(),
                    );
                }
                _ => {
                    rows.insert(name_of(&source.path), Vec::new());
                }
            }
        }
        (rows, cost)
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn cursor_in(dir: &std::path::Path, names: &[&str]) -> Cursor {
        Cursor::new(dir, names)
    }

    #[test]
    fn quiet_refresh_costs_nothing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut cursor = cursor_in(tmp.path(), &["gates"]);
        let path = tmp.path().join("gates");
        let mut f = File::create(&path).expect("create");
        writeln!(f, "{{\"a\":1}}").expect("write");
        let (rows, cost) = cursor.refresh(3);
        assert_eq!(cost.bytes, 8);
        assert_eq!(cost.reads, 1);
        assert_eq!(rows["gates"], vec!["{\"a\":1}".to_string()]);
        let (rows, cost) = cursor.refresh(3);
        assert_eq!(cost.bytes, 0);
        assert_eq!(cost.reads, 0);
        assert!(rows["gates"].is_empty());
    }

    #[test]
    fn only_new_bytes_are_read() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut cursor = cursor_in(tmp.path(), &["gates"]);
        let path = tmp.path().join("gates");
        std::fs::write(&path, "uno\ndos\n").expect("write");
        let (_, first) = cursor.refresh(3);
        std::fs::write(&path, "uno\ndos\ntres\n").expect("append");
        let (rows, second) = cursor.refresh(3);
        assert_eq!(rows["gates"], vec!["tres".to_string()]);
        assert!(second.bytes < first.bytes);
        assert_eq!(second.reads, 1);
    }

    #[test]
    fn missing_sources_read_as_empty() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut cursor = cursor_in(tmp.path(), &["gates", "ticks"]);
        let (rows, cost) = cursor.refresh(3);
        assert!(rows["gates"].is_empty());
        assert!(rows["ticks"].is_empty());
        assert_eq!(cost, RefreshCost::default());
    }

    #[test]
    fn quiet_refresh_reads_nothing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        for name in ["gates", "metricas", "carga"] {
            std::fs::write(tmp.path().join(name), "{\"a\":1}\n").expect("seed");
        }
        let mut cursor = cursor_in(tmp.path(), &["gates", "metricas", "carga"]);
        let (_, first) = cursor.refresh(3);
        assert!(first.bytes > 0);
        assert!(first.reads <= 3);
        let (_, second) = cursor.refresh(3);
        assert_eq!(second, RefreshCost { bytes: 0, reads: 0 });
    }

    #[test]
    fn refresh_costs_only_new_bytes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("gates");
        std::fs::write(&path, "uno\ndos\n").expect("seed");
        let mut cursor = cursor_in(tmp.path(), &["gates"]);
        let (_, first) = cursor.refresh(3);
        std::fs::write(&path, "uno\ndos\ntres\n").expect("append");
        let (rows, second) = cursor.refresh(3);
        assert_eq!(rows["gates"], vec!["tres".to_string()]);
        assert!(second.bytes < first.bytes);
    }
}
