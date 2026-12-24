//! The Properties dialog's extended properties, read once it is open.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use newt_common::path::{PathBuf, VfsId};
use newt_engine::vfs::PropertySheet;
use newt_engine::vfs::properties::{PropertyGroup, VOLUME_FIELD};

use super::{MainWindowContext, ModalData, ModalDataKind};
use crate::common::Error;

static NEXT_FETCH: AtomicU64 = AtomicU64::new(1);

/// `Hidden` when the VFS has no extended properties.
#[derive(Clone, serde::Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PropertySheetState {
    Hidden,
    Loading {
        #[serde(skip)]
        fetch: SheetFetch,
    },
    Loaded {
        sheet: PropertySheet,
    },
    Failed {
        error: String,
    },
}

/// The read of a selection's sheet. It lives in the modal's data, so
/// closing or replacing the dialog drops it, and dropping it stops the read.
#[derive(Clone)]
pub struct SheetFetch(Arc<Fetch>);

struct Fetch {
    id: u64,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Drop for Fetch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SheetFetch {
    /// Reads the sheet of `paths` and fills it into the dialog holding this.
    /// Called with the modal locked, so the dialog is there by then.
    pub fn start(
        ctx: &MainWindowContext,
        vfs_id: VfsId,
        paths: Vec<PathBuf>,
    ) -> Result<Self, Error> {
        Self::start_with(ctx, vfs_id, paths, |_| true)
    }

    /// As `start`, of a volume by its root: without what the sheet says
    /// about the folder there.
    pub fn start_volume(
        ctx: &MainWindowContext,
        vfs_id: VfsId,
        root: PathBuf,
    ) -> Result<Self, Error> {
        Self::start_with(ctx, vfs_id, vec![root], |group| {
            group.fields.iter().any(|field| field.key == VOLUME_FIELD)
        })
    }

    fn start_with(
        ctx: &MainWindowContext,
        vfs_id: VfsId,
        paths: Vec<PathBuf>,
        keep: fn(&PropertyGroup) -> bool,
    ) -> Result<Self, Error> {
        let fs = ctx.fs()?;
        let id = NEXT_FETCH.fetch_add(1, Ordering::Relaxed);
        let ctx = ctx.clone();
        let task = tauri::async_runtime::spawn(async move {
            let state = match fs.fold_property_sheets(vfs_id, paths).await {
                Ok(mut sheet) => {
                    sheet.groups.retain(keep);
                    PropertySheetState::Loaded { sheet }
                }
                Err(e) => PropertySheetState::Failed {
                    error: e.to_string(),
                },
            };
            show(&ctx, id, state);
        });
        Ok(Self(Arc::new(Fetch { id, task })))
    }
}

/// Put `state` in the dialog, if it is still the one of fetch `id`.
fn show(ctx: &MainWindowContext, id: u64, state: PropertySheetState) {
    let _ = ctx.with_update(|gs| {
        if let Some(ModalData {
            kind: ModalDataKind::Properties { sheet, .. },
            ..
        }) = gs.modal.0.write().as_mut()
            && matches!(sheet, PropertySheetState::Loading { fetch } if fetch.0.id == id)
        {
            *sheet = state;
        }
        Ok(())
    });
}
