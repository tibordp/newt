//! Display helpers for origin-derived mounts — VFSes opened from an
//! entry in an upstream VFS (archives, disc images). The origin is
//! rendered through the upstream descriptor so the derived mount keeps
//! the upstream's path style, label, and breadcrumb segmentation.

use serde::{Deserialize, Serialize};

use super::{Breadcrumb, DisplayPathMatch, VfsDescriptor};
use newt_common::path::{Path, PathBuf};

/// Where a VFS opened from an entry in an upstream VFS (archives, disc
/// images) says it is. The origin is rendered by the *upstream* VFS's
/// descriptor at mount time, so the archive inherits the upstream's path
/// style — a ZIP on a Windows drive shows `C:\…\x.zip`, not a mangled
/// `/C:\…` — and keeps its name after the upstream is unmounted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriginDisplay {
    /// Origin via the upstream descriptor's `format_path`.
    pub path: String,
    /// Origin breadcrumb *labels* from the upstream descriptor — already
    /// styled and segmented in the upstream's convention.
    crumbs: Vec<String>,
    /// The upstream's display separator (`\` on a Windows drive, `/`
    /// elsewhere). Used so the archive interior and the origin↔archive
    /// boundary render in the upstream's style too — *display only*;
    /// `nav_path`s stay canonical `/`.
    sep: char,
}

/// The upstream's display separator, read off an intermediate origin
/// breadcrumb (an upstream non-final crumb label ends with it — `Users\`,
/// `u/`). Defaults to `/`.
fn upstream_sep(origin_crumbs: &[String]) -> char {
    origin_crumbs
        .get(origin_crumbs.len().wrapping_sub(2))
        .and_then(|c| c.chars().last())
        .filter(|c| *c == '/' || *c == '\\')
        .unwrap_or('/')
}

impl OriginDisplay {
    pub fn new(upstream: &dyn VfsDescriptor, origin: &Path) -> Self {
        let crumbs: Vec<String> = upstream
            .breadcrumbs(origin)
            .into_iter()
            .map(|b| b.label)
            .collect();
        Self {
            path: upstream.format_path(origin),
            sep: upstream_sep(&crumbs),
            crumbs,
        }
    }

    pub(super) fn format_path(&self, path: &Path) -> String {
        if path.is_root() {
            self.path.clone()
        } else {
            let sep = self.sep.to_string();
            let inner: Vec<&str> = path.components().collect();
            format!("{}{sep}{}", self.path, inner.join(&sep))
        }
    }

    pub(super) fn breadcrumbs(&self, path: &Path) -> Vec<Breadcrumb> {
        let sep = self.sep;

        // Inner archive path segments (no leading slash, no empties).
        let segments: Vec<&str> = path.components().collect();

        let n = self.crumbs.len();
        let mut crumbs = Vec::with_capacity(n + segments.len());
        // Origin crumbs navigate via `..` to escape back into the parent VFS;
        // the archive-file crumb (last origin) is the archive root.
        for (i, label) in self.crumbs.iter().enumerate() {
            let depth_from_root = n - 1 - i;
            let nav_path = if depth_from_root == 0 {
                "/".to_string()
            } else {
                let mut p = String::from("/");
                for _ in 0..depth_from_root {
                    p.push_str("../");
                }
                p.pop();
                p
            };
            // Non-last origin labels already carry the upstream separator;
            // the archive-file label is bare, so append the archive's `/`
            // when inner segments follow it.
            let is_archive_file = i == n - 1;
            let crumb_label = if is_archive_file && !segments.is_empty() {
                format!("{label}{sep}")
            } else {
                label.clone()
            };
            crumbs.push(Breadcrumb {
                label: crumb_label,
                nav_path,
                note: None,
            });
        }

        // Inner archive path segments.
        let mut accumulated = String::new();
        for (i, seg) in segments.iter().enumerate() {
            accumulated.push('/');
            accumulated.push_str(seg);
            crumbs.push(Breadcrumb {
                label: if i == segments.len() - 1 {
                    seg.to_string()
                } else {
                    format!("{}{sep}", seg)
                },
                nav_path: accumulated.clone(),
                note: None,
            });
        }

        crumbs
    }

    pub(super) fn try_parse_display_path(&self, input: &str) -> Option<DisplayPathMatch> {
        if input == self.path {
            return Some(DisplayPathMatch::exact(PathBuf::root()));
        }
        let rest = input.strip_prefix(&self.path)?;
        let rest = rest.strip_prefix('/')?;
        Some(DisplayPathMatch::exact(PathBuf::from_wire_str(rest)))
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    fn origin(path: &str, crumbs: &[&str], sep: char) -> OriginDisplay {
        OriginDisplay {
            path: path.to_string(),
            crumbs: crumbs.iter().map(|s| s.to_string()).collect(),
            sep,
        }
    }

    #[test]
    fn windows_origin_renders_backslash_throughout() {
        let m = origin(
            r"C:\Users\Tibor\Downloads\hello.zip",
            &[r"C:\", r"Users\", r"Tibor\", r"Downloads\", "hello.zip"],
            '\\',
        );
        let p = PathBuf::from_wire_str("/sub/file");
        assert_eq!(
            m.format_path(&p),
            r"C:\Users\Tibor\Downloads\hello.zip\sub\file"
        );
        let joined: String = m.breadcrumbs(&p).iter().map(|c| c.label.clone()).collect();
        assert_eq!(joined, r"C:\Users\Tibor\Downloads\hello.zip\sub\file");
        // Archive root: the origin verbatim, no trailing separator.
        assert_eq!(
            m.format_path(&PathBuf::root()),
            r"C:\Users\Tibor\Downloads\hello.zip"
        );
    }

    #[test]
    fn unix_origin_unchanged() {
        let m = origin("/home/u/x.zip", &["/", "home/", "u/", "x.zip"], '/');
        let p = PathBuf::from_wire_str("/a/b");
        assert_eq!(m.format_path(&p), "/home/u/x.zip/a/b");
        let joined: String = m.breadcrumbs(&p).iter().map(|c| c.label.clone()).collect();
        assert_eq!(joined, "/home/u/x.zip/a/b");
    }
}
