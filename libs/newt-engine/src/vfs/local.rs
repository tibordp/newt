#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::prelude::MetadataExt;
use std::path::Path as StdPath;
use std::sync::Arc;

use log::debug;
#[cfg(not(target_os = "macos"))]
use log::warn;
#[cfg(not(target_os = "macos"))]
use notify::event::RemoveKind;
#[cfg(not(target_os = "macos"))]
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
#[cfg(not(target_os = "macos"))]
use parking_lot::Mutex;
#[cfg(unix)]
use parking_lot::RwLock;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::vfs::{File, FileChunk, FsStats, Mode, Symlink, ToUnix, UserGroup};
use newt_common::Error;
use newt_common::path::{Path, PathBuf};

use super::path_style::{
    local_breadcrumbs, local_display_path, metadata_traits_from_meta, navigable_parent,
    unified_root_from_meta,
};
use super::{
    Breadcrumb, DisplayPathMatch, MetadataTraits, PathStyle, RegisteredDescriptor, RootInfo, Vfs,
    VfsAsyncWriter, VfsDescriptor, VfsMetadata, VfsRandomReader, VfsSpaceInfo,
};

/// Files-per-batch streamed to the host during a directory listing. Smaller
/// batches reduce first-paint latency on huge directories; larger batches
/// reduce IPC overhead. 500 lands in the sweet spot for both.
const LIST_FILES_BATCH_SIZE: usize = 500;

// ---------------------------------------------------------------------------
// LocalVfsDescriptor
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct LocalVfsDescriptor;

impl VfsDescriptor for LocalVfsDescriptor {
    fn type_name(&self) -> &'static str {
        "local"
    }
    fn display_name(&self) -> &'static str {
        "Local"
    }
    fn auto_mount_request(&self) -> Option<super::MountRequest> {
        None
    }
    fn can_watch(&self) -> bool {
        true
    }
    fn can_read(&self) -> bool {
        true
    }
    fn can_overwrite(&self) -> bool {
        true
    }
    fn can_create_directory(&self) -> bool {
        true
    }
    fn can_create_symlink(&self) -> bool {
        true
    }
    fn can_touch(&self) -> bool {
        true
    }
    fn can_truncate(&self) -> bool {
        true
    }
    fn can_write_range(&self) -> bool {
        true
    }
    fn can_set_metadata(&self) -> bool {
        true
    }
    fn can_remove(&self) -> bool {
        true
    }
    fn can_remove_tree(&self) -> bool {
        false
    }
    fn can_trash(&self) -> bool {
        true
    }
    fn has_symlinks(&self) -> bool {
        true
    }
    fn can_stat_directories(&self) -> bool {
        true
    }
    fn can_fs_stats(&self) -> bool {
        true
    }
    fn can_rename(&self) -> bool {
        true
    }
    fn can_copy_within(&self) -> bool {
        true
    }
    fn can_hard_link(&self) -> bool {
        true
    }

    fn format_path(&self, path: &Path, mount_meta: &[u8]) -> String {
        local_display_path(path, PathStyle::from_mount_meta(mount_meta))
    }

    fn breadcrumbs(&self, path: &Path, mount_meta: &[u8]) -> Vec<Breadcrumb> {
        local_breadcrumbs(path, PathStyle::from_mount_meta(mount_meta))
    }

    fn navigable_parent(&self, path: &Path, mount_meta: &[u8]) -> Option<PathBuf> {
        navigable_parent(path, PathStyle::from_mount_meta(mount_meta))
    }

    fn try_parse_display_path(&self, _input: &str, _mount_meta: &[u8]) -> Option<DisplayPathMatch> {
        None
    }

    fn has_unified_root(&self, mount_meta: &[u8]) -> bool {
        unified_root_from_meta(mount_meta)
    }
    fn metadata_traits(&self, mount_meta: &[u8]) -> MetadataTraits {
        metadata_traits_from_meta(mount_meta)
    }

    fn stream_path(&self, path: &Path, name: &str, mount_meta: &[u8]) -> Result<PathBuf, Error> {
        super::path_style::stream_path(path, name, super::mount_named_streams(mount_meta))
    }

    fn can_set_created(&self, mount_meta: &[u8]) -> bool {
        super::path_style::sets_created_from_meta(mount_meta)
    }

    fn can_set_owner_by_name(&self, mount_meta: &[u8]) -> bool {
        PathStyle::from_mount_meta(mount_meta) == PathStyle::Unix
    }
}

/// Root paths of the local filesystem, enumerated on the side that owns
/// it (the host for a local session, the agent for a remote one; also
/// the host for its FS exposed into a remote session). Unix has the
/// single `/`; Windows has one per logical drive (`\\?\C:`, …), each
/// classified via [`volume::probe_native`]. Enumerated afresh on every
/// call (`Vfs::roots`): drives come and go.
#[cfg(unix)]
pub fn local_roots() -> Vec<RootInfo> {
    vec![RootInfo::root()]
}

#[cfg(windows)]
pub fn local_roots() -> Vec<RootInfo> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDriveStringsW;

    // First call with a zero length returns the required buffer size.
    let needed = unsafe { GetLogicalDriveStringsW(0, std::ptr::null_mut()) };
    if needed == 0 {
        return vec![RootInfo::root()];
    }
    let mut buf = vec![0u16; needed as usize];
    let written = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) };
    if written == 0 {
        return vec![RootInfo::root()];
    }
    // Buffer is a sequence of NUL-terminated `X:\` strings, double-NUL
    // terminated. Decode each into the `["?","X:"]` sentinel form.
    let roots: Vec<RootInfo> = buf[..written as usize]
        .split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let native = String::from_utf16_lossy(s);
            let native = StdPath::new(&native);
            RootInfo {
                path: PathBuf::from_native(native),
                volume: super::volume::probe_native(native),
            }
        })
        .collect();
    if roots.is_empty() {
        vec![RootInfo::root()]
    } else {
        roots
    }
}

pub static LOCAL_VFS_DESCRIPTOR: LocalVfsDescriptor = LocalVfsDescriptor;
inventory::submit!(RegisteredDescriptor(&LOCAL_VFS_DESCRIPTOR));

// ---------------------------------------------------------------------------
// LocalVfs
// ---------------------------------------------------------------------------

/// Memoized uid/gid → name resolution over the local user/group database,
/// producing the mode/owner/group fields of a listing entry. Windows has no
/// POSIX owner concept, so there the type is an empty shim and
/// [`UidGidCache::owner_bits`] yields `None`s.
#[derive(Default)]
struct UidGidCache {
    #[cfg(unix)]
    users: RwLock<HashMap<u32, UserGroup>>,
    #[cfg(unix)]
    groups: RwLock<HashMap<u32, UserGroup>>,
}

impl UidGidCache {
    #[cfg(unix)]
    fn owner_bits(
        &self,
        meta: &std::fs::Metadata,
    ) -> (Option<Mode>, Option<UserGroup>, Option<UserGroup>) {
        (
            Some(Mode(meta.mode())),
            self.user_name(meta.uid()).ok(),
            self.group_name(meta.gid()).ok(),
        )
    }

    #[cfg(windows)]
    fn owner_bits(
        &self,
        _meta: &std::fs::Metadata,
    ) -> (Option<Mode>, Option<UserGroup>, Option<UserGroup>) {
        (None, None, None)
    }

    #[cfg(unix)]
    fn user_name(&self, uid: u32) -> Result<UserGroup, Error> {
        if let Some(user) = self.users.read().get(&uid) {
            return Ok(user.clone());
        }
        let user = match nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(uid))? {
            Some(u) => UserGroup::Name(u.name),
            None => UserGroup::Id(uid),
        };
        self.users.write().insert(uid, user.clone());
        Ok(user)
    }

    #[cfg(unix)]
    fn group_name(&self, gid: u32) -> Result<UserGroup, Error> {
        if let Some(group) = self.groups.read().get(&gid) {
            return Ok(group.clone());
        }
        let group = match nix::unistd::Group::from_gid(nix::unistd::Gid::from_raw(gid))? {
            Some(g) => UserGroup::Name(g.name),
            None => UserGroup::Id(gid),
        };
        self.groups.write().insert(gid, group.clone());
        Ok(group)
    }
}

pub struct LocalVfs {
    fs_cache: Arc<UidGidCache>,
}

impl LocalVfs {
    pub fn new() -> Self {
        Self {
            fs_cache: Arc::new(UidGidCache::default()),
        }
    }
}

impl Default for LocalVfs {
    fn default() -> Self {
        Self::new()
    }
}

/// `st_*` metadata carried on `File` for local entries: allocated
/// bytes (non-directories only), device id, inode, and hardlink count.
/// All `None` on platforms without them (Windows).
fn stat_extras(
    metadata: &std::fs::Metadata,
    is_dir: bool,
) -> (Option<u64>, Option<u64>, Option<u64>, Option<u64>) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (
            (!is_dir).then(|| metadata.blocks() * 512),
            Some(metadata.dev()),
            Some(metadata.ino()),
            Some(metadata.nlink()),
        )
    }
    #[cfg(not(unix))]
    {
        let _ = (metadata, is_dir);
        (None, None, None, None)
    }
}

/// Salvage a failed `remove_file`. Reached only once the plain delete has
/// already failed, so the ordinary path pays nothing for it.
///
/// On Windows a directory symlink or junction *is* a directory to the
/// Win32 API: `DeleteFileW` refuses it and only `RemoveDirectoryW` will
/// do, which removes the link and never what it points at. Anything else
/// keeps the original error.
///
/// Unix needs no such split — `unlink` takes any symlink — so the error
/// stands there.
#[cfg(windows)]
fn remove_file_fallback(path: &StdPath, err: std::io::Error) -> Result<(), Error> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Err(err.into());
    };
    if meta.file_type().is_symlink() && meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return std::fs::remove_dir(path).map_err(Error::from);
    }
    Err(err.into())
}

#[cfg(not(windows))]
fn remove_file_fallback(_path: &StdPath, err: std::io::Error) -> Result<(), Error> {
    Err(err.into())
}

/// Opaque filesystem identity: `(volume, file)`, equal exactly when two
/// paths name the same file. `st_dev`/`st_ino` on Unix, volume serial +
/// 128-bit file id on Windows — the pair `cp` itself uses to refuse a
/// self-copy.
type FileIdentity = (u64, u128);

/// The mode of `path` itself: a symlink's own where the OS has one
/// (macOS), left alone where it doesn't (Linux: a link's mode is fixed and
/// never consulted) — never the target's.
#[cfg(unix)]
fn set_own_permissions(path: &std::path::Path, permissions: u32) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    if !std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(permissions))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    nix::sys::stat::fchmodat(
        nix::fcntl::AT_FDCWD,
        path,
        nix::sys::stat::Mode::from_bits_truncate(permissions as nix::libc::mode_t),
        nix::sys::stat::FchmodatFlags::NoFollowSymlink,
    )
    .map_err(std::io::Error::from)?;
    Ok(())
}

/// Identity of `path`, or `None` if it doesn't exist. Symlinks are
/// identified as themselves rather than as their target, matching
/// `file_info`'s `symlink_metadata`.
#[cfg(unix)]
pub(super) fn file_identity(path: &StdPath) -> Result<Option<FileIdentity>, Error> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some((meta.dev(), u128::from(meta.ino())))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
pub(super) fn file_identity(path: &StdPath) -> Result<Option<FileIdentity>, Error> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    };

    let file = match std::fs::OpenOptions::new()
        // Attributes only, sharing everything: identifying a file must not
        // fail because something else has it open.
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        // BACKUP_SEMANTICS to open directories at all; OPEN_REPARSE_POINT
        // so a symlink identifies as itself, as on Unix.
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let handle = file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;

    let mut id_info: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: live handle, and the buffer matches the requested class.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut id_info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(Some((
            id_info.VolumeSerialNumber,
            u128::from_le_bytes(id_info.FileId.Identifier),
        )));
    }

    // Network redirectors and older drivers reject FileIdInfo; the legacy
    // call's 64-bit index is enough there.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: live handle, caller-owned out param.
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(Some((
        u64::from(info.dwVolumeSerialNumber),
        u128::from(index),
    )))
}

#[async_trait::async_trait]
impl Vfs for LocalVfs {
    fn descriptor(&self) -> &'static dyn VfsDescriptor {
        &LOCAL_VFS_DESCRIPTOR
    }

    /// A `LocalVfs` always serves the filesystem of whatever process it
    /// runs in — the host for a local session / client-local hairpin, the
    /// agent for a remote session. So it stamps this binary's host style
    /// and the roots enumerated here, carried to whichever side renders.
    fn mount_meta(&self) -> Vec<u8> {
        super::host_mount_meta()
    }

    async fn roots(&self) -> Result<Vec<RootInfo>, Error> {
        Ok(tokio::task::spawn_blocking(local_roots).await?)
    }

    async fn list_files(
        &self,
        path: &Path,
        batch_tx: Option<mpsc::Sender<Vec<File>>>,
    ) -> Result<super::VfsFileList, Error> {
        let path = path.to_native();
        let cancel = CancellationToken::new();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let files: Vec<File> = tokio::task::spawn_blocking({
            let cache = self.fs_cache.clone();
            move || -> Result<Vec<File>, Error> {
                const BATCH_SIZE: usize = LIST_FILES_BATCH_SIZE;

                let mut ret = Vec::new();
                let mut batch = Vec::new();

                if cancel.is_cancelled() {
                    return Ok(ret);
                }

                if let Some(parent) = path.parent() {
                    // Always emit `..` so up-navigation works even if the
                    // parent can't be stat'd (degrade to null metadata).
                    let file = match parent.symlink_metadata() {
                        Ok(metadata) => {
                            let (mode_field, user_field, group_field) = cache.owner_bits(&metadata);
                            File {
                                name: "..".to_string(),
                                size: None,
                                allocated_size: None,
                                device_id: None,
                                inode: None,
                                hard_links: None,
                                is_dir: true,
                                symlink: metadata.is_symlink().then(|| read_symlink(parent)),
                                is_hidden: false,
                                user: user_field,
                                group: group_field,
                                mode: mode_field,
                                attributes: file_attributes(&metadata),
                                modified: metadata.modified().map(|t| t.to_unix()).ok(),
                                accessed: metadata.accessed().map(|t| t.to_unix()).ok(),
                                created: metadata.created().map(|t| t.to_unix()).ok(),
                                changed: changed_time(&metadata),
                                key: None,
                                source: None,
                            }
                        }
                        Err(_) => File::parent_dir(),
                    };
                    batch.push(file.clone());
                    ret.push(file);
                }

                for maybe_entry in std::fs::read_dir(&path)? {
                    if cancel.is_cancelled() {
                        return Ok(ret);
                    }
                    // A dirent we can't even read — skip it rather than
                    // aborting the whole listing.
                    let Ok(entry) = maybe_entry else {
                        continue;
                    };

                    // Best-effort UTF-8 conversion: a non-UTF-8 filename gets
                    // U+FFFD replacement chars. The entry shows up in the UI
                    // but file ops on it (rename / delete / touch / etc.) will
                    // fail with NotFound — when the frontend echoes the name
                    // back, `path.join(&name)` builds a path with the
                    // replacements that doesn't exist on disk. Acceptable
                    // trade-off vs. panicking the entire listing.
                    let name = entry.file_name().to_string_lossy().into_owned();

                    let file = match entry.metadata() {
                        Ok(metadata) => {
                            let file_type = metadata.file_type();
                            let mut is_dir = file_type.is_dir();

                            let symlink = file_type.is_symlink().then(|| {
                                let target_metadata = std::fs::metadata(entry.path());
                                if let Ok(target_metadata) = target_metadata {
                                    is_dir = target_metadata.is_dir();
                                }
                                read_symlink(&entry.path())
                            });

                            let (mode_field, user_field, group_field) = cache.owner_bits(&metadata);
                            let (allocated_size, device_id, inode, hard_links) =
                                stat_extras(&metadata, is_dir);
                            File {
                                name: name.clone(),
                                size: (!is_dir).then_some(metadata.len()),
                                allocated_size,
                                device_id,
                                inode,
                                hard_links,
                                is_dir,
                                symlink,
                                is_hidden: is_hidden(&name, &metadata),
                                user: user_field,
                                group: group_field,
                                mode: mode_field,
                                attributes: file_attributes(&metadata),
                                modified: metadata.modified().map(|t| t.to_unix()).ok(),
                                accessed: metadata.accessed().map(|t| t.to_unix()).ok(),
                                created: metadata.created().map(|t| t.to_unix()).ok(),
                                changed: changed_time(&metadata),
                                key: None,
                                source: None,
                            }
                        }
                        // `stat()` was denied. Real-world trigger: Windows
                        // system files (pagefile.sys, hiberfil.sys,
                        // swapfile.sys, DumpStack.log.tmp) seen through WSL's
                        // `/mnt` DrvFs return `-?????????` from `ls`. Degrade
                        // to the bare dirent (d_type, if any) with null
                        // metadata instead of failing the whole directory.
                        Err(_) => {
                            let file_type = entry.file_type().ok();
                            File {
                                name: name.clone(),
                                size: None,
                                allocated_size: None,
                                device_id: None,
                                inode: None,
                                hard_links: None,
                                is_dir: file_type.map(|t| t.is_dir()).unwrap_or(false),
                                symlink: file_type
                                    .is_some_and(|t| t.is_symlink())
                                    .then(|| read_symlink(&entry.path())),
                                is_hidden: name.starts_with('.'),
                                user: None,
                                group: None,
                                mode: None,
                                attributes: None,
                                modified: None,
                                accessed: None,
                                created: None,
                                changed: None,
                                key: None,
                                source: None,
                            }
                        }
                    };

                    batch.push(file.clone());
                    ret.push(file);

                    if batch.len() >= BATCH_SIZE {
                        if let Some(ref tx) = batch_tx {
                            if tx.blocking_send(std::mem::take(&mut batch)).is_err() {
                                // Receiver dropped — cancelled
                                return Ok(ret);
                            }
                        } else {
                            batch.clear();
                        }
                    }
                }

                // Send any remaining entries as a final batch
                if let Some(ref tx) = batch_tx
                    && !batch.is_empty()
                {
                    let _ = tx.blocking_send(batch);
                }

                Ok(ret)
            }
        })
        .await??;
        Ok(files.into())
    }

    async fn fs_stats(&self, path: &Path) -> Result<Option<FsStats>, Error> {
        let path = path.to_native();
        Ok(tokio::task::spawn_blocking(move || platform_fs_stats(&path)).await?)
    }

    async fn poll_changes(&self, path: &Path) -> Result<(), Error> {
        let path = path.to_native();
        // FSEvents reports paths with symlinks resolved — `/private/tmp/x`
        // for a change under `/tmp` — so events are matched against both
        // spellings of the watched directory.
        let canonical = tokio::fs::canonicalize(&path)
            .await
            .unwrap_or_else(|_| path.clone());
        #[cfg(target_os = "macos")]
        {
            tokio::fs::metadata(&path).await?;
            super::fsevents::DirWatch::start(&path, canonical)?
                .changed()
                .await;
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        notify_changed(path, canonical).await
    }

    async fn read_range(&self, path: &Path, offset: u64, length: u64) -> Result<FileChunk, Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = std::fs::File::open(&path)?;
            let total_size = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset))?;
            // Don't cap at total_size — pseudo-files (procfs, sysfs) and
            // block devices report size 0 but have readable content.
            let to_read = length as usize;
            let mut data = vec![0u8; to_read];
            let mut total_read = 0;
            while total_read < to_read {
                let n = file.read(&mut data[total_read..])?;
                if n == 0 {
                    break;
                }
                total_read += n;
            }
            data.truncate(total_read);
            Ok(FileChunk {
                data,
                offset,
                total_size,
            })
        })
        .await?
    }

    async fn open_read_async(
        &self,
        path: &Path,
    ) -> Result<Box<dyn tokio::io::AsyncRead + Send + Unpin>, Error> {
        let file = tokio::fs::File::open(path.to_native()).await?;
        Ok(Box::new(file))
    }

    async fn open_read_at(&self, path: &Path) -> Result<Box<dyn VfsRandomReader>, Error> {
        let path = path.to_native();
        let file =
            tokio::task::spawn_blocking(move || std::fs::File::open(&path).map_err(Error::from))
                .await??;
        Ok(Box::new(LocalRandomReader {
            file: Arc::new(file),
        }))
    }

    async fn file_info(&self, path: &Path, follow: bool) -> Result<File, Error> {
        let path = path.to_native();
        let cache = self.fs_cache.clone();
        tokio::task::spawn_blocking(move || {
            let meta = if follow {
                std::fs::metadata(&path)?
            } else {
                std::fs::symlink_metadata(&path)?
            };
            let is_symlink = meta.is_symlink();
            let symlink = is_symlink.then(|| read_symlink(&path));
            let mut is_dir = meta.is_dir();
            if is_symlink && let Ok(target_meta) = std::fs::metadata(&path) {
                is_dir = target_meta.is_dir();
            }
            let (mode_field, user_field, group_field) = cache.owner_bits(&meta);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let (allocated_size, device_id, inode, hard_links) = stat_extras(&meta, is_dir);
            Ok(File {
                is_hidden: is_hidden(&name, &meta),
                name,
                size: (!is_dir).then_some(meta.len()),
                allocated_size,
                device_id,
                inode,
                hard_links,
                is_dir,
                symlink,
                user: user_field,
                group: group_field,
                mode: mode_field,
                attributes: file_attributes(&meta),
                modified: meta.modified().map(|t| t.to_unix()).ok(),
                accessed: meta.accessed().map(|t| t.to_unix()).ok(),
                created: meta.created().map(|t| t.to_unix()).ok(),
                changed: changed_time(&meta),
                key: None,
                source: None,
            })
        })
        .await?
    }

    async fn resolve_link(&self, path: &Path) -> Result<PathBuf, Error> {
        Ok(PathBuf::from_native(
            &tokio::fs::canonicalize(path.to_native()).await?,
        ))
    }

    async fn read_attribute(
        &self,
        path: &Path,
        kind: super::attributes::AttributeKind,
    ) -> Result<Option<super::attributes::Attribute>, Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || super::local_attributes::read(&path, kind)).await?
    }

    async fn write_attribute(
        &self,
        path: &Path,
        property: &super::attributes::Attribute,
    ) -> Result<(), Error> {
        let path = path.to_native();
        let property = property.clone();
        tokio::task::spawn_blocking(move || super::local_attributes::write(&path, &property))
            .await?
    }

    async fn overwrite_async(
        &self,
        path: &Path,
        options: &super::attributes::WriteOptions,
    ) -> Result<Box<dyn VfsAsyncWriter>, Error> {
        if options.object_metadata.is_some()
            || options.object_storage_class.is_some()
            || options.object_canned_acl.is_some()
        {
            return Err(Error::not_supported());
        }
        let native = creation_path(path, true)?;
        if options.replace {
            if options.create_new {
                return Err(Error::not_supported());
            }
            let (file, temp, target) =
                tokio::task::spawn_blocking(move || prepare_replacement(&native)).await??;
            return Ok(Box::new(LocalAsyncWriter {
                file: tokio::fs::File::from_std(file),
                sparse: options.sparse,
                length: 0,
                holes: Vec::new(),
                replaces: Some(target),
                exclusive: Exclusive(Some(temp)),
            }));
        }
        let file = if options.create_new {
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&native)
                .await
            {
                Ok(file) => file,
                Err(e) => return Err(create_new_refusal(&native, e).await),
            }
        } else {
            tokio::fs::File::create(&native).await?
        };
        #[cfg(windows)]
        if options.sparse {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
            let mut returned = 0;
            if unsafe {
                DeviceIoControl(
                    file.as_raw_handle() as _,
                    FSCTL_SET_SPARSE,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        Ok(Box::new(LocalAsyncWriter {
            file,
            sparse: options.sparse,
            length: 0,
            holes: Vec::new(),
            replaces: None,
            exclusive: Exclusive(options.create_new.then_some(native)),
        }))
    }

    async fn create_directory(&self, path: &Path) -> Result<(), Error> {
        let path = creation_path(path, false)?;
        tokio::task::spawn_blocking(move || std::fs::create_dir_all(&path).map_err(Error::from))
            .await?
    }

    async fn create_symlink(&self, link: &Path, target: &str) -> Result<(), Error> {
        let link = creation_path(link, false)?;
        let target = target.to_string();
        tokio::task::spawn_blocking(move || {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&target, &link)?;
                Ok(())
            }
            #[cfg(not(unix))]
            {
                let _ = (link, target);
                Err(Error::not_supported())
            }
        })
        .await?
    }

    async fn touch(&self, path: &Path) -> Result<(), Error> {
        let path = creation_path(path, false)?;
        tokio::task::spawn_blocking(move || {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            Ok(())
        })
        .await?
    }

    async fn remove_file(&self, path: &Path) -> Result<(), Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) => remove_file_fallback(&path, e),
        })
        .await?
    }

    async fn remove_dir(&self, path: &Path) -> Result<(), Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || {
            std::fs::remove_dir(&path)?;
            Ok(())
        })
        .await?
    }

    async fn trash_item(&self, path: &Path) -> Result<(), Error> {
        super::trash::trash(&path.to_native()).await
    }

    async fn get_metadata(&self, path: &Path) -> Result<VfsMetadata, Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || {
            let meta = std::fs::symlink_metadata(&path)?;
            let (mut permissions, uid, gid) = unix_meta_ids(&meta);
            if meta.is_symlink() {
                permissions = None;
            }
            Ok(VfsMetadata {
                permissions,
                uid,
                gid,
                atime: meta.accessed().ok(),
                mtime: meta.modified().ok(),
                created: meta.created().ok(),
            })
        })
        .await?
    }

    async fn set_metadata(&self, path: &Path, meta: &VfsMetadata) -> Result<(), Error> {
        if meta.created.is_some() && !super::path_style::HOST_SETS_CREATED {
            return Err(Error::not_supported());
        }
        let path = path.to_native();
        let meta = meta.clone();
        tokio::task::spawn_blocking(move || {
            #[cfg(unix)]
            {
                let uid = meta.uid.map(nix::unistd::Uid::from_raw);
                let gid = meta.gid.map(nix::unistd::Gid::from_raw);
                if uid.is_some() || gid.is_some() {
                    use std::os::unix::ffi::OsStrExt;
                    let native = std::ffi::CString::new(path.as_os_str().as_bytes())
                        .map_err(|e| Error::custom(e.to_string()))?;
                    if unsafe {
                        libc::lchown(
                            native.as_ptr(),
                            uid.map_or(!0, |id| id.as_raw()),
                            gid.map_or(!0, |id| id.as_raw()),
                        )
                    } != 0
                    {
                        return Err(std::io::Error::last_os_error().into());
                    }
                }

                if let Some(permissions) = meta.permissions {
                    set_own_permissions(&path, permissions)?;
                }

                if let Some(times) = file_times(&meta) {
                    std::fs::set_times_nofollow(&path, times)?;
                }
            }
            #[cfg(windows)]
            {
                // Local Windows builds don't surface POSIX mode/uid/gid bits
                // (`get_metadata` returns them as `None`), so we only honor
                // the times — everything else is a no-op.
                if let Some(times) = file_times(&meta) {
                    std::fs::set_times_nofollow(&path, times)?;
                }
            }
            Ok(())
        })
        .await?
    }

    async fn same_file(&self, a: &Path, b: &Path) -> Result<bool, Error> {
        let a = a.to_native();
        let b = b.to_native();
        tokio::task::spawn_blocking(move || {
            // Two absent paths are not "the same file" — hence the match
            // rather than comparing the Options.
            Ok(matches!(
                (file_identity(&a)?, file_identity(&b)?),
                (Some(x), Some(y)) if x == y
            ))
        })
        .await?
    }

    async fn rename(
        &self,
        from: &Path,
        to: &Path,
        options: &super::attributes::RenameOptions,
    ) -> Result<(), Error> {
        let from = from.to_native();
        let to = creation_path(to, false)?;
        let no_replace = options.no_replace;
        tokio::task::spawn_blocking(move || {
            if no_replace {
                rename_no_replace(&from, &to)
            } else {
                std::fs::rename(&from, &to).map_err(Error::from)
            }
        })
        .await?
    }

    async fn exchange(&self, a: &Path, b: &Path) -> Result<(), Error> {
        let a = a.to_native();
        let b = b.to_native();
        tokio::task::spawn_blocking(move || exchange(&a, &b)).await?
    }

    #[cfg(target_os = "macos")]
    async fn is_package(&self, path: &Path) -> Result<bool, Error> {
        let path = path.to_native();
        Ok(tokio::task::spawn_blocking(move || launch_services::is_package(&path)).await?)
    }

    async fn truncate(&self, path: &Path) -> Result<(), Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || {
            std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&path)?;
            Ok(())
        })
        .await?
    }

    async fn write_range(&self, path: &Path, offset: u64, data: &[u8]) -> Result<(), Error> {
        let path = path.to_native();
        let data = data.to_vec();
        tokio::task::spawn_blocking(move || {
            let file = std::fs::OpenOptions::new().write(true).open(&path)?;
            let len = file.metadata()?.len();
            if offset.saturating_add(data.len() as u64) > len {
                return Err(Error::custom("write_range past the end of the file"));
            }
            let mut done = 0;
            while done < data.len() {
                let n = pwrite(&file, &data[done..], offset + done as u64)?;
                if n == 0 {
                    return Err(Error::custom("write_range wrote nothing"));
                }
                done += n;
            }
            Ok(())
        })
        .await?
    }

    async fn available_space(&self, path: &Path) -> Result<VfsSpaceInfo, Error> {
        let path = path.to_native();
        tokio::task::spawn_blocking(move || platform_space_info(&path)).await?
    }

    async fn copy_within(
        &self,
        from: &Path,
        to: &Path,
        options: &super::attributes::WriteOptions,
    ) -> Result<(), Error> {
        // Kernel copies don't take write options; the streaming fallback
        // honours them.
        let create_new = options.create_new;
        let options = super::attributes::WriteOptions {
            create_new: false,
            ..options.clone()
        };
        if !options.is_default() {
            return Err(Error::not_supported());
        }
        let from = from.to_native();
        let to = creation_path(to, false)?;
        tokio::task::spawn_blocking(move || {
            if !create_new {
                return kernel_copy(&from, &to);
            }
            // A reservation would make the clone fail, so a clone goes in
            // under its own exclusive steps.
            #[cfg(target_os = "macos")]
            match clone_no_replace(&from, &to) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind == newt_common::ErrorKind::AlreadyExists => return Err(e),
                Err(e) => debug!("copy_within: clonefile unavailable: {}", e),
            }
            let reserved = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|e| create_new_refusal_blocking(&to, e))?;
            let copied = copy_into_reserved(&from, &to, reserved);
            // A failed exclusive copy leaves nothing: the file is the
            // reservation.
            if copied.is_err() {
                let _ = std::fs::remove_file(&to);
            }
            copied
        })
        .await?
    }

    async fn hard_link(&self, link: &Path, target: &Path) -> Result<(), Error> {
        let link = creation_path(link, false)?;
        let target = target.to_native();
        tokio::task::spawn_blocking(move || std::fs::hard_link(&target, &link).map_err(Error::from))
            .await?
    }
}

// ---------------------------------------------------------------------------
// Creation
// ---------------------------------------------------------------------------

/// `path` in native form, for creating an entry there. Windows reads a `:`
/// in a name as the start of a stream name, so `a:b` would become stream
/// `b` of a file `a`: such a name is refused, except, where `stream`
/// allows it, in the `file:stream:$DATA` form `stream_path` hands out.
fn creation_path(path: &Path, stream: bool) -> Result<std::path::PathBuf, Error> {
    #[cfg(windows)]
    if let Some(name) = path.file_name()
        && names_a_stream(name, stream)
    {
        return Err(Error::custom(format!(
            "\"{name}\" can't be created here: Windows reads \":\" in a name as the start of a stream name"
        )));
    }
    let _ = stream;
    Ok(path.to_native())
}

#[cfg(any(windows, test))]
fn names_a_stream(name: &str, stream: bool) -> bool {
    if !name.contains(':') {
        return false;
    }
    let deliberate = name
        .strip_suffix(":$DATA")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(file, part)| !file.is_empty() && !part.is_empty() && !part.contains(':'));
    !(stream && deliberate)
}

/// A `create_new` open's error, with a refusal as `AlreadyExists`. Windows
/// answers a directory in the way with access denied: the open checks
/// "is a directory" before the name collision.
async fn create_new_refusal(path: &StdPath, e: std::io::Error) -> Error {
    #[cfg(windows)]
    if e.kind() == std::io::ErrorKind::PermissionDenied
        && tokio::fs::symlink_metadata(path).await.is_ok()
    {
        return Error {
            kind: newt_common::ErrorKind::AlreadyExists,
            message: e.to_string(),
        };
    }
    let _ = path;
    e.into()
}

/// [`create_new_refusal`] for blocking callers.
fn create_new_refusal_blocking(path: &StdPath, e: std::io::Error) -> Error {
    #[cfg(windows)]
    if e.kind() == std::io::ErrorKind::PermissionDenied && std::fs::symlink_metadata(path).is_ok() {
        return Error {
            kind: newt_common::ErrorKind::AlreadyExists,
            message: e.to_string(),
        };
    }
    let _ = path;
    e.into()
}

/// Copy `from` over `to` in the kernel where the platform can.
fn kernel_copy(from: &StdPath, to: &StdPath) -> Result<(), Error> {
    // Try FICLONE (instant COW clone) first on Linux.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::io::AsRawFd;
        let src = std::fs::File::open(from)?;
        let dst = std::fs::File::create(to)?;
        let ret = unsafe { libc::ioctl(dst.as_raw_fd(), libc::FICLONE, src.as_raw_fd()) };
        if ret == 0 {
            return Ok(());
        }
        // FICLONE failed (unsupported FS); fs::copy truncates what is
        // there.
    }

    // Fall back to the platform's kernel-assisted path
    // (copy_file_range/sendfile, fcopyfile, or CopyFileEx). This also
    // preserves sparse-file behavior where the platform supports it.
    std::fs::copy(from, to)?;
    Ok(())
}

/// Copy `from` into `dst`, the file just created at `to` by an exclusive
/// open, through that descriptor: reopening `to` by name would follow
/// whatever someone swapped in since.
#[cfg(target_os = "macos")]
fn copy_into_reserved(from: &StdPath, _to: &StdPath, dst: std::fs::File) -> Result<(), Error> {
    use std::os::unix::io::AsRawFd;
    let src = std::fs::File::open(from)?;
    // What std's copy does once it has opened the destination.
    let flags = libc::COPYFILE_METADATA | libc::COPYFILE_DATA;
    if unsafe {
        libc::fcopyfile(
            src.as_raw_fd(),
            dst.as_raw_fd(),
            std::ptr::null_mut(),
            flags,
        )
    } != 0
    {
        return Err(nix::Error::last().into());
    }
    Ok(())
}

/// Copy `from` into `dst`, the file just created at `to` by an exclusive
/// open, through that descriptor: reopening `to` by name would follow
/// whatever someone swapped in since.
#[cfg(all(unix, not(target_os = "macos")))]
fn copy_into_reserved(from: &StdPath, _to: &StdPath, mut dst: std::fs::File) -> Result<(), Error> {
    let mut src = std::fs::File::open(from)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::io::AsRawFd;
        let ret = unsafe { libc::ioctl(dst.as_raw_fd(), libc::FICLONE, src.as_raw_fd()) };
        if ret == 0 {
            return Ok(());
        }
    }
    // copy_file_range/sendfile between the two descriptors, and the
    // source's mode, as std's copy gives.
    std::io::copy(&mut src, &mut dst)?;
    dst.set_permissions(src.metadata()?.permissions())?;
    Ok(())
}

/// CopyFileExW takes names only, so the copy goes over the reservation by
/// name; a symlink swapped in meanwhile needs the privilege to create one.
#[cfg(windows)]
fn copy_into_reserved(from: &StdPath, to: &StdPath, dst: std::fs::File) -> Result<(), Error> {
    drop(dst);
    std::fs::copy(from, to)?;
    Ok(())
}

/// Clone `from` to `to` unless something is at `to`. clonefile follows a
/// dangling symlink at its destination and creates the target, so the
/// clone lands under an unguessable name beside `to` (retried on a
/// collision) and is renamed into place with RENAME_EXCL, which refuses
/// anything there. A clone that does not go in is removed.
#[cfg(target_os = "macos")]
fn clone_no_replace(from: &StdPath, to: &StdPath) -> Result<(), Error> {
    let dir = to
        .parent()
        .ok_or_else(|| Error::custom("no directory to clone into"))?;
    let staged = tempfile::Builder::new()
        .prefix(".newt-clone-")
        .make_in(dir, |path| clonefile(from, path))?
        .into_temp_path();
    rename_no_replace(&staged, to)?;
    let _ = staged.keep();
    Ok(())
}

#[cfg(target_os = "macos")]
fn clonefile(from: &StdPath, to: &StdPath) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let nul = |_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains a NUL byte");
    let from = std::ffi::CString::new(from.as_os_str().as_bytes()).map_err(nul)?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes()).map_err(nul)?;
    if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
pub(super) fn rename_no_replace(from: &StdPath, to: &StdPath) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    // The raw syscall: the musl the agents link has no renameat2 wrapper.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if ret == 0 {
        return Ok(());
    }
    match nix::Error::last() {
        // A filesystem without RENAME_NOREPLACE, or a kernel before 3.15.
        nix::Error::EINVAL | nix::Error::ENOSYS => Err(Error::not_supported()),
        e => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn rename_no_replace(from: &StdPath, to: &StdPath) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(nix::Error::last().into())
    }
}

#[cfg(windows)]
pub(super) fn rename_no_replace(from: &StdPath, to: &StdPath) -> Result<(), Error> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &StdPath| {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (from_w, to_w) = (wide(from), wide(to));
    // Without MOVEFILE_REPLACE_EXISTING an existing target is refused.
    if unsafe { MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), 0) } == 0 {
        return Err(create_new_refusal_blocking(
            to,
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}

/// What Launch Services says about a path, as Finder sees it.
#[cfg(target_os = "macos")]
mod launch_services {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::url::CFURL;
    use core_foundation_sys::base::{Boolean, CFTypeRef};
    use core_foundation_sys::error::CFErrorRef;
    use core_foundation_sys::string::CFStringRef;
    use core_foundation_sys::url::{CFURLRef, kCFURLIsPackageKey};

    // Not bound by core-foundation-sys.
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCopyResourcePropertyForKey(
            url: CFURLRef,
            key: CFStringRef,
            value: *mut CFTypeRef,
            error: *mut CFErrorRef,
        ) -> Boolean;
    }

    /// A package: a directory whose type conforms to `com.apple.package`
    /// (declared by the system and installed apps), or one with the bundle
    /// bit set. Anything that can't be asked about is not one.
    pub(super) fn is_package(path: &std::path::Path) -> bool {
        let Some(url) = CFURL::from_path(path, true) else {
            return false;
        };
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: `url` outlives the call; the key is a framework constant;
        // a non-null value is a +1 reference, released by its wrapper.
        let ok = unsafe {
            CFURLCopyResourcePropertyForKey(
                url.as_concrete_TypeRef(),
                kCFURLIsPackageKey,
                &mut value,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || value.is_null() {
            return false;
        }
        let value = unsafe { CFType::wrap_under_create_rule(value) };
        value.downcast::<CFBoolean>().is_some_and(bool::from)
    }
}

#[cfg(target_os = "linux")]
fn exchange(a: &StdPath, b: &StdPath) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(a.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    let b = std::ffi::CString::new(b.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    // The raw syscall, as for RENAME_NOREPLACE.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if ret == 0 {
        return Ok(());
    }
    match nix::Error::last() {
        // A filesystem without RENAME_EXCHANGE (NFS), or a kernel before 3.15.
        nix::Error::EINVAL | nix::Error::ENOSYS => Err(Error::not_supported()),
        e => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
fn exchange(a: &StdPath, b: &StdPath) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(a.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    let b = std::ffi::CString::new(b.as_os_str().as_bytes())
        .map_err(|_| Error::custom("path contains a NUL byte"))?;
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        return Ok(());
    }
    match nix::Error::last() {
        nix::Error::ENOTSUP | nix::Error::EINVAL => Err(Error::not_supported()),
        e => Err(e.into()),
    }
}

#[cfg(windows)]
fn exchange(_a: &StdPath, _b: &StdPath) -> Result<(), Error> {
    Err(Error::not_supported())
}

// ---------------------------------------------------------------------------
// LocalAsyncWriter
// ---------------------------------------------------------------------------

struct LocalAsyncWriter {
    file: tokio::fs::File,
    sparse: bool,
    length: u64,
    holes: Vec<(u64, u64)>,
    /// For a `replace` write, the file the temporary one (`exclusive`)
    /// is renamed over on `finish`.
    replaces: Option<std::path::PathBuf>,
    /// After `file`, so the file is closed first where the drop can see
    /// it.
    exclusive: Exclusive,
}

/// A file this writer created exclusively, until the write finishes.
/// Dropped before that (a failed, abandoned or cancelled write) the file
/// is removed: nothing else can have been there, and a failed exclusive
/// write leaving nothing lets a retry stay exclusive.
struct Exclusive(Option<std::path::PathBuf>);

impl Drop for Exclusive {
    fn drop(&mut self) {
        let Some(path) = self.0.take() else {
            return;
        };
        let remove = move || {
            let _ = std::fs::remove_file(path);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

#[async_trait::async_trait]
impl VfsAsyncWriter for LocalAsyncWriter {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        use tokio::io::AsyncWriteExt;
        if self.sparse && buf.iter().all(|byte| *byte == 0) {
            match self.holes.last_mut() {
                Some((offset, len)) if *offset + *len == self.length => *len += buf.len() as u64,
                _ => self.holes.push((self.length, buf.len() as u64)),
            }
            use tokio::io::AsyncSeekExt;
            self.file
                .seek(std::io::SeekFrom::Current(buf.len() as i64))
                .await?;
        } else {
            self.file.write_all(buf).await?;
        }
        self.length += buf.len() as u64;
        Ok(buf.len())
    }

    async fn finish(self: Box<Self>) -> Result<(), Error> {
        use tokio::io::AsyncWriteExt;
        let LocalAsyncWriter {
            mut file,
            sparse,
            length,
            holes,
            replaces,
            mut exclusive,
        } = *self;
        file.flush().await?;
        if sparse {
            file.set_len(length).await?;
        }
        #[cfg(not(unix))]
        let _ = holes;
        let punch = cfg!(unix) && sparse;
        if punch || replaces.is_some() {
            let file = file.into_std().await;
            let temp = exclusive.0.clone();
            tokio::task::spawn_blocking(move || -> Result<(), Error> {
                #[cfg(unix)]
                if sparse {
                    super::local_attributes::punch_holes(&file, &holes)?;
                }
                if let Some(target) = replaces {
                    file.sync_all()?;
                    let temp = temp.expect("a replacement has its temporary file");
                    std::fs::rename(temp, target)?;
                }
                Ok(())
            })
            .await??;
        }
        exclusive.0 = None;
        Ok(())
    }
}

/// A temporary file beside `path` that can take its place: the file
/// it'll be renamed over (the target of a symlink at `path`), and the
/// temporary carrying its owner, extended attributes, mode and ACL.
/// Refused (`NotSupported`) where renaming over the file would change
/// what it is: another hard link to it, an owner the new file can't be
/// given, a directory that won't take a new entry, anything but a
/// regular file.
#[cfg(unix)]
fn prepare_replacement(
    path: &StdPath,
) -> Result<(std::fs::File, std::path::PathBuf, std::path::PathBuf), Error> {
    use super::attributes::AttributeKind;
    use std::os::unix::fs::MetadataExt;

    // What can't be done here is a refusal, which the caller can take as
    // "write in place"; anything else, a full disk above all, is an error
    // that leaves the file alone.
    let refuse = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
            Error::not_supported()
        }
        _ => e.into(),
    };
    let existing = match std::fs::symlink_metadata(path) {
        Ok(_) => {
            // A dangling link has no file to keep.
            let target = std::fs::canonicalize(path).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::not_supported(),
                _ => e.into(),
            })?;
            Some((std::fs::metadata(&target)?, target))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let target = existing
        .as_ref()
        .map_or_else(|| path.to_owned(), |(_, target)| target.clone());
    if let Some((meta, _)) = &existing {
        let euid = nix::unistd::geteuid();
        if !meta.is_file() || meta.nlink() > 1 || (meta.uid() != euid.as_raw() && !euid.is_root()) {
            return Err(Error::not_supported());
        }
    }
    let dir = target.parent().unwrap_or(StdPath::new("."));
    let (file, temp) = tempfile::Builder::new()
        .prefix(".newt-")
        .tempfile_in(dir)
        .map_err(refuse)?
        .into_parts();
    let temp = temp.keep().map_err(|e| Error::from(e.error))?;
    let copied = (|| -> Result<(), Error> {
        let Some((meta, target)) = &existing else {
            return Ok(());
        };
        nix::unistd::fchown(
            &file,
            Some(nix::unistd::Uid::from_raw(meta.uid())),
            Some(nix::unistd::Gid::from_raw(meta.gid())),
        )
        .map_err(std::io::Error::from)?;
        for kind in [
            AttributeKind::ExtendedAttributes,
            AttributeKind::AccessControl,
        ] {
            match super::local_attributes::read(target, kind) {
                Ok(Some(attribute)) => super::local_attributes::write(&temp, &attribute)?,
                Ok(None) => {}
                Err(e) if e.kind == newt_common::ErrorKind::NotSupported => {}
                Err(e) => return Err(e),
            }
        }
        file.set_permissions(meta.permissions())?;
        Ok(())
    })();
    if copied.is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err(Error::not_supported());
    }
    Ok((file, temp, target))
}

/// Not yet on Windows, where `ReplaceFileW` would keep attributes, ACLs
/// and streams.
#[cfg(not(unix))]
fn prepare_replacement(
    _path: &StdPath,
) -> Result<(std::fs::File, std::path::PathBuf, std::path::PathBuf), Error> {
    Err(Error::not_supported())
}

// ---------------------------------------------------------------------------
// LocalRandomReader — pread on a held-open fd
// ---------------------------------------------------------------------------

struct LocalRandomReader {
    file: Arc<std::fs::File>,
}

#[async_trait::async_trait]
impl VfsRandomReader for LocalRandomReader {
    async fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        let file = self.file.clone();
        tokio::task::spawn_blocking(move || {
            let mut data = vec![0u8; len as usize];
            let mut total = 0usize;
            while total < data.len() {
                let n = pread(&file, &mut data[total..], offset + total as u64)?;
                if n == 0 {
                    break;
                }
                total += n;
            }
            data.truncate(total);
            Ok(data)
        })
        .await?
    }
}

#[cfg(unix)]
fn pread(file: &std::fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn pread(file: &std::fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(unix)]
fn pwrite(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(file, buf, offset)
}

#[cfg(windows)]
fn pwrite(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(file, buf, offset)
}

// ---------------------------------------------------------------------------
// Platform-specific helpers
// ---------------------------------------------------------------------------

/// A link as `readlink` reports it; `Unknown` when it refuses, which `lstat`
/// allowing doesn't rule out (`/proc/<pid>/cwd` of another user's process,
/// a reparse point the platform can't parse).
fn read_symlink(path: &std::path::Path) -> Symlink {
    Symlink::from_read(
        std::fs::read_link(path)
            .ok()
            .map(|t| t.to_string_lossy().into_owned()),
    )
}

/// Whether a directory entry should be treated as hidden.
///
/// * Unix: the leading-dot convention.
/// * Windows: the filesystem `HIDDEN`/`SYSTEM` attributes (the dot
///   convention is meaningless there; Explorer / Salamander hide both).
#[cfg(unix)]
fn is_hidden(name: &str, _meta: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

/// Raw `FILE_ATTRIBUTE_*` bits for the Attr column (Windows only).
#[cfg(windows)]
fn file_attributes(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::windows::fs::MetadataExt;
    Some(meta.file_attributes())
}

#[cfg(unix)]
fn file_attributes(_meta: &std::fs::Metadata) -> Option<u32> {
    None
}

#[cfg(windows)]
fn is_hidden(_name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

#[cfg(unix)]
fn unix_meta_ids(meta: &std::fs::Metadata) -> (Option<u32>, Option<u32>, Option<u32>) {
    (Some(meta.mode()), Some(meta.uid()), Some(meta.gid()))
}

#[cfg(windows)]
fn unix_meta_ids(_meta: &std::fs::Metadata) -> (Option<u32>, Option<u32>, Option<u32>) {
    (None, None, None)
}

/// Wait for a change in `path` or for it to go away, watching every
/// directory above it as well, since a parent moved away raises nothing on
/// the directory itself.
#[cfg(not(target_os = "macos"))]
async fn notify_changed(
    path: std::path::PathBuf,
    canonical: std::path::PathBuf,
) -> Result<(), Error> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Arc::new(Mutex::new(Some(tx)));

    let mut watcher = {
        let path = path.clone();
        let watched = [path.clone(), canonical];
        RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                match res {
                    Ok(event) => {
                        let should_notify = match event.kind {
                            EventKind::Remove(RemoveKind::Folder) => event.paths.iter().any(|p| {
                                watched.iter().any(|w| w.starts_with(p) || p.starts_with(w))
                            }),
                            EventKind::Access(_) => false,
                            _ => event
                                .paths
                                .iter()
                                .any(|p| watched.iter().any(|w| p.starts_with(w))),
                        };

                        if should_notify && let Some(s) = tx.lock().take() {
                            debug!("{:?} (while watching {})", event, path.display());
                            let _ = s.send(());
                        }
                    }
                    Err(e) => warn!("watch error: {:?}", e),
                };
            },
            Config::default().with_follow_symlinks(false),
        )
        .map_err(watch_err)?
    };

    let mut watch_path = path;
    loop {
        watcher
            .watch(&watch_path, RecursiveMode::NonRecursive)
            .map_err(watch_err)?;
        if !watch_path.pop() {
            break;
        }
    }

    let _ = rx.await;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn watch_err(e: notify::Error) -> Error {
    Error::custom(e.to_string())
}

/// `st_ctime` in Unix milliseconds.
fn changed_time(meta: &std::fs::Metadata) -> Option<i64> {
    #[cfg(unix)]
    {
        Some(meta.ctime() * 1000 + meta.ctime_nsec() / 1_000_000)
    }
    #[cfg(windows)]
    {
        let _ = meta;
        None
    }
}

/// The times `meta` sets, if any; the others are left as they are.
fn file_times(meta: &VfsMetadata) -> Option<std::fs::FileTimes> {
    #[cfg(target_os = "macos")]
    use std::os::darwin::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;

    if meta.atime.is_none() && meta.mtime.is_none() && meta.created.is_none() {
        return None;
    }
    let mut times = std::fs::FileTimes::new();
    if let Some(atime) = meta.atime {
        times = times.set_accessed(atime);
    }
    if let Some(mtime) = meta.mtime {
        times = times.set_modified(mtime);
    }
    #[cfg(any(target_os = "macos", windows))]
    if let Some(created) = meta.created {
        times = times.set_created(created);
    }
    Some(times)
}

#[cfg(unix)]
fn platform_fs_stats(path: &StdPath) -> Option<FsStats> {
    nix::sys::statvfs::statvfs(path)
        .ok()
        .map(|s| FsStats::from(s).with_volume(super::volume::probe_native(path)))
}

#[cfg(windows)]
fn platform_fs_stats(path: &StdPath) -> Option<FsStats> {
    win_disk_space(path).map(|(total, free, available)| {
        FsStats::new(
            /* free_bytes */ free, /* available_bytes */ available,
            /* total_bytes */ total,
        )
        .with_volume(super::volume::probe_native(path))
    })
}

#[cfg(unix)]
fn platform_space_info(path: &StdPath) -> Result<VfsSpaceInfo, Error> {
    let stats = nix::sys::statvfs::statvfs(path)?;
    let frag = stats.fragment_size() as u64;
    Ok(VfsSpaceInfo {
        total_bytes: Some(stats.blocks() as u64 * frag),
        used_bytes: Some((stats.blocks() as u64).saturating_sub(stats.blocks_free() as u64) * frag),
        available_bytes: Some(stats.blocks_available() as u64 * frag),
    })
}

#[cfg(windows)]
fn platform_space_info(path: &StdPath) -> Result<VfsSpaceInfo, Error> {
    match win_disk_space(path) {
        Some((total, free, available)) => Ok(VfsSpaceInfo {
            total_bytes: Some(total),
            used_bytes: Some(total.saturating_sub(free)),
            available_bytes: Some(available),
        }),
        None => Ok(VfsSpaceInfo {
            total_bytes: None,
            used_bytes: None,
            available_bytes: None,
        }),
    }
}

/// Returns `(total_bytes, free_bytes, available_to_caller_bytes)` for the
/// volume containing `path`. Returns `None` if the Win32 call fails (path
/// doesn't exist, network share unavailable, etc.).
#[cfg(windows)]
fn win_disk_space(path: &StdPath) -> Option<(u64, u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    // GetDiskFreeSpaceExW accepts any path on the volume; widen + NUL-terminate.
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut free_caller: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: All three out-params are valid u64 pointers; `wide` is NUL-terminated.
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_caller, &mut total, &mut total_free)
    };
    if ok == 0 {
        return None;
    }
    Some((total, total_free, free_caller))
}

// ---------------------------------------------------------------------------
// LocalVfs::same_file — real filesystem
// ---------------------------------------------------------------------------

#[cfg(test)]
mod write_range_tests {
    use std::sync::Arc;

    use crate::vfs::Vfs;
    use crate::vfs::local::LocalVfs;
    use newt_common::ErrorKind;
    use newt_common::path::PathBuf;

    #[tokio::test]
    async fn overwrites_in_place_and_refuses_to_extend() {
        let dir = tempfile::tempdir().expect("tempdir");
        let native = dir.path().join("f.bin");
        std::fs::write(&native, b"0123456789").expect("write");
        let vfs = Arc::new(LocalVfs::new());
        let path = PathBuf::from_native(&native);

        vfs.write_range(&path, 3, b"abc").await.unwrap();
        assert_eq!(std::fs::read(&native).unwrap(), b"012abc6789");
        vfs.write_range(&path, 8, b"xy").await.unwrap();
        assert_eq!(std::fs::read(&native).unwrap(), b"012abc67xy");

        assert!(vfs.write_range(&path, 9, b"zz").await.is_err());
        assert_eq!(std::fs::read(&native).unwrap(), b"012abc67xy");
        assert_eq!(
            vfs.write_range(&PathBuf::from_native(&dir.path().join("nope")), 0, b"z")
                .await
                .unwrap_err()
                .kind,
            ErrorKind::NotFound
        );
    }
}

#[cfg(all(test, unix))]
mod apply_properties_tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::LocalVfs;
    use crate::vfs::{File, PropertyChange, UserGroup, Vfs};
    use newt_common::path::PathBuf;

    struct Tool {
        _tmp: tempfile::TempDir,
        native: std::path::PathBuf,
    }

    impl Tool {
        /// A file this user owns, with the given mode.
        fn new(mode: u32) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let native = tmp.path().join("tool");
            std::fs::write(&native, b"x").unwrap();
            std::fs::set_permissions(&native, std::fs::Permissions::from_mode(mode)).unwrap();
            Self { _tmp: tmp, native }
        }

        fn gid(&self) -> u32 {
            std::fs::metadata(&self.native).unwrap().gid()
        }

        fn mode(&self) -> u32 {
            std::fs::metadata(&self.native).unwrap().mode() & 0o7777
        }

        async fn info(&self) -> File {
            let path = PathBuf::from_native(&self.native);
            LocalVfs::new().file_info(&path, false).await.unwrap()
        }

        async fn apply(&self, change: PropertyChange) -> Result<(), newt_common::Error> {
            let path = PathBuf::from_native(&self.native);
            LocalVfs::new().apply_properties(&path, &change).await
        }
    }

    /// Setting a group, even the one a file has, drops its set-UID bit.
    #[tokio::test]
    async fn a_group_and_a_mode_set_together_keep_set_uid() {
        let tool = Tool::new(0o4755);
        let gid = tool.gid();
        let mut groups = vec![UserGroup::Id(gid)];
        if let Some(group) = nix::unistd::Group::from_gid(gid.into()).unwrap() {
            groups.push(UserGroup::Name(group.name));
        }
        for group in groups {
            tool.apply(PropertyChange {
                mode_set: 0o4020,
                group: Some(group.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
            assert_eq!(tool.mode(), 0o4775, "{group:?}");
        }
    }

    #[tokio::test]
    async fn a_name_nobody_has_changes_nothing() {
        let tool = Tool::new(0o644);
        let before = tool.info().await;
        let err = tool
            .apply(PropertyChange {
                mode_set: 0o020,
                owner: Some(UserGroup::Name("no-such-account".into())),
                modified: Some(0),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(err.message.contains("no-such-account"), "{}", err.message);
        assert_eq!(tool.mode(), 0o644);
        assert_eq!(tool.info().await.modified, before.modified);
    }

    #[tokio::test]
    async fn a_time_is_set_and_the_others_stay() {
        let tool = Tool::new(0o644);
        let before = tool.info().await;
        // Before 1970, with a mode along.
        tool.apply(PropertyChange {
            mode_set: 0o020,
            modified: Some(-86_400_000),
            ..Default::default()
        })
        .await
        .unwrap();
        let after = tool.info().await;
        assert_eq!(after.modified, Some(-86_400_000));
        assert_eq!(after.accessed, before.accessed);
        assert_eq!(tool.mode(), 0o664);
        assert!(after.changed >= before.changed);
    }

    #[tokio::test]
    async fn a_created_time_is_set_or_refused() {
        let tool = Tool::new(0o644);
        let result = tool
            .apply(PropertyChange {
                modified: Some(2_000),
                created: Some(1_000),
                ..Default::default()
            })
            .await;
        if cfg!(target_os = "macos") {
            result.unwrap();
            let after = tool.info().await;
            assert_eq!((after.created, after.modified), (Some(1_000), Some(2_000)));
        } else {
            assert_eq!(
                result.unwrap_err().kind,
                newt_common::ErrorKind::NotSupported
            );
            assert_ne!(tool.info().await.modified, Some(2_000));
        }
    }

    #[tokio::test]
    async fn a_links_times_are_its_own() {
        let tool = Tool::new(0o644);
        let before = tool.info().await;
        let link = tool.native.with_file_name("link");
        std::os::unix::fs::symlink(&tool.native, &link).unwrap();
        let link = PathBuf::from_native(&link);
        let vfs = LocalVfs::new();
        let change = PropertyChange {
            modified: Some(1_000),
            ..Default::default()
        };
        vfs.apply_properties(&link, &change).await.unwrap();
        assert_eq!(
            vfs.file_info(&link, false).await.unwrap().modified,
            Some(1_000)
        );
        assert_eq!(tool.info().await.modified, before.modified);
    }
}

#[cfg(test)]
mod same_file_tests {
    use std::sync::Arc;

    use crate::vfs::Vfs;
    use crate::vfs::local::LocalVfs;
    use newt_common::path::PathBuf;

    struct Fixture {
        _dir: tempfile::TempDir,
        vfs: Arc<LocalVfs>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                _dir: tempfile::tempdir().expect("tempdir"),
                vfs: Arc::new(LocalVfs::new()),
            }
        }

        /// VFS path of `name` inside the fixture directory.
        fn path(&self, name: &str) -> PathBuf {
            PathBuf::from_native(&self._dir.path().join(name))
        }

        fn write(&self, name: &str) -> PathBuf {
            std::fs::write(self._dir.path().join(name), b"x").expect("write");
            self.path(name)
        }

        /// Whether the volume under test folds case — a stock macOS or
        /// Windows volume does, ext4 doesn't, and APFS can be formatted
        /// either way. Decided by asking the filesystem, so the tests
        /// below assert what's true *here* rather than what's true on the
        /// author's laptop.
        fn volume_folds_case(&self) -> bool {
            std::fs::write(self._dir.path().join("CaseProbe"), b"x").expect("write");
            let folds = self._dir.path().join("caseprobe").exists();
            std::fs::remove_file(self._dir.path().join("CaseProbe")).expect("remove");
            folds
        }
    }

    #[tokio::test]
    async fn a_file_is_itself() {
        let fx = Fixture::new();
        let a = fx.write("a.txt");
        assert!(fx.vfs.same_file(&a, &a).await.unwrap());
    }

    #[tokio::test]
    async fn distinct_files_are_not_the_same() {
        let fx = Fixture::new();
        let (a, b) = (fx.write("a.txt"), fx.write("b.txt"));
        assert!(!fx.vfs.same_file(&a, &b).await.unwrap());
    }

    #[tokio::test]
    async fn an_absent_path_is_nothing_s_twin() {
        let fx = Fixture::new();
        let a = fx.write("a.txt");
        let missing = fx.path("missing.txt");
        let also_missing = fx.path("also-missing.txt");

        assert!(!fx.vfs.same_file(&a, &missing).await.unwrap());
        assert!(!fx.vfs.same_file(&missing, &a).await.unwrap());
        // Two absent paths must not compare equal just because both
        // resolve to "no identity".
        assert!(!fx.vfs.same_file(&missing, &also_missing).await.unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hardlinks_are_the_same_file() {
        let fx = Fixture::new();
        let a = fx.write("a.txt");
        std::fs::hard_link(
            fx._dir.path().join("a.txt"),
            fx._dir.path().join("link.txt"),
        )
        .expect("hard_link");
        let link = fx.path("link.txt");

        // Same inode, different name — what `cp` refuses to copy onto itself.
        assert!(fx.vfs.same_file(&a, &link).await.unwrap());
    }

    #[tokio::test]
    async fn case_variants_follow_the_volume() {
        let fx = Fixture::new();
        let folds = fx.volume_folds_case();
        let upper = fx.write("Foo.txt");
        let lower = fx.path("foo.txt");

        assert_eq!(fx.vfs.same_file(&upper, &lower).await.unwrap(), folds);
    }

    /// The whole point of the exercise: on a case-insensitive volume the
    /// rename must actually go through rather than trip over its own
    /// destination.
    #[tokio::test]
    async fn case_only_rename_succeeds_on_a_folding_volume() {
        let fx = Fixture::new();
        if !fx.volume_folds_case() {
            return;
        }
        let upper = fx.write("Foo.txt");
        let lower = fx.path("foo.txt");

        fx.vfs
            .rename(&upper, &lower, &Default::default())
            .await
            .expect("rename");

        let names: Vec<String> = std::fs::read_dir(fx._dir.path())
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["foo.txt".to_string()]);
    }
}

#[cfg(test)]
mod exclusive_write_tests {
    use crate::vfs::Vfs;
    use crate::vfs::attributes::WriteOptions;
    use crate::vfs::local::LocalVfs;
    use newt_common::ErrorKind;
    use newt_common::path::PathBuf;

    fn create_new() -> WriteOptions {
        WriteOptions {
            create_new: true,
            ..Default::default()
        }
    }

    /// Things a `create_new` must not write over, by name.
    fn obstacles(dir: &std::path::Path) -> Vec<&'static str> {
        std::fs::write(dir.join("file"), b"old").unwrap();
        std::fs::create_dir(dir.join("dir")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("nowhere", dir.join("dangling")).unwrap();
            vec!["file", "dir", "dangling"]
        }
        #[cfg(not(unix))]
        vec!["file", "dir"]
    }

    /// The names `obstacles` makes, with `more`, sorted.
    fn obstacles_and(more: &[&str]) -> Vec<String> {
        let mut names = vec!["dir", "file"];
        #[cfg(unix)]
        names.push("dangling");
        names.extend(more);
        let mut names = names.into_iter().map(String::from).collect::<Vec<_>>();
        names.sort();
        names
    }

    #[tokio::test]
    async fn create_new_refuses_whatever_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        for name in obstacles(dir.path()) {
            let path = PathBuf::from_native(&dir.path().join(name));
            let refused = vfs.overwrite_async(&path, &create_new()).await.err();
            assert_eq!(
                refused.map(|e| e.kind),
                Some(ErrorKind::AlreadyExists),
                "{name}"
            );
        }
        assert_eq!(std::fs::read(dir.path().join("file")).unwrap(), b"old");
        assert!(!dir.path().join("nowhere").exists());
    }

    /// Dropped off the runtime, the writer removes its file inline rather
    /// than on the blocking pool, so the result is there to assert.
    fn drop_off_runtime(writer: Box<dyn crate::vfs::VfsAsyncWriter>) {
        std::thread::spawn(move || drop(writer)).join().unwrap();
    }

    #[tokio::test]
    async fn an_unfinished_create_new_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let native = dir.path().join("new");
        let path = PathBuf::from_native(&native);

        let writer = vfs.overwrite_async(&path, &create_new()).await.unwrap();
        assert!(native.exists());
        drop_off_runtime(writer);
        assert!(!native.exists());

        let mut writer = vfs.overwrite_async(&path, &create_new()).await.unwrap();
        writer.write(b"partial").await.unwrap();
        drop_off_runtime(writer);
        assert!(!native.exists());
    }

    #[tokio::test]
    async fn an_unfinished_plain_write_leaves_what_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let native = dir.path().join("old");
        std::fs::write(&native, b"old").unwrap();

        let mut writer = vfs
            .overwrite_async(&PathBuf::from_native(&native), &WriteOptions::default())
            .await
            .unwrap();
        writer.write(b"partial").await.unwrap();
        drop_off_runtime(writer);
        assert!(native.exists());
    }

    fn replace() -> WriteOptions {
        WriteOptions {
            replace: true,
            ..Default::default()
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_replacement_lands_whole_on_finish_and_keeps_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let target = dir.path().join("notes.txt");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
        let xattrs = xattr::set(&target, "user.newt.test", b"kept").is_ok();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let mut writer = vfs
            .overwrite_async(&PathBuf::from_native(&link), &replace())
            .await
            .unwrap();
        writer.write(b"new contents").await.unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        writer.finish().await.unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new contents");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        if xattrs {
            assert_eq!(
                xattr::get(&target, "user.newt.test").unwrap().as_deref(),
                Some(b"kept".as_slice())
            );
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_unfinished_replacement_leaves_the_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let target = dir.path().join("notes.txt");
        std::fs::write(&target, b"old").unwrap();
        let mut writer = vfs
            .overwrite_async(&PathBuf::from_native(&target), &replace())
            .await
            .unwrap();
        writer.write(b"partial").await.unwrap();
        drop_off_runtime(writer);
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hard_linked_file_refuses_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let target = dir.path().join("notes.txt");
        std::fs::write(&target, b"old").unwrap();
        std::fs::hard_link(&target, dir.path().join("snapshot.txt")).unwrap();
        let refused = vfs
            .overwrite_async(&PathBuf::from_native(&target), &replace())
            .await
            .err()
            .unwrap();
        assert_eq!(refused.kind, newt_common::ErrorKind::NotSupported);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[tokio::test]
    async fn create_new_finishes_an_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        let native = dir.path().join("empty");
        let writer = vfs
            .overwrite_async(&PathBuf::from_native(&native), &create_new())
            .await
            .unwrap();
        writer.finish().await.unwrap();
        assert_eq!(std::fs::read(&native).unwrap(), b"");
    }

    #[tokio::test]
    async fn copy_within_under_create_new_refuses_whatever_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        std::fs::write(dir.path().join("src"), b"new").unwrap();
        let src = PathBuf::from_native(&dir.path().join("src"));
        for name in obstacles(dir.path()) {
            let path = PathBuf::from_native(&dir.path().join(name));
            let refused = vfs.copy_within(&src, &path, &create_new()).await.err();
            assert_eq!(
                refused.map(|e| e.kind),
                Some(ErrorKind::AlreadyExists),
                "{name}"
            );
        }
        assert_eq!(std::fs::read(dir.path().join("file")).unwrap(), b"old");
        assert!(!dir.path().join("nowhere").exists());
        let mut names = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, obstacles_and(&["src"]));

        let fresh = dir.path().join("fresh");
        vfs.copy_within(&src, &PathBuf::from_native(&fresh), &create_new())
            .await
            .unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn a_reserved_copy_carries_the_data_and_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (src, to) = (dir.path().join("src"), dir.path().join("to"));
        std::fs::write(&src, b"payload").unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
        let reserved = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .unwrap();

        super::copy_into_reserved(&src, &to, reserved).unwrap();

        assert_eq!(std::fs::read(&to).unwrap(), b"payload");
        let mode = std::fs::metadata(&to).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn a_reserved_copy_is_not_redirected_by_a_link_swapped_in() {
        let dir = tempfile::tempdir().unwrap();
        let (src, to) = (dir.path().join("src"), dir.path().join("to"));
        std::fs::write(&src, b"payload").unwrap();
        let reserved = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .unwrap();
        std::fs::remove_file(&to).unwrap();
        std::os::unix::fs::symlink("elsewhere", &to).unwrap();

        super::copy_into_reserved(&src, &to, reserved).unwrap();

        assert!(!dir.path().join("elsewhere").exists());
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn launch_services_says_which_folders_are_packages() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Tool.app", "Notes.rtfd", "plain"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let vfs = LocalVfs::new();
        let is_package = |name: &str| {
            let path = PathBuf::from_native(&dir.path().join(name));
            let vfs = &vfs;
            async move { vfs.is_package(&path).await.unwrap() }
        };
        assert!(is_package("Tool.app").await);
        assert!(is_package("Notes.rtfd").await);
        assert!(!is_package("plain").await);
    }

    #[tokio::test]
    async fn exchange_swaps_two_names_or_is_not_supported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), b"A").unwrap();
        std::fs::create_dir(dir.path().join("b")).unwrap();
        let vfs = LocalVfs::new();
        let (a, b) = (
            PathBuf::from_native(&dir.path().join("a")),
            PathBuf::from_native(&dir.path().join("b")),
        );
        match vfs.exchange(&a, &b).await {
            Ok(()) => {
                assert!(dir.path().join("a").is_dir());
                assert_eq!(std::fs::read(dir.path().join("b")).unwrap(), b"A");
            }
            Err(e) => assert_eq!(e.kind, newt_common::ErrorKind::NotSupported, "{e}"),
        }
    }

    #[tokio::test]
    async fn rename_without_replacing_refuses_whatever_is_there() {
        let no_replace = crate::vfs::attributes::RenameOptions { no_replace: true };
        let dir = tempfile::tempdir().unwrap();
        let vfs = LocalVfs::new();
        std::fs::write(dir.path().join("src"), b"new").unwrap();
        let src = PathBuf::from_native(&dir.path().join("src"));
        for name in obstacles(dir.path()) {
            let path = PathBuf::from_native(&dir.path().join(name));
            match vfs.rename(&src, &path, &no_replace).await {
                // A filesystem without RENAME_NOREPLACE: nothing to test here.
                Err(e) if e.kind == ErrorKind::NotSupported => return,
                result => assert_eq!(
                    result.err().map(|e| e.kind),
                    Some(ErrorKind::AlreadyExists),
                    "{name}"
                ),
            }
        }
        assert_eq!(std::fs::read(dir.path().join("src")).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.path().join("file")).unwrap(), b"old");

        let fresh = dir.path().join("fresh");
        vfs.rename(&src, &PathBuf::from_native(&fresh), &no_replace)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"new");
        assert!(!dir.path().join("src").exists());
    }
}

#[cfg(all(test, unix))]
mod special_file_tests {
    use std::time::Duration;

    use crate::vfs::Vfs;
    use crate::vfs::local::LocalVfs;
    use newt_common::path::PathBuf;

    /// A FIFO nobody writes to: reading it would block forever.
    #[tokio::test]
    async fn stat_of_a_fifo_does_not_read_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let native = dir.path().join("pipe");
        let c_path = std::ffi::CString::new(native.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o644) }, 0);

        let vfs = LocalVfs::new();
        let path = PathBuf::from_native(&native);
        assert!(vfs.file_info(&path, false).await.unwrap().is_special());
        tokio::time::timeout(Duration::from_secs(5), vfs.file_info(&path, true))
            .await
            .expect("file_info blocked on the FIFO")
            .unwrap();
    }
}

#[cfg(test)]
mod watch_tests {
    use std::time::Duration;

    use crate::vfs::Vfs;
    use crate::vfs::local::LocalVfs;
    use newt_common::path::PathBuf;

    /// On macOS a temporary directory sits behind a symlink (`/var` →
    /// `/private/var`), where FSEvents reports the resolved path.
    #[tokio::test]
    async fn a_change_wakes_a_watch_through_a_symlinked_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vfs = LocalVfs::new();
        let path = PathBuf::from_native(dir.path());
        let watch = vfs.poll_changes(&path);
        tokio::pin!(watch);
        // The watch registers somewhere inside the future, with no signal
        // for when it has: keep changing the directory until it wakes.
        let woke = tokio::time::timeout(Duration::from_secs(10), async {
            for i in 0.. {
                tokio::select! {
                    result = &mut watch => return result,
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {
                        std::fs::write(dir.path().join(format!("f{i}")), b"x").unwrap();
                    }
                }
            }
            unreachable!()
        })
        .await;
        woke.expect("no change was reported").unwrap();
    }
}

#[cfg(test)]
mod creation_tests {
    use super::names_a_stream;

    #[test]
    fn a_colon_names_a_stream_unless_it_is_one_on_purpose() {
        assert!(!names_a_stream("plain.txt", false));
        assert!(names_a_stream("a:b", false));
        assert!(names_a_stream("a:b", true));
        assert!(names_a_stream("2026-10-14T12:00:00.json", true));
        assert!(names_a_stream("a:s:$DATA", false));
        assert!(!names_a_stream("a:s:$DATA", true));
        assert!(names_a_stream(":s:$DATA", true));
        assert!(names_a_stream("a::$DATA", true));
        assert!(names_a_stream("a:s:t:$DATA", true));
    }
}
