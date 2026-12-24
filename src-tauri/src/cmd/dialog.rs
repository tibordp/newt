use std::sync::Arc;

use newt_common::path::{VfsId, VfsPath};
use newt_engine::batch_rename::rule::Rule;
use newt_engine::filesystem::Filesystem;
use newt_engine::operation::OperationRequest;
use newt_engine::quick_open::QuickOpenOptions;
use newt_engine::vfs::{File, PathStyle};
use tauri::Manager;

use super::MODE_MASK;
use crate::common::Error;
use crate::main_window::batch_rename::{BatchRenameFilter, BatchRenameSession};
use crate::main_window::folder_size::{FolderSize, SizeScope};
use crate::main_window::pane::{FilterMode, is_folder};
use crate::main_window::property_sheet::{PropertySheetState, SheetFetch};
use crate::main_window::quick_open::QuickOpenRun;
use crate::main_window::{
    MainWindowContext, ModalContext, ModalData, ModalDataKind, PaneHandle, SharedTime, VfsTarget,
    VfsTargetKind,
};

/// Every dialog the host can open. Serialized as snake_case so the frontend
/// can keep sending string literals like `"navigate"` / `"mount_s3"` over
/// IPC — but a typo on either side now fails to compile rather than producing
/// `Error::Custom("unknown dialog: …")` at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DialogKind {
    Navigate,
    CreateDirectory,
    SelectByPattern,
    DeselectByPattern,
    CreateFile,
    CreateAndEdit,
    DirectoryProperties,
    /// Properties of the volume root containing the pane's current path
    /// (opened by clicking the free-space label in the pane header).
    RootProperties,
    Properties,
    Rename,
    BatchRename,
    Copy,
    Move,
    CreateArchive,
    ConnectRemote,
    MountSftp,
    MountS3,
    Search,
    /// Keyboard-launched quick sort menu, anchored to the pane header.
    Sort,
    /// The connect dialog, but scoped to a pane mount (VFS selector entry).
    MountRemote,
    QuickConnect,
    SelectVfs,
    HistoryBack,
    HistoryForward,
    History,
    CommandPalette,
    UserCommands,
    HotPaths,
    QuickOpen,
    Settings,
    Debug,
    ConnectionLog,
    About,
    ThirdPartyNotices,
}

/// Characters a *leaf name* typed into a dialog must not contain, because
/// the value is joined under `destination` as a single segment. Taken from
/// the destination's `PathStyle`: `\` separates on a Windows-styled
/// filesystem and is an ordinary filename character on a Unix one, where a
/// directory may legitimately be called `\`. To put an archive (or a copy)
/// inside a subdirectory, navigate the other pane there instead.
fn leaf_name_separators(ctx: &MainWindowContext, destination: &VfsPath) -> String {
    ctx.vfs_info()
        .ok()
        .and_then(|vi| vi.descriptor(destination.vfs_id))
        .map(|desc| desc.path_style())
        .unwrap_or(PathStyle::Unix)
        .separators()
        .iter()
        .collect()
}

/// The folder at `path` and its details. A pane keeps the path of a link it
/// went through, and metadata changes never reach a link's target, so for a
/// link both are the folder it leads to. `None` if it can't be read.
async fn stat_folder(fs: &dyn Filesystem, path: VfsPath) -> Option<(VfsPath, File)> {
    let entry = fs.file_info(path.clone(), false).await.ok()?;
    if !entry.is_symlink() {
        return Some((path, entry));
    }
    let target = fs.resolve_link(path).await.ok()?;
    let entry = fs.file_info(target.clone(), false).await.ok()?;
    Some((target, entry))
}

#[tauri::command]
#[specta::specta]
pub async fn dialog(
    ctx: MainWindowContext,
    dialog: DialogKind,
    pane_handle: Option<PaneHandle>,
) -> Result<(), Error> {
    // A split-root filesystem's drives are its entries in the selector:
    // asked for before it opens, so none arrive under a moving cursor.
    let split_roots = if dialog == DialogKind::SelectVfs {
        ctx.split_roots().await
    } else {
        Default::default()
    };
    let default_open_in = if ctx.connection_target().is_remote() {
        crate::connections::OpenIn::Pane
    } else {
        crate::connections::OpenIn::Window
    };
    let rt_state = {
        let app_handle = ctx.window().app_handle().clone();
        let global_ctx: tauri::State<crate::GlobalContext> = app_handle.state();
        global_ctx.runtime_state().state()
    };
    let folder = if dialog == DialogKind::DirectoryProperties {
        let pane = ctx
            .panes()
            .require(pane_handle.expect("a pane dialog names its pane"))?;
        let path = pane.path();
        // Only where a stat is cheap: an archive's waits for its index.
        let can_stat = ctx
            .vfs_info()?
            .descriptor(path.vfs_id)
            .is_some_and(|d| d.can_set_metadata());
        let stat = if can_stat {
            stat_folder(&*ctx.fs()?, path.clone()).await
        } else {
            None
        };
        Some((path, stat))
    } else {
        None
    };
    // Set when a SelectVfs modal wants per-target free space fetched
    // after opening: the volume path to stat for each target.
    let mut free_space_fetch: Option<Vec<VfsPath>> = None;
    // Set when a SelectVfs modal lists mounted volumes, fetched after
    // opening.
    let mut volume_fetch = false;
    ctx.with_update(|gs| {
        // Dialogs that need the pane fail while the window has none.
        let require_pane = || {
            gs.panes
                .require(pane_handle.expect("a pane dialog names its pane"))
        };
        let mut modal_state = gs.modal.0.write();
        *modal_state = Some(ModalData {
            kind: match dialog {
                DialogKind::Navigate => {
                    let pane = require_pane()?;
                    let path = pane.path();
                    let display_path = ctx.format_vfs_path(&path);
                    ModalDataKind::Navigate { path, display_path }
                }
                DialogKind::CreateDirectory => ModalDataKind::CreateDirectory {
                    path: require_pane()?.path(),
                },
                DialogKind::SelectByPattern | DialogKind::DeselectByPattern => {
                    ModalDataKind::SelectByPattern {
                        pattern: gs.select_pattern.lock().clone(),
                        subtract: dialog == DialogKind::DeselectByPattern,
                    }
                }
                DialogKind::CreateFile => ModalDataKind::CreateFile {
                    path: require_pane()?.path(),
                    open_editor: false,
                },
                DialogKind::CreateAndEdit => ModalDataKind::CreateFile {
                    path: require_pane()?.path(),
                    open_editor: true,
                },
                DialogKind::DirectoryProperties => {
                    let pane = require_pane()?;
                    // The pane may have moved on while the folder was read.
                    let (pane_path, stat) = folder.expect("read before opening");
                    let (target, dir_entry) = match stat {
                        Some((target, entry)) => (target, Some(entry)),
                        None => (pane_path.clone(), None),
                    };
                    let dir_entry = dir_entry.as_ref();

                    let descriptor = ctx
                        .vfs_info()
                        .ok()
                        .and_then(|vi| vi.descriptor(pane_path.vfs_id));
                    let can_set_metadata =
                        descriptor.as_ref().is_some_and(|d| d.can_set_metadata());
                    let sheet = match has_folder_sheet(&ctx, target.vfs_id)? {
                        true => PropertySheetState::Loading {
                            fetch: SheetFetch::start(
                                &ctx,
                                target.vfs_id,
                                vec![target.path.clone()],
                            )?,
                        },
                        false => PropertySheetState::Hidden,
                    };

                    let name = pane_path
                        .file_name()
                        .map(str::to_string)
                        .unwrap_or_else(|| pane_path.to_string());

                    let mode = dir_entry.and_then(|f| f.mode.as_ref().map(|m| m.0));

                    // Volume details only at the volume's own root (the
                    // stats' mount point where known, else the navigable
                    // root) — the header's free-space label opens
                    // RootProperties for the deep case.
                    let stats = pane.view_state().fs_stats.clone();
                    let at_volume_root = match stats
                        .as_ref()
                        .and_then(|s| s.volume())
                        .and_then(|v| v.mount_point.as_deref())
                    {
                        Some(mp) => pane_path.path == newt_common::path::PathBuf::from_wire_str(mp),
                        None => descriptor
                            .as_ref()
                            .is_some_and(|d| d.navigable_parent(&pane_path.path).is_none()),
                    };
                    let fs_stats = at_volume_root.then_some(stats).flatten();

                    ModalDataKind::Properties {
                        paths: vec![target.clone()],
                        can_set_metadata,
                        name,
                        size: dir_entry.and_then(|f| f.size),
                        allocated_size: dir_entry.and_then(|f| f.allocated_size),
                        folder_size: Some(FolderSize::new(&pane, pane_path, SizeScope::Folder)),
                        hard_links: dir_entry.and_then(|f| f.hard_links),
                        inode: dir_entry.and_then(|f| f.inode),
                        device_id: dir_entry.and_then(|f| f.device_id),
                        is_dir: true,
                        symlink: None,
                        special: None,
                        mode_set: mode.unwrap_or(0),
                        mode_clear: mode.map(|m| !m & MODE_MASK).unwrap_or(0),
                        has_mode: mode.is_some(),
                        owner: dir_entry.and_then(|f| f.user.clone()),
                        group: dir_entry.and_then(|f| f.group.clone()),
                        can_set_owner_by_name: descriptor
                            .as_ref()
                            .is_some_and(|d| d.can_set_owner_by_name()),
                        modified: SharedTime::of(dir_entry.map(|f| f.modified)),
                        accessed: SharedTime::of(dir_entry.map(|f| f.accessed)),
                        created: SharedTime::of(dir_entry.map(|f| f.created)),
                        can_set_created: descriptor.as_ref().is_some_and(|d| d.can_set_created()),
                        changed: SharedTime::of(dir_entry.map(|f| f.changed)),
                        sheet_tabs: sheet_tabs(&ctx, &sheet, target.vfs_id),
                        sheet,
                        has_security_page: has_security_page(&ctx, target.vfs_id),
                        fs_stats,
                    }
                }
                DialogKind::RootProperties => {
                    let pane = require_pane()?;
                    let pane_path = pane.path();
                    let fs_stats = pane.view_state().fs_stats.clone();

                    // The volume root the stats actually describe (the
                    // statvfs mount point — `/proc`, not `/`). Fall back
                    // to walking up to the navigable root for stats
                    // without one.
                    let root = match fs_stats
                        .as_ref()
                        .and_then(|s| s.volume())
                        .and_then(|v| v.mount_point.as_deref())
                    {
                        Some(mp) => newt_common::path::PathBuf::from_wire_str(mp),
                        None => {
                            let Some(descriptor) = ctx
                                .vfs_info()
                                .ok()
                                .and_then(|vi| vi.descriptor(pane_path.vfs_id))
                            else {
                                return Ok(());
                            };
                            let mut root = pane_path.path.clone();
                            while let Some(parent) = descriptor.navigable_parent(&root) {
                                root = parent;
                            }
                            root
                        }
                    };
                    let root_path = VfsPath::new(pane_path.vfs_id, root);
                    let name = ctx.format_vfs_path(&root_path);
                    let sheet = match has_folder_sheet(&ctx, root_path.vfs_id)? {
                        true => PropertySheetState::Loading {
                            fetch: SheetFetch::start_volume(
                                &ctx,
                                root_path.vfs_id,
                                root_path.path.clone(),
                            )?,
                        },
                        false => PropertySheetState::Hidden,
                    };

                    // The pane's listing stats describe this same volume;
                    // no stat of the root itself, so the file rows
                    // (mode/owner/times) stay hidden.
                    ModalDataKind::Properties {
                        paths: vec![root_path],
                        can_set_metadata: false,
                        name,
                        size: None,
                        allocated_size: None,
                        folder_size: None,
                        hard_links: None,
                        inode: None,
                        device_id: None,
                        is_dir: true,
                        symlink: None,
                        special: None,
                        mode_set: 0,
                        mode_clear: 0,
                        has_mode: false,
                        owner: None,
                        group: None,
                        can_set_owner_by_name: false,
                        modified: None,
                        accessed: None,
                        created: None,
                        can_set_created: false,
                        changed: None,
                        sheet,
                        sheet_tabs: Vec::new(),
                        has_security_page: false,
                        fs_stats,
                    }
                }
                DialogKind::Properties => {
                    let pane = require_pane()?;
                    // Display the real underlying paths in the properties
                    // dialog; for a SearchVfs entry the user expects to see
                    // where the file actually lives. The op execution path
                    // will redo dereferencing on its own (registry layer).
                    let paths = pane.get_effective_selection_dereferenced();
                    if paths.is_empty() {
                        return Ok(());
                    }
                    // We still need to look up the entries' display info
                    // (size, mode, ...) by their *in-pane* identity — not
                    // the dereferenced paths.
                    let keys = pane.effective_selection_keys();

                    let descriptor = ctx
                        .vfs_info()
                        .ok()
                        .and_then(|vi| vi.descriptor(pane.path().vfs_id));
                    let can_set_metadata =
                        descriptor.as_ref().is_some_and(|d| d.can_set_metadata());

                    // Sheet capability follows the *dereferenced* paths'
                    // VFS — a search-result entry gets its source VFS's
                    // sheet, not the search VFS's.
                    let sheet_vfs = paths[0].vfs_id;
                    let sheet_descriptor =
                        ctx.vfs_info().ok().and_then(|vi| vi.descriptor(sheet_vfs));

                    // Look up entries by *in-pane* identity (key) rather
                    // than basename — flat search results may share names.
                    let view_state = pane.view_state();
                    let view_files = view_state.files();
                    let files: Vec<&newt_engine::vfs::File> = keys
                        .iter()
                        .filter_map(|key| view_files.iter().find(|f| f.key() == key))
                        .collect();

                    if files.is_empty() {
                        return Ok(());
                    }

                    let name = if files.len() == 1 {
                        files[0].name.clone()
                    } else {
                        format!("{} items", files.len())
                    };

                    let size = if files.iter().all(|f| f.size.is_some()) {
                        Some(files.iter().map(|f| f.size.unwrap_or(0)).sum())
                    } else {
                        None
                    };

                    let allocated_size = if files.iter().all(|f| f.allocated_size.is_some()) {
                        Some(files.iter().map(|f| f.allocated_size.unwrap_or(0)).sum())
                    } else {
                        None
                    };

                    let folder_size = files.iter().any(|f| is_folder(f)).then(|| {
                        FolderSize::new(
                            &pane,
                            view_state.path.clone(),
                            SizeScope::Entries(Arc::new(keys.iter().cloned().collect())),
                        )
                    });

                    let (hard_links, inode, device_id) = if files.len() == 1 {
                        (files[0].hard_links, files[0].inode, files[0].device_id)
                    } else {
                        (None, None, None)
                    };

                    let is_dir = files.len() == 1 && files[0].is_dir;
                    let symlink = if files.len() == 1 {
                        files[0].symlink.clone()
                    } else {
                        None
                    };
                    let special = match files.as_slice() {
                        [file] => file.mode.as_ref().and_then(|mode| mode.special()),
                        _ => None,
                    };

                    // Tri-state mode: mode_set = bits ON in ALL files,
                    // mode_clear = bits OFF in ALL files.
                    // Bits in neither are indeterminate (mixed).
                    let has_mode = files.iter().any(|f| f.mode.is_some());
                    let (mode_set, mode_clear) = if has_mode {
                        let all_set = files.iter().fold(MODE_MASK, |acc, f| {
                            acc & f.mode.as_ref().map(|m| m.0).unwrap_or(0)
                        });
                        let all_clear = files.iter().fold(MODE_MASK, |acc, f| {
                            acc & !f.mode.as_ref().map(|m| m.0).unwrap_or(0) & MODE_MASK
                        });
                        (all_set, all_clear)
                    } else {
                        (0, 0)
                    };

                    // Owner/group: show only if identical across all files
                    let owner = if let Some(first) = files[0].user.as_ref() {
                        if files.iter().all(|f| f.user.as_ref() == Some(first)) {
                            Some(first.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let group = if let Some(first) = files[0].group.as_ref() {
                        if files.iter().all(|f| f.group.as_ref() == Some(first)) {
                            Some(first.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    // Fetch sheets from file entries only where directories
                    // are synthetic (S3 prefixes — nothing to head); the
                    // apply still targets the whole selection, so recursive
                    // prefix apply keeps working.
                    let sheet = match sheet_descriptor {
                        Some(d) if !d.property_tabs().is_empty() => {
                            let sheet_paths: Vec<_> = if d.can_stat_directories() {
                                paths.iter().map(|p| p.path.clone()).collect()
                            } else {
                                keys.iter()
                                    .zip(paths.iter())
                                    .filter_map(|(key, p)| {
                                        let f = view_files.iter().find(|f| f.key() == key)?;
                                        (!f.is_dir).then(|| p.path.clone())
                                    })
                                    .collect()
                            };
                            if sheet_paths.is_empty() {
                                PropertySheetState::Hidden
                            } else {
                                PropertySheetState::Loading {
                                    fetch: SheetFetch::start(&ctx, sheet_vfs, sheet_paths)?,
                                }
                            }
                        }
                        _ => PropertySheetState::Hidden,
                    };

                    ModalDataKind::Properties {
                        paths,
                        can_set_metadata,
                        name,
                        size,
                        allocated_size,
                        folder_size,
                        hard_links,
                        inode,
                        device_id,
                        is_dir,
                        symlink,
                        special,
                        mode_set,
                        mode_clear,
                        has_mode,
                        owner,
                        group,
                        can_set_owner_by_name: descriptor
                            .as_ref()
                            .is_some_and(|d| d.can_set_owner_by_name()),
                        modified: SharedTime::of(files.iter().map(|f| f.modified)),
                        accessed: SharedTime::of(files.iter().map(|f| f.accessed)),
                        created: SharedTime::of(files.iter().map(|f| f.created)),
                        can_set_created: descriptor.as_ref().is_some_and(|d| d.can_set_created()),
                        changed: SharedTime::of(files.iter().map(|f| f.changed)),
                        sheet_tabs: sheet_tabs(&ctx, &sheet, sheet_vfs),
                        sheet,
                        has_security_page: files.len() == 1 && has_security_page(&ctx, sheet_vfs),
                        fs_stats: None,
                    }
                }
                DialogKind::Rename => {
                    let pane = require_pane()?;
                    // Focused rather than the selection — F2 renames what's
                    // under the cursor. `actionable_focus` so that `..` opens
                    // no dialog at all.
                    let name = match pane.view_state().actionable_focus() {
                        Some(name) => name.clone(),
                        None => return Ok(()),
                    };
                    ModalDataKind::Rename {
                        base_path: pane.path(),
                        name,
                        is_dir: pane.is_focused_dir(),
                    }
                }
                DialogKind::BatchRename => {
                    let pane = require_pane()?;
                    let Some((session, title)) = BatchRenameSession::open(&ctx, &pane) else {
                        return Ok(());
                    };
                    ModalDataKind::BatchRename {
                        title,
                        defaults: rt_state.batch_rename.clone(),
                        preview: session.preview(),
                        session,
                    }
                }
                DialogKind::Copy | DialogKind::Move => {
                    let pane = require_pane()?;
                    // Op runner derefs at the registry layer too, but
                    // emitting deref'd paths here keeps the confirmation
                    // copy showing where the bytes actually come from.
                    let sources = pane.get_effective_selection_dereferenced();
                    if sources.is_empty() {
                        return Ok(());
                    }
                    let other_pane = gs.other_pane(pane_handle.unwrap())?;
                    let destination = other_pane.path();
                    let display_destination = ctx.format_vfs_path(&destination);
                    let summary = if sources.len() == 1 {
                        sources[0]
                            .file_name()
                            .map(str::to_string)
                            .unwrap_or_default()
                    } else {
                        format!("{} items", sources.len())
                    };
                    let default_name = if sources.len() == 1 {
                        sources[0].file_name().map(str::to_string)
                    } else {
                        None
                    };
                    let default_name_is_dir = match pane.effective_selection_keys().as_slice() {
                        [key] => pane.is_dir_entry(key),
                        _ => false,
                    };
                    let name_separators = leaf_name_separators(&ctx, &destination);
                    let is_object = |path: &VfsPath| {
                        ctx.vfs_info()
                            .ok()
                            .and_then(|vi| vi.descriptor(path.vfs_id))
                            .is_some_and(|d| d.type_name() == "s3")
                    };
                    let stock = ctx.vfs_info()?.stock_copy_options(&sources);
                    ModalDataKind::CopyMove {
                        object_destination: is_object(&destination),
                        object_source: sources.iter().any(is_object),
                        default_name,
                        default_name_is_dir,
                        name_separators,
                        // Frontend distinguishes copy/move by this string.
                        kind: match dialog {
                            DialogKind::Copy => "copy".to_string(),
                            DialogKind::Move => "move".to_string(),
                            _ => unreachable!(),
                        },
                        sources,
                        destination,
                        display_destination,
                        summary,
                        defaults: rt_state.copy_move.over(stock.clone()),
                        stock,
                    }
                }
                DialogKind::CreateArchive => {
                    let pane = require_pane()?;
                    let sources = pane.get_effective_selection_dereferenced();
                    if sources.is_empty() {
                        return Ok(());
                    }
                    let other_pane = gs.other_pane(pane_handle.unwrap())?;
                    let destination = other_pane.path();
                    let display_destination = ctx.format_vfs_path(&destination);
                    let summary = if sources.len() == 1 {
                        sources[0]
                            .file_name()
                            .map(str::to_string)
                            .unwrap_or_default()
                    } else {
                        format!("{} items", sources.len())
                    };
                    // Single selection → its stem; multiple → the directory
                    // they sit in.
                    let default_name = if sources.len() == 1 {
                        sources[0]
                            .file_name()
                            .map(|name| match name.rsplit_once('.') {
                                Some((stem, _)) if !stem.is_empty() => stem.to_string(),
                                _ => name.to_string(),
                            })
                            .unwrap_or_default()
                    } else {
                        sources[0]
                            .parent()
                            .and_then(|p| p.file_name().map(str::to_string))
                            .unwrap_or_else(|| "archive".to_string())
                    };
                    let settings = ctx.preferences().load();
                    let prefs = &settings.archives;
                    let name_separators = leaf_name_separators(&ctx, &destination);
                    ModalDataKind::CreateArchive {
                        sources,
                        name_separators,
                        destination,
                        display_destination,
                        summary,
                        default_name,
                        defaults: crate::main_window::ArchiveDialogDefaults {
                            format: prefs.default_format.into(),
                            preserve_symlinks: prefs.preserve_symlinks,
                            zip_level: prefs.zip_level,
                            sevenz_level: prefs.sevenz_level,
                            gzip_level: prefs.gzip_level,
                            xz_level: prefs.xz_level,
                            zstd_level: prefs.zstd_level,
                        },
                    }
                }
                DialogKind::ConnectRemote | DialogKind::MountRemote => {
                    ModalDataKind::ConnectRemote {
                        initial: crate::connections::ConnectionKind::Ssh {
                            host: String::new(),
                            forward_agent: false,
                            login_shell: true,
                        },
                        // MountRemote comes from the VFS selector, whose other
                        // entries all mount into the pane — default to that
                        // scope regardless of session.
                        default_open_in: if dialog == DialogKind::MountRemote {
                            crate::connections::OpenIn::Pane
                        } else {
                            default_open_in
                        },
                        edit: None,
                        connect_on_open: false,
                    }
                }
                DialogKind::MountSftp => ModalDataKind::MountSftp {
                    host: String::new(),
                    edit: None,
                    connect_on_open: false,
                },
                DialogKind::MountS3 => ModalDataKind::MountS3 {
                    initial: None,
                    edit: None,
                    connect_on_open: false,
                },
                DialogKind::Search => {
                    let pane = require_pane()?;
                    let path = pane.path();
                    // cmd+f inside a search refines it: re-root the dialog
                    // at the original search root and prefill its params.
                    let refine = ctx.vfs_info().ok().and_then(|vi| {
                        let desc = vi.descriptor(path.vfs_id)?;
                        let params = desc.search_params()?;
                        Some((vi.origin(path.vfs_id)?, params))
                    });
                    let (path, prefill) = match refine {
                        Some((root, params)) => (root, Some(params)),
                        None => (path, None),
                    };
                    let display_path = ctx.format_vfs_path(&path);
                    let metadata_traits = ctx
                        .vfs_info()
                        .ok()
                        .and_then(|vi| vi.descriptor(path.vfs_id))
                        .map(|desc| desc.metadata_traits())
                        .unwrap_or_default();
                    ModalDataKind::Search {
                        path,
                        display_path,
                        prefill,
                        defaults: rt_state.search.clone(),
                        metadata_traits,
                    }
                }
                DialogKind::Sort => {
                    let pane = require_pane()?;
                    ModalDataKind::SortMenu {
                        sorting: pane.view_state().sorting.clone(),
                        folders_first: ctx.preferences().load().appearance.folders_first,
                    }
                }
                DialogKind::QuickConnect => {
                    let app_handle = ctx.window().app_handle().clone();
                    let global_ctx: tauri::State<crate::GlobalContext> = app_handle.state();
                    let config_dir = global_ctx.preferences().config_dir().to_path_buf();
                    let (connections, problem) =
                        match crate::connections::load_connections(&config_dir) {
                            Ok(connections) => (connections, None),
                            Err(problem) => (Vec::new(), Some(problem)),
                        };
                    // Hide any recent that now matches a saved profile — the
                    // profile is already one keystroke away in this palette.
                    let saved: std::collections::HashSet<String> =
                        connections.iter().map(|c| c.kind.identity()).collect();
                    let recent_connections = rt_state
                        .recent_connections
                        .iter()
                        .filter(|r| !saved.contains(&r.kind.identity()))
                        .cloned()
                        .collect();
                    ModalDataKind::QuickConnect {
                        connections,
                        recent_connections,
                        problem,
                    }
                }
                DialogKind::SelectVfs => {
                    let targets = ctx.compute_vfs_targets(&split_roots)?;
                    free_space_fetch = Some(free_space_queries(&ctx, &targets));
                    volume_fetch = ctx.preferences().load().hot_paths.mounts_in_vfs_selector;
                    ModalDataKind::SelectVfs { targets }
                }
                DialogKind::HistoryBack | DialogKind::HistoryForward | DialogKind::History => {
                    let pane = require_pane()?;
                    let (entries, current_index) = pane.history_entries();
                    // The list is ordered forward-on-top, back-on-bottom (see
                    // Pane::history_entries). So alt+left (back) steps DOWN
                    // (+1 list index) and alt+right (forward) steps UP (-1).
                    ModalDataKind::HistoryNavigator {
                        entries,
                        current_index,
                        initial_direction: if dialog == DialogKind::HistoryForward {
                            -1
                        } else {
                            1
                        },
                        persistent: dialog == DialogKind::History,
                    }
                }
                DialogKind::CommandPalette => ModalDataKind::CommandPalette {
                    category_filter: None,
                },
                DialogKind::UserCommands => ModalDataKind::CommandPalette {
                    category_filter: Some("User".to_string()),
                },
                DialogKind::HotPaths => ModalDataKind::HotPaths,
                DialogKind::QuickOpen => {
                    let root = require_pane()?.path();
                    let quick_open = &ctx.preferences().load().quick_open;
                    let options = QuickOpenOptions {
                        show_hidden: gs.display_options.0.read().show_hidden,
                        follow_symlinks: quick_open.follow_symlinks,
                        gitignore: quick_open.gitignore,
                        exclude: quick_open.exclude.clone(),
                        limit: quick_open.limit,
                        skip_packages: quick_open.skip_packages,
                    };
                    ModalDataKind::QuickOpen {
                        root_display: ctx.format_vfs_path(&root),
                        run: QuickOpenRun::start(&ctx, root.clone(), options)?,
                        root,
                        update: None,
                    }
                }
                DialogKind::Settings => ModalDataKind::Settings {
                    can_reveal: ctx
                        .vfs_info()
                        .is_ok_and(|info| info.host_local_vfs_id().is_some()),
                    association: None,
                    query: None,
                },
                DialogKind::Debug => {
                    if !cfg!(debug_assertions) {
                        return Err(Error::Custom(
                            "debug dialog is only available in debug builds".into(),
                        ));
                    }
                    ModalDataKind::Debug
                }
                DialogKind::ConnectionLog => ModalDataKind::ConnectionLog,
                DialogKind::About => ModalDataKind::About {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    git_revision: option_env!("NEWT_GIT_REVISION").map(|s| s.to_string()),
                    target_triple: env!("NEWT_TARGET_TRIPLE").to_string(),
                },
                DialogKind::ThirdPartyNotices => ModalDataKind::ThirdPartyNotices,
            },
            context: ModalContext { pane_handle },
        });

        Ok(())
    })?;

    if let Some(queries) = free_space_fetch {
        spawn_free_space_fetch(&ctx, queries);
    }
    if volume_fetch {
        spawn_volume_fetch(&ctx);
    }

    Ok(())
}

/// The volume path to stat for each target that has free space to show:
/// drives, volumes, and whole filesystems that report stats at all
/// (skipping pointless RPCs on S3 & co).
fn free_space_queries(ctx: &MainWindowContext, targets: &[VfsTarget]) -> Vec<VfsPath> {
    targets
        .iter()
        .filter_map(|t| {
            let vfs_id = t.vfs_id?;
            let path = match &t.path {
                Some(path) => path.clone(),
                None => {
                    let d = ctx.vfs_info().ok()?.descriptor(vfs_id)?;
                    if !d.can_fs_stats() {
                        return None;
                    }
                    newt_common::path::PathBuf::root()
                }
            };
            Some(VfsPath::new(vfs_id, path))
        })
        .collect()
}

/// The target a free-space query was made for, if the open selector still
/// has it.
fn queried_target<'a>(targets: &'a mut [VfsTarget], query: &VfsPath) -> Option<&'a mut VfsTarget> {
    let root = newt_common::path::PathBuf::root();
    targets
        .iter_mut()
        .find(|t| t.vfs_id == Some(query.vfs_id) && *t.path.as_ref().unwrap_or(&root) == query.path)
}

/// Fill per-target free space in an open SelectVfs modal (open-then-fill,
/// one patch per result as it lands — a dead network drive delays only its
/// own entry, never the dropdown). Each result goes to the target it was
/// queried for, if the selector still lists it.
fn spawn_free_space_fetch(ctx: &MainWindowContext, queries: Vec<VfsPath>) {
    let ctx = ctx.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(fs) = ctx.fs() else { return };
        let mut join_set = tokio::task::JoinSet::new();
        for path in queries {
            let fs = fs.clone();
            join_set.spawn(async move {
                let stats = fs.fs_stats(path.clone()).await;
                (path, stats)
            });
        }
        while let Some(res) = join_set.join_next().await {
            let Ok((path, Ok(Some(stats)))) = res else {
                continue;
            };
            let _ = ctx.with_update(|gs| {
                let mut modal = gs.modal.0.write();
                if let Some(ModalData {
                    kind: ModalDataKind::SelectVfs { targets },
                    ..
                }) = modal.as_mut()
                    && let Some(target) = queried_target(targets, &path)
                {
                    target.available_bytes = Some(stats.available_bytes());
                }
                Ok(())
            });
        }
    });
}

/// List the volumes of the filesystems that are a machine's own — the
/// session's root, and this computer's, mounted into a remote session —
/// into an open SelectVfs modal, each after its filesystem. Queried when
/// the selector opens rather than kept current, and filled in after it
/// has opened: listing them stats each mount, and a dead network mount
/// must not stall the dropdown.
fn spawn_volume_fetch(ctx: &MainWindowContext) {
    if let Ok(provider) = ctx.hot_paths_provider() {
        spawn_volume_fill(ctx, VfsId::ROOT, provider);
    }
    if let Some(id) = ctx
        .vfs_info()
        .ok()
        .and_then(|info| info.host_local_vfs_id())
        && id != VfsId::ROOT
    {
        spawn_volume_fill(ctx, id, Arc::new(newt_engine::hot_paths::Local::new()));
    }
}

/// Volumes `provider` lists, as volumes of filesystem `vfs_id` (both
/// providers describe the machine's root filesystem).
fn spawn_volume_fill(
    ctx: &MainWindowContext,
    vfs_id: VfsId,
    provider: Arc<dyn newt_engine::hot_paths::HotPathsProvider>,
) {
    use newt_engine::hot_paths::HotPathCategory;

    let ctx = ctx.clone();
    tauri::async_runtime::spawn(async move {
        let entries = match provider.system_hot_paths().await {
            Ok(entries) => entries,
            Err(e) => {
                log::warn!("listing volumes for the VFS selector failed: {e}");
                return;
            }
        };
        let Some(display_name) = ctx
            .vfs_info()
            .ok()
            .and_then(|info| info.display_name(vfs_id))
        else {
            return;
        };
        let volumes: Vec<VfsTarget> = entries
            .into_iter()
            .filter(|e| e.category == HotPathCategory::Mount)
            .map(|e| {
                let mounted = e.path.as_ref().expect("a system hot path has a path");
                let path = VfsPath::new(vfs_id, mounted.path.clone());
                // Where a network volume points says more than where
                // it's mounted.
                let detail = e
                    .volume
                    .as_ref()
                    .and_then(|v| v.target.clone())
                    .unwrap_or_else(|| ctx.format_vfs_path(&path));
                VfsTarget {
                    kind: VfsTargetKind::Volume,
                    vfs_id: Some(vfs_id),
                    type_name: String::new(),
                    display_name: display_name.clone(),
                    label: e.name,
                    detail: Some(detail),
                    mount_dialog: None,
                    path: Some(path.path),
                    volume: e.volume,
                    available_bytes: None,
                }
            })
            .collect();

        let mut added = Vec::new();
        let _ = ctx.with_update(|gs| {
            let mut modal = gs.modal.0.write();
            let Some(ModalData {
                kind: ModalDataKind::SelectVfs { targets },
                ..
            }) = modal.as_mut()
            else {
                return Ok(());
            };
            // After the filesystem and any volumes already listed for it.
            let Some(owner) = targets
                .iter()
                .position(|t| t.kind == VfsTargetKind::Mounted && t.vfs_id == Some(vfs_id))
            else {
                return Ok(());
            };
            let mut at = owner + 1;
            while targets
                .get(at)
                .is_some_and(|t| t.kind == VfsTargetKind::Volume)
            {
                at += 1;
            }
            for mut volume in volumes {
                // A drive the selector already lists isn't repeated.
                let listed = targets
                    .iter()
                    .any(|t| t.vfs_id == volume.vfs_id && t.path == volume.path);
                if listed {
                    continue;
                }
                volume.type_name = targets[owner].type_name.clone();
                added.extend(volume.path.clone().map(|p| VfsPath::new(vfs_id, p)));
                targets.insert(at, volume);
                at += 1;
            }
            // Listed with its volumes, the filesystem is its root.
            if at > owner + 1 {
                let root = VfsPath::new(vfs_id, newt_common::path::PathBuf::root());
                targets[owner].detail = Some(ctx.format_vfs_path(&root));
            }
            Ok(())
        });
        spawn_free_space_fetch(&ctx, added);
    });
}

// ---------------------------------------------------------------------------
// cmd_* dialog-opening commands
//
// Each is a thin shim that calls `dialog()` with a hard-coded dialog name.
// They exist so that the `cmd_` prefix is visible to the middleware in
// `create_handler`, which closes the current modal before forwarding.
// ---------------------------------------------------------------------------

macro_rules! cmd_dialog {
    ($name:ident, $dialog:expr) => {
        #[tauri::command]
        #[specta::specta]
        pub async fn $name(ctx: MainWindowContext, pane_handle: PaneHandle) -> Result<(), Error> {
            dialog(ctx, $dialog, Some(pane_handle)).await
        }
    };
}

cmd_dialog!(cmd_rename, DialogKind::Rename);
cmd_dialog!(cmd_batch_rename, DialogKind::BatchRename);
cmd_dialog!(cmd_properties, DialogKind::Properties);
cmd_dialog!(cmd_directory_properties, DialogKind::DirectoryProperties);
cmd_dialog!(cmd_create_directory, DialogKind::CreateDirectory);
cmd_dialog!(cmd_select_by_pattern, DialogKind::SelectByPattern);
cmd_dialog!(cmd_deselect_by_pattern, DialogKind::DeselectByPattern);
cmd_dialog!(cmd_create_file, DialogKind::CreateFile);
cmd_dialog!(cmd_create_and_edit, DialogKind::CreateAndEdit);
cmd_dialog!(cmd_navigate, DialogKind::Navigate);
cmd_dialog!(cmd_copy, DialogKind::Copy);
cmd_dialog!(cmd_move, DialogKind::Move);
cmd_dialog!(cmd_create_archive, DialogKind::CreateArchive);
cmd_dialog!(cmd_connect_remote, DialogKind::ConnectRemote);
cmd_dialog!(cmd_select_vfs, DialogKind::SelectVfs);
cmd_dialog!(cmd_history_back, DialogKind::HistoryBack);
cmd_dialog!(cmd_history_forward, DialogKind::HistoryForward);
cmd_dialog!(cmd_history, DialogKind::History);
cmd_dialog!(cmd_quick_connect, DialogKind::QuickConnect);
cmd_dialog!(cmd_mount_s3, DialogKind::MountS3);
cmd_dialog!(cmd_mount_sftp, DialogKind::MountSftp);
cmd_dialog!(cmd_sort, DialogKind::Sort);
/// cmd+f. Unlike the other dialog shims this one isn't built with
/// `cmd_dialog!`: on a search VFS the dialog reopens pre-filled to refine
/// the current search (`VfsDescriptor::search_params`); on any other VFS
/// that opts out of recursive search (`VfsDescriptor::can_search`), we
/// transparently fall back to opening the in-pane quick filter — the
/// same effect as pressing `/`.
#[tauri::command]
#[specta::specta]
pub async fn cmd_start_search(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
) -> Result<(), Error> {
    let supports_search = ctx.with_pane_update(pane_handle, |_, pane| {
        Ok(ctx
            .vfs_info()
            .ok()
            .and_then(|vi| vi.descriptor(pane.path().vfs_id))
            .is_none_or(|d| d.can_search() || d.search_params().is_some()))
    })?;

    if supports_search {
        dialog(ctx, DialogKind::Search, Some(pane_handle)).await
    } else {
        ctx.with_pane_update(pane_handle, |_, pane| {
            pane.view_state_mut()
                .set_filter_with_mode(Some(String::new()), FilterMode::Filter);
            Ok(())
        })
    }
}
cmd_dialog!(cmd_command_palette, DialogKind::CommandPalette);
cmd_dialog!(cmd_user_commands, DialogKind::UserCommands);
cmd_dialog!(cmd_hot_paths, DialogKind::HotPaths);
cmd_dialog!(cmd_quick_open, DialogKind::QuickOpen);

/// The Batch Rename dialog's session, if it's open.
fn batch_rename_session(ctx: &MainWindowContext) -> Option<BatchRenameSession> {
    match &*ctx.modal().0.read() {
        Some(ModalData {
            kind: ModalDataKind::BatchRename { session, .. },
            ..
        }) => Some(session.clone()),
        _ => None,
    }
}

/// The Batch Rename dialog's rule changed.
#[tauri::command]
#[specta::specta]
pub fn batch_rename_set_rule(ctx: MainWindowContext, rule: Rule) {
    if let Some(session) = batch_rename_session(&ctx) {
        session.set_rule(&ctx, rule);
    }
}

/// The rows the Batch Rename list shows moved.
#[tauri::command]
#[specta::specta]
pub fn batch_rename_set_viewport(ctx: MainWindowContext, first: u32, count: u32) {
    if let Some(session) = batch_rename_session(&ctx) {
        session.set_viewport(&ctx, first as usize, count as usize);
    }
}

#[tauri::command]
#[specta::specta]
pub fn batch_rename_set_filter(ctx: MainWindowContext, filter: BatchRenameFilter) {
    if let Some(session) = batch_rename_session(&ctx) {
        session.set_filter(&ctx, filter);
    }
}

/// The position of the next (or previous) row with a problem after
/// `from` among the rows shown.
#[tauri::command]
#[specta::specta]
pub fn batch_rename_find_problem(
    ctx: MainWindowContext,
    from: Option<u32>,
    forward: bool,
) -> Option<u32> {
    batch_rename_session(&ctx)?.find_problem(from, forward)
}

/// Rename as the preview shows, and close the dialog. Once done, the pane
/// selects the renamed entries under their new names.
#[tauri::command]
#[specta::specta]
pub async fn batch_rename_start(ctx: MainWindowContext, rule: Rule) -> Result<(), Error> {
    let (session, pane_handle) = match &*ctx.modal().0.read() {
        Some(ModalData {
            kind: ModalDataKind::BatchRename { session, .. },
            context,
        }) => (session.clone(), context.pane_handle),
        _ => return Ok(()),
    };
    let (folders, in_pane) = session
        .request(&ctx, rule)
        .await
        .ok_or_else(|| Error::Custom("Nothing to rename".into()))?;
    let cb_ctx = ctx.clone();
    let on_completed = Box::new(move || {
        tauri::async_runtime::spawn(async move {
            let _ = cb_ctx
                .with_update_async(|gs| async move {
                    let Some(pane_handle) = pane_handle else {
                        return Ok(());
                    };
                    let pane = gs.panes.require(pane_handle)?;
                    let focused = pane.view_state().focused.clone();
                    pane.refresh(None, true).await?;
                    let focus = focused.and_then(|f| {
                        in_pane
                            .iter()
                            .find(|(old, _)| *old == f)
                            .map(|(_, new)| new.clone())
                    });
                    let selected = in_pane.into_iter().map(|(_, new)| new).collect();
                    pane.view_state_mut().set_selection(selected, focus);
                    Ok(())
                })
                .await;
        });
    });
    super::operations::start_operation_with_callback(
        ctx.clone(),
        OperationRequest::BatchRename { folders },
        Some(on_completed),
    )
    .await?;
    ctx.with_update(|gs| {
        gs.close_modal();
        Ok(())
    })
}

/// Whether a folder has a sheet: only where folders are real, not made up
/// from the names of objects.
fn has_folder_sheet(ctx: &MainWindowContext, vfs_id: VfsId) -> Result<bool, Error> {
    let descriptor = ctx.vfs_info()?.descriptor(vfs_id);
    Ok(descriptor.is_some_and(|d| !d.property_tabs().is_empty() && d.can_stat_directories()))
}

/// The tabs of an open dialog's sheet.
fn sheet_tabs(ctx: &MainWindowContext, sheet: &PropertySheetState, vfs_id: VfsId) -> Vec<String> {
    if matches!(sheet, PropertySheetState::Hidden) {
        return Vec::new();
    }
    let descriptor = ctx.vfs_info().ok().and_then(|vi| vi.descriptor(vfs_id));
    descriptor
        .map(|d| d.property_tabs().iter().map(|t| t.to_string()).collect())
        .unwrap_or_default()
}

fn has_security_page(ctx: &MainWindowContext, vfs_id: VfsId) -> bool {
    cfg!(windows) && ctx.vfs_info().is_ok_and(|vi| vi.is_host_local(vfs_id))
}

/// Open Windows's own security page for the file the open Properties dialog
/// is about.
#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn show_security_page(ctx: MainWindowContext) -> Result<(), Error> {
    let path = match &*ctx.modal().0.read() {
        Some(ModalData {
            kind:
                ModalDataKind::Properties {
                    paths,
                    has_security_page: true,
                    ..
                },
            ..
        }) => paths[0].path.clone(),
        _ => return Ok(()),
    };
    crate::main_window::shell_menu::show_security_page(&ctx, &path).await
}

#[cfg(not(windows))]
#[tauri::command]
#[specta::specta]
pub async fn show_security_page() -> Result<(), Error> {
    Err(Error::Custom(
        "The security page is only available on Windows".into(),
    ))
}

/// Calculate the size of the folders the open Properties dialog is about.
#[tauri::command]
#[specta::specta]
pub fn calculate_folder_size(ctx: MainWindowContext) -> Result<(), Error> {
    let folder_size = match &*ctx.modal().0.read() {
        Some(ModalData {
            kind: ModalDataKind::Properties { folder_size, .. },
            ..
        }) => folder_size.clone(),
        _ => None,
    };
    if let Some(folder_size) = folder_size {
        folder_size.calculate();
    }
    ctx.publish()
}

/// The Go to File palette's query changed.
#[tauri::command]
#[specta::specta]
pub fn quick_open_query(ctx: MainWindowContext, query: String) {
    if let Some(ModalData {
        kind: ModalDataKind::QuickOpen { run, .. },
        ..
    }) = &*ctx.modal().0.read()
    {
        run.set_query(query);
    }
}

/// Close the Go to File palette and focus `rel`, a path below its root
/// whose entry's key starts at byte `key_start`, in the pane it was opened
/// from.
#[tauri::command]
#[specta::specta]
pub async fn quick_open_accept(
    ctx: MainWindowContext,
    rel: String,
    key_start: u32,
) -> Result<(), Error> {
    ctx.with_update_async(|gs| async move {
        let Some(ModalData {
            kind: ModalDataKind::QuickOpen { root, .. },
            context,
        }) = gs.modal.0.read().clone()
        else {
            return Ok(());
        };
        gs.close_modal();
        let pane = gs.panes.require(context.pane_handle.unwrap())?;
        pane.reveal(root.join(&rel), Some(&rel[key_start as usize..]))
            .await
    })
    .await
}
cmd_dialog!(cmd_open_settings, DialogKind::Settings);

/// Settings, on the Associations row that decides the focused entry — or
/// offering to add one for its extension or name.
#[tauri::command]
#[specta::specta]
pub fn cmd_change_association(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
) -> Result<(), Error> {
    use crate::preferences::schema::AssociationKind;
    let pane = ctx.panes().require(pane_handle)?;
    let Some(file) = pane.get_focused_file_info().filter(|f| f.name != "..") else {
        return Ok(());
    };
    drop(pane);
    let kind = if file.is_dir {
        AssociationKind::Directory
    } else {
        AssociationKind::File
    };
    let (pattern, exists) = ctx
        .preferences()
        .associations()
        .pattern_for(&file.name, kind);
    let can_reveal = ctx
        .vfs_info()
        .is_ok_and(|info| info.host_local_vfs_id().is_some());
    ctx.with_update(|gs| {
        *gs.modal.0.write() = Some(ModalData {
            kind: ModalDataKind::Settings {
                can_reveal,
                association: Some(crate::main_window::AssociationFocus {
                    pattern,
                    kind,
                    exists,
                }),
                query: None,
            },
            context: ModalContext {
                pane_handle: Some(pane_handle),
            },
        });
        Ok(())
    })
}

/// Settings, with its search holding `query`: a dialog's link to the
/// setting behind one of its controls.
#[tauri::command]
#[specta::specta]
pub fn open_settings_at(ctx: MainWindowContext, query: String) -> Result<(), Error> {
    let can_reveal = ctx
        .vfs_info()
        .is_ok_and(|info| info.host_local_vfs_id().is_some());
    ctx.with_update(|gs| {
        *gs.modal.0.write() = Some(ModalData {
            kind: ModalDataKind::Settings {
                can_reveal,
                association: None,
                query: Some(query),
            },
            context: ModalContext { pane_handle: None },
        });
        Ok(())
    })
}
cmd_dialog!(cmd_debug, DialogKind::Debug);
cmd_dialog!(cmd_connection_log, DialogKind::ConnectionLog);
cmd_dialog!(cmd_about, DialogKind::About);

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use newt_common::path::PathBuf;
    use newt_engine::vfs::{LocalVfs, VfsRegistry, VfsRegistryFs};
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[tokio::test]
    async fn directory_properties_describe_the_folder_itself() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonicalize");
        let folder = root.join("folder");
        std::fs::create_dir(&folder).expect("mkdir");
        let chmod = |path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod")
        };
        chmod(&root, 0o700);
        chmod(&folder, 0o755);
        let link = root.join("link");
        symlink(&folder, &link).expect("symlink");

        let fs = VfsRegistryFs::new(Arc::new(VfsRegistry::with_root(Arc::new(LocalVfs::new()))));
        let at = |path| VfsPath::new(VfsId::ROOT, PathBuf::from_native(path));
        for path in [&folder, &link] {
            let (target, entry) = stat_folder(&fs, at(path)).await.expect("stat");
            assert_eq!(target, at(&folder));
            assert_eq!(entry.mode.expect("mode").0 & 0o7777, 0o755);
        }
        assert!(stat_folder(&fs, at(&root.join("gone"))).await.is_none());
    }
}
