//! The folder size in the Properties dialog: what the du enricher has
//! found for the entries the dialog is about, in the pane it was opened from.

use std::collections::HashSet;
use std::sync::{Arc, Weak};

use newt_common::path::VfsPath;

use super::pane::Pane;
use crate::common::specta_as;

/// The entries of a pane's folder a size is about.
#[derive(Clone)]
pub enum SizeScope {
    /// All of them, hidden and filtered-out ones included.
    Folder,
    Entries(Arc<HashSet<String>>),
}

impl SizeScope {
    pub fn covers(&self, key: &str) -> bool {
        match self {
            SizeScope::Folder => true,
            SizeScope::Entries(keys) => keys.contains(key),
        }
    }
}

/// Serializes as its current [`FolderSizeSummary`], so the dialog follows
/// the pane's sizes with every publish.
#[derive(Clone)]
pub struct FolderSize {
    pane: Weak<Pane>,
    path: VfsPath,
    scope: SizeScope,
}

impl FolderSize {
    /// `path` is the folder the pane shows.
    pub fn new(pane: &Arc<Pane>, path: VfsPath, scope: SizeScope) -> Self {
        Self {
            pane: Arc::downgrade(pane),
            path,
            scope,
        }
    }

    pub fn calculate(&self) {
        if let Some(pane) = self.pane.upgrade() {
            pane.calculate_sizes(self.scope.clone());
        }
    }

    fn summary(&self) -> Option<FolderSizeSummary> {
        let pane = self.pane.upgrade()?;
        let view_state = pane.view_state();
        (view_state.path == self.path).then(|| view_state.size_summary(&self.scope))
    }
}

impl serde::Serialize for FolderSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.summary().serialize(serializer)
    }
}

specta_as!(FolderSize => Option<FolderSizeSummary>);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
pub struct FolderSizeSummary {
    /// Apparent size; `None` until any folder has been sized.
    pub size: Option<u64>,
    /// Space on disk, where the filesystem reports it.
    pub allocated: Option<u64>,
    /// What is inside, and for several entries the entries as well.
    pub files: u64,
    pub folders: u64,
    /// Every folder has been walked to its end.
    pub complete: bool,
    /// Folders that could not be read, which leave the size a lower bound.
    pub unreadable: u32,
    /// A run that covers every folder here is in progress.
    pub running: bool,
    /// There is a folder to walk.
    pub can_calculate: bool,
}
