pub mod agent;
pub mod archive;
pub mod attributes;
pub mod background_job;
pub mod change_notifier;
pub mod disc;
pub mod file;
#[cfg(target_os = "macos")]
mod fsevents;
pub mod gitignore;
pub mod local;
pub(crate) mod local_attributes;
#[cfg(any(target_os = "macos", windows))]
mod local_flags;
pub mod mount;
pub mod native_fs;
pub mod origin;
pub mod path_style;
mod pipelined_read;
pub mod progress;
pub mod properties;
pub mod registry;
pub mod remote;
pub mod s3;
pub mod search;
pub mod sftp;
mod trash;
pub mod volume;
pub mod walk;

pub use archive::{
    ArchiveFormat, CompressedFileVfs, SevenZArchiveVfs, TarArchiveVfs, TarArchiveVfsDescriptor,
    ZipArchiveVfs,
};
pub use background_job::{BackgroundJob, ConsumerGuard, JobHandle, JobStatus, RestartPolicy};
pub use change_notifier::VfsChangeNotifier;
pub use disc::DiscVfs;
pub use file::{File, FileChunk, FileList, FsStats, Mode, Symlink, ToUnix, UserGroup};
pub use local::LocalVfs;
pub use mount::{
    MountContext, MountRequest, MountResponse, MountedFile, MountedVfsInfo, SNIFF_LEN, SftpAskpass,
    VfsManager, VfsManagerRemote, VfsRegistryManager, sniff_mount_request,
};
pub use native_fs::{NativeFs, NativeFsDescriptor, Reach};
pub use origin::OriginDisplay;
pub use path_style::{NamedStreams, PathStyle, unix_breadcrumbs, unix_display_path};
pub use progress::{
    NoopProgressSink, ProgressReporter, RemoteProgressSink, ScopedReporter, VfsProgress,
    VfsProgressSink,
};
pub use properties::{
    PropertyChange, PropertyField, PropertyFieldValue, PropertyGrant, PropertyGrantee,
    PropertyGroup, PropertyPatch, PropertyPatchOp, PropertySheet, PropertyValuePatch, SheetFold,
};
pub use registry::{EncodedDescriptor, VfsRegistry, VfsRegistryFs, VfsType, vfs_type, vfs_types};
pub use remote::RemoteVfs;
pub use s3::{S3Credentials, S3Vfs, S3VfsDescriptor};
pub use search::{SearchParams, SearchVfs, SearchVfsDescriptor};
pub use sftp::SftpVfs;
pub use volume::{RootInfo, VolumeInfo, VolumeKind};

use std::time::SystemTime;

use futures::StreamExt;

use serde::{Deserialize, Serialize};

use tokio::io::AsyncRead;
use tokio::sync::mpsc;

use newt_common::Error;

/// Default chunk size for VFS read/copy buffers and streaming channels.
///
/// Used by file copy loops, the RPC dispatcher chunking host→agent reads,
/// and archive/SFTP streaming readers. 64 KiB is large enough to amortise
/// syscall/RPC overhead without holding much memory per in-flight chunk.
pub const VFS_READ_CHUNK_SIZE: usize = 64 * 1024;

/// Maximum in-VFS symlink hops before declaring a loop, for backends that
/// resolve symlinks against their own index (archives, disc images).
/// Matches Linux MAXSYMLINKS.
pub(crate) const MAX_SYMLINK_HOPS: usize = 40;

// Within this module (and the Vfs trait surface) `Path`/`PathBuf` mean the
// platform-independent VFS path types, never `std::path`. The few places
// that still need the std types refer to them as `std::path::PathBuf`.
use newt_common::path::{Path, PathBuf, VfsPath};

// ---------------------------------------------------------------------------
// Breadcrumb — a segment in a display path
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Breadcrumb {
    pub label: String,
    /// Where the segment leads: a `/`-separated path from the root of the
    /// VFS that made it, in which a `..` above that root steps out into
    /// the VFS's origin (an archive's crumbs lead back up the directories
    /// holding it). Not a display path.
    pub nav_path: String,
    pub note: Option<BreadcrumbNote>,
}

/// A short suffix to a breadcrumb's label, with details shown on hover: a
/// search's name patterns, and everything else it was asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct BreadcrumbNote {
    pub text: String,
    pub details: Vec<BreadcrumbDetail>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct BreadcrumbDetail {
    pub label: String,
    pub value: String,
}

// ---------------------------------------------------------------------------
// VfsDescriptor — what a mounted filesystem is and can do
// ---------------------------------------------------------------------------

/// Which optional per-entry metadata families a VFS actually populates
/// on its `File`s — drives which file-list columns a pane offers (see
/// `VfsDescriptor::metadata_traits`). A column whose family is absent
/// would only ever render empty cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, specta::Type)]
pub struct MetadataTraits {
    /// `File::user`/`group`/`mode` are real: Unix-shaped local/remote
    /// FSes, SFTP, tar archives, Rock Ridge disc images.
    pub unix_owner: bool,
    /// `File::attributes` carries Windows `FILE_ATTRIBUTE_*` bits
    /// (Windows-shaped local/remote FSes only).
    pub windows_attributes: bool,
}

/// Result of `try_parse_display_path`. Lower priority values are preferred.
/// Within the same priority, mount order (first mounted wins) is used as
/// a tiebreaker via stable sort.
pub struct DisplayPathMatch {
    pub path: PathBuf,
    pub priority: DisplayPathPriority,
}

/// Priority for display path resolution. Variants are ordered from
/// highest priority (most specific) to lowest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DisplayPathPriority {
    /// Exact scoped match (e.g., S3 mount for a specific bucket).
    Exact = 0,
    /// Generic prefix match (e.g., unscoped S3 mount matching any s3:// path).
    Generic = 1,
}

impl DisplayPathMatch {
    pub fn exact(path: PathBuf) -> Self {
        Self {
            path,
            priority: DisplayPathPriority::Exact,
        }
    }

    pub fn generic(path: PathBuf) -> Self {
        Self {
            path,
            priority: DisplayPathPriority::Generic,
        }
    }
}

/// How a VFS type relates to its `Vfs::origin` — the position in another
/// VFS it was mounted from. Governs what escaping `..` above the root
/// means (and terminal-cwd resolution through synthetic mounts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginKind {
    /// Standalone — no origin to escape to; `..` clamps at the root
    /// (local, S3, SFTP, Remote).
    None,
    /// The origin names the *entry* the mount was made of (an archive
    /// file). Escaping `..` pops it, landing beside the entry with it
    /// focused; terminal cwd is its enclosing directory.
    Entry,
    /// The origin is the *directory* the mount was derived from (a
    /// search root). Escaping `..` (and terminal cwd) lands in the
    /// origin itself.
    Directory,
}

/// A descriptor's own fields as bytes, for `EncodedDescriptor`.
pub trait EncodeDescriptor {
    fn encode(&self) -> Vec<u8>;
}

impl<T: Serialize> EncodeDescriptor for T {
    fn encode(&self) -> Vec<u8> {
        bincode::serialize(self).expect("a descriptor encodes")
    }
}

/// One mounted filesystem as its owner describes it: what it can do, and how
/// its paths look. It holds whatever that takes and does no I/O, so both
/// sides of a connection have a copy (`EncodedDescriptor`) that answers
/// alike. What it says is fixed for the mount's lifetime; anything that
/// changes, or depends on the path, is asked of the `Vfs`.
pub trait VfsDescriptor: EncodeDescriptor + Send + Sync + std::fmt::Debug {
    /// `VfsType::name`.
    fn type_name(&self) -> &'static str;
    fn display_name(&self) -> &str;

    // --- Browse ---
    fn can_watch(&self) -> bool;

    // --- Read ---
    fn can_read(&self) -> bool;

    // --- Write ---
    fn can_overwrite(&self) -> bool;
    fn can_create_directory(&self) -> bool;
    fn can_create_symlink(&self) -> bool;
    fn can_touch(&self) -> bool;
    fn can_truncate(&self) -> bool;
    /// `Vfs::write_range`: overwrite bytes in place. Object stores cannot.
    fn can_write_range(&self) -> bool;
    fn can_set_metadata(&self) -> bool;
    /// Whether `Vfs::set_metadata` takes `VfsMetadata::created`.
    fn can_set_created(&self) -> bool {
        false
    }
    /// Whether an owner or group can be set by account name
    /// (`Attribute::OwnerName` / `GroupName`), not only by number.
    fn can_set_owner_by_name(&self) -> bool {
        false
    }

    // --- Delete ---
    fn can_remove(&self) -> bool;
    fn can_remove_tree(&self) -> bool;
    /// Whether `Vfs::trash_item` is available (OS / freedesktop trash).
    /// Only real local filesystems — on whichever machine owns them —
    /// qualify. Impls overriding `trash_item` must override this too.
    fn can_trash(&self) -> bool {
        false
    }

    // --- Capabilities ---
    fn has_symlinks(&self) -> bool;
    fn can_stat_directories(&self) -> bool;
    fn can_fs_stats(&self) -> bool;
    /// Whether `Vfs::list_recursive` serves a subtree in one listing. A
    /// walk over such a VFS never lists a directory at a time.
    fn can_list_recursive(&self) -> bool {
        false
    }

    /// Whether this VFS serves a property sheet (`Vfs::get_property_sheet`
    /// / `apply_properties`) — per-VFS extras beyond `VfsMetadata`, e.g.
    /// S3 ACLs and user metadata. Gates the sheet section in the
    /// Properties dialog (and the fetch, so VFSes without sheets pay
    /// nothing).
    fn has_extended_properties(&self) -> bool {
        false
    }

    // --- Same-VFS fast paths ---
    fn can_rename(&self) -> bool;
    fn can_copy_within(&self) -> bool;
    fn can_hard_link(&self) -> bool;

    /// Whether two names are one entry exactly when their bytes are equal:
    /// object stores and archives. Never true for a real filesystem, local
    /// or remote, whose rules only `Vfs::same_file` knows.
    fn exact_names(&self) -> bool {
        false
    }

    // --- Origin ---
    /// How this VFS type relates to its `Vfs::origin`, if it has one.
    /// Must agree with `Vfs::origin()`: return [`OriginKind::None`] iff
    /// `origin()` is `None`.
    fn origin_kind(&self) -> OriginKind {
        OriginKind::None
    }

    /// Whether this VFS is "ephemeral" — short-lived, scoped to a single
    /// user action, and not something the user would want to navigate
    /// back to from a fresh selector (e.g. an archive mount tied to a
    /// specific origin file, or a search VFS whose params are baked in
    /// at mount time). Two consequences:
    ///
    /// 1. Auto-cleanup: the main window unmounts ephemeral VFSes that
    ///    no pane references — directly *or* via back/forward history.
    /// 2. UI: the VFS selector hides ephemeral mounts (they're reachable
    ///    via history; surfacing them as switchable destinations would
    ///    just be noise).
    ///
    /// Defaults to `false`. Override to `true` for synthetic / origin-
    /// derived VFSes.
    fn is_ephemeral(&self) -> bool {
        false
    }

    /// Whether panes on this VFS should auto-refresh on window focus.
    /// Defaults to true (suitable for local/remote filesystems). Override
    /// to false for VFSes where listing is expensive (S3, SFTP, archives).
    fn auto_refresh(&self) -> bool {
        true
    }

    /// Whether this VFS implements `Vfs::revalidate`. The navigation layer
    /// uses this to skip the call (and its RPC round-trip in remote
    /// sessions) for VFSes that hold no cached external state — e.g. the
    /// local filesystem. VFSes that override `revalidate` should also
    /// return `true` here.
    fn can_revalidate(&self) -> bool {
        false
    }

    /// Whether the recursive-search dialog (cmd+f) makes sense on a pane
    /// mounted on this VFS. Defaults to `true` — override only for VFSes
    /// where stacking a fresh search on top is incoherent. The motivating
    /// case is the search VFS itself: its entries are aliases to files in
    /// the underlying source, and a nested search produces duplicate keys
    /// and breaks operation routing. When this returns `false`, cmd+f
    /// refines via [`search_params`](Self::search_params) when available,
    /// else transparently falls back to the in-pane quick filter.
    fn can_search(&self) -> bool {
        true
    }

    /// When this VFS is itself a search-results view, the params it was
    /// mounted with — cmd+f on it reopens the search dialog pre-filled
    /// with these (rooted at `origin`) instead of starting a nested
    /// search. `None` for everything else.
    fn search_params(&self) -> Option<search::SearchParams> {
        None
    }

    // --- Copy defaults ---
    /// Whether a copy of a file from here takes its extended attributes
    /// along unless told otherwise.
    fn copies_xattrs(&self) -> bool {
        false
    }
    /// Likewise for its alternate streams.
    fn copies_streams(&self) -> bool {
        false
    }

    // --- Display ---
    /// How a path typed here splits into names, and which names are valid.
    /// Everything but a machine's own filesystem is `/`-separated,
    /// whatever machine it is mounted on.
    fn path_style(&self) -> PathStyle {
        PathStyle::Unix
    }
    fn format_path(&self, path: &Path) -> String;
    fn breadcrumbs(&self, path: &Path) -> Vec<Breadcrumb>;

    /// Logical parent of `path` within this VFS, or `None` if the path is
    /// at a root the user can't navigate above. Consulted by the pane's
    /// `..`-handler and any code that needs to walk upward. Different
    /// from `path.parent()` because some VFSes have non-trivial "root"
    /// boundaries — e.g. the local VFS on Windows refuses to navigate
    /// above a drive or share root.
    ///
    /// Default: pop one component; `None` only when already at the root.
    fn navigable_parent(&self, path: &Path) -> Option<PathBuf> {
        path.parent().map(Path::to_owned)
    }

    /// The root *containing* `path`: `/` on a unified-root FS, and the
    /// drive or share root on a split-root one — `/?/C:` for
    /// `/?/C:/Users/x`, `/?/UNC/server/share` for a path on that share.
    ///
    /// Answers what an absolute path fragment means when it carries no
    /// drive of its own: on Windows a leading `\` is drive-*relative*, so
    /// `\` and `\Users` resolve against the drive you are already on
    /// rather than against the filesystem's abstract root (which is the
    /// unlistable `\?\` position anyway).
    ///
    /// Derived from [`navigable_parent`](Self::navigable_parent) rather
    /// than from [`roots`](Self::roots) so it lands exactly where holding
    /// `..` down does, by construction. The walk is bounded by the path's
    /// own depth — a `navigable_parent` step never lengthens a path, so
    /// the bound is only ever reached at the root.
    fn root_of(&self, path: &Path) -> PathBuf {
        let mut current = path.to_owned();
        for _ in 0..path.components().count() {
            match self.navigable_parent(&current) {
                Some(parent) => current = parent,
                None => break,
            }
        }
        current
    }

    /// Whether the FS has a single `/` root. When false — a Windows
    /// filesystem, split into drives and shares — the VFS selector lists
    /// each of its [`Vfs::roots`] as a drive, and the FS is entered on one
    /// of them rather than at the unlistable `\\?\` position.
    fn has_unified_root(&self) -> bool {
        true
    }

    /// Try to parse a user-entered display path. Returns the VFS-internal path
    /// if this VFS recognizes the input (e.g., S3 recognizes "s3://...").
    /// Returns None if this VFS doesn't claim the input.
    /// Returns `Exact` for scoped matches (e.g., S3 mount scoped to a specific
    /// bucket), `Generic` for prefix matches (e.g., unscoped S3 mount).
    fn try_parse_display_path(&self, input: &str) -> Option<DisplayPathMatch>;

    /// Human-readable label for a mounted instance, e.g. the host for SFTP.
    /// Shown in the VFS selector next to the VFS display name.
    fn mount_label(&self) -> Option<String> {
        None
    }

    /// Which optional metadata families this VFS populates (see
    /// [`MetadataTraits`]). Default: none — right for S3,
    /// zip archives, and search results.
    fn metadata_traits(&self) -> MetadataTraits {
        MetadataTraits::default()
    }

    /// Where the named stream `name` of the file at `path` goes when
    /// written here. `NotSupported` where the filesystem keeps no such
    /// streams. Default: none.
    fn stream_path(&self, path: &Path, name: &str) -> Result<PathBuf, Error> {
        let _ = (path, name);
        Err(Error::not_supported())
    }
}

// ---------------------------------------------------------------------------
// VfsMetadata — for metadata preservation in copy
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct VfsMetadata {
    pub permissions: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub atime: Option<SystemTime>,
    pub mtime: Option<SystemTime>,
    pub created: Option<SystemTime>,
}

impl VfsMetadata {
    /// Derive from a listing entry — the natural source for VFSes whose
    /// attributes live in the index (archives, disc images, S3) rather than
    /// behind a stat call. Named users/groups don't map to numeric ids and
    /// are dropped.
    pub fn from_listing(file: &File) -> Self {
        fn id(ug: Option<&crate::vfs::UserGroup>) -> Option<u32> {
            match ug {
                Some(crate::vfs::UserGroup::Id(id)) => Some(*id),
                _ => None,
            }
        }
        Self {
            permissions: file.mode.as_ref().map(|m| m.0),
            uid: id(file.user.as_ref()),
            gid: id(file.group.as_ref()),
            atime: file.accessed.and_then(crate::vfs::file::from_unix),
            mtime: file.modified.and_then(crate::vfs::file::from_unix),
            created: file.created.and_then(crate::vfs::file::from_unix),
        }
    }
}

// ---------------------------------------------------------------------------
// VfsSpaceInfo
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VfsSpaceInfo {
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
}

// ---------------------------------------------------------------------------
// VfsAsyncWriter
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
pub trait VfsAsyncWriter: Send {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error>;
    async fn finish(self: Box<Self>) -> Result<(), Error>;
}

/// Positioned reads over one file, behind a handle held open for the
/// caller's whole read session. This is the primitive the archive/disc
/// engines loop on; `Vfs::read_range` stays the one-shot convenience for
/// sporadic access (a viewer chunk, a mime sniff). The handle pins the
/// file's identity where the backend can (an open fd, a pinned ETag), so
/// a file replaced mid-session doesn't get its bytes mixed across calls.
///
/// `read_at` fills `len` fully unless the file ends short; empty means
/// nothing at or past `offset`. Backends where probing past the end is an
/// error rather than a short read (S3 range GETs) rely on callers clamping
/// to a known file size — same contract as `read_range`.
#[async_trait::async_trait]
pub trait VfsRandomReader: Send {
    async fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, Error>;
}

/// A positioned-read handle on any VFS: the backend's own, or one over
/// `read_range` for a backend without them. Archive and disc mounts are
/// the latter; their entries never change under a reader, so there is no
/// identity to pin.
pub async fn open_read_at(
    vfs: &std::sync::Arc<dyn Vfs>,
    path: &Path,
) -> Result<Box<dyn VfsRandomReader>, Error> {
    match vfs.open_read_at(path).await {
        Err(e) if e.kind == newt_common::ErrorKind::NotSupported => Ok(Box::new(RangeReader {
            vfs: vfs.clone(),
            path: path.to_owned(),
        })),
        other => other,
    }
}

struct RangeReader {
    vfs: std::sync::Arc<dyn Vfs>,
    path: newt_common::path::PathBuf,
}

#[async_trait::async_trait]
impl VfsRandomReader for RangeReader {
    async fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        Ok(self.vfs.read_range(&self.path, offset, len).await?.data)
    }
}

/// Outcome of a `Vfs::revalidate` pass. Conveyed back to the navigation
/// layer so it can decide whether to treat any local caches as stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevalidationOutcome {
    /// The VFS's cached state is current; nothing was rebuilt. Navigation
    /// can rely on previously-observed structure.
    Fresh,
    /// The VFS detected drift and rebuilt internal state in place. The
    /// VFS identity (`VfsId`, descriptor, `origin`) is preserved, but
    /// any cached file listings / annotations / sizes the host or enrichers
    /// kept across the previous and current visit must be considered
    /// stale.
    Refreshed,
}

// ---------------------------------------------------------------------------
// Vfs trait
// ---------------------------------------------------------------------------

/// Return value of `Vfs::list_files`. Carries the entries plus a
/// `partial` names why the listing served is intrinsically incomplete —
/// a SearchVfs whose walker was cancelled, or that could not read part
/// of the tree — in the words the status bar shows on hover. It persists
/// across navigations to the same VFS, so a re-visit to a Cancelled
/// search still shows the partial state correctly. `VfsRegistryFs::list_files`
/// hoists it onto the registry-level `FileList` for consumer-side
/// rendering.
/// One entry of a flat listing: its full in-VFS path and dirent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlatEntry {
    pub path: newt_common::path::PathBuf,
    pub file: File,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct VfsFileList {
    pub files: Vec<File>,
    pub partial: Option<String>,
}

impl From<Vec<File>> for VfsFileList {
    fn from(files: Vec<File>) -> Self {
        Self {
            files,
            partial: None,
        }
    }
}

#[async_trait::async_trait]
pub trait Vfs: Send + Sync {
    // --- Descriptor ---
    fn descriptor(&self) -> &dyn VfsDescriptor;
    fn origin(&self) -> Option<&VfsPath> {
        None
    }
    /// The VFS was unmounted: stop its background work for good. It isn't
    /// dropped yet if a call in flight still holds it, and that call
    /// would otherwise keep the work going.
    fn unmounted(&self) {}

    // (helpers defined below for impls to use)

    // --- Browse ---
    /// The filesystem's roots as they are now, each with its volume
    /// classification where known: one `/` for a unified-root FS, one per
    /// drive and share for a Windows one, which come and go.
    async fn roots(&self) -> Result<Vec<volume::RootInfo>, Error> {
        Ok(vec![volume::RootInfo::root()])
    }

    async fn list_files(
        &self,
        path: &Path,
        batch_tx: Option<mpsc::Sender<Vec<File>>>,
    ) -> Result<VfsFileList, Error>;
    async fn poll_changes(&self, path: &Path) -> Result<(), Error>;
    async fn fs_stats(&self, path: &Path) -> Result<Option<FsStats>, Error>;

    /// Optional redirect: a synthetic VFS (e.g. flat search results) maps
    /// its in-vfs paths to real `VfsPath`s in another VFS. The registry
    /// consults this in `dereference` and rewrites every leaf op (read,
    /// write, rename, delete, metadata, ...) to hit the underlying file.
    /// `list_files` is the deliberate exception — listing must still hit
    /// the synthetic VFS itself to return the result set.
    ///
    /// Default returns `None` for "no redirect".
    async fn redirect_target(&self, path: &Path) -> Option<VfsPath> {
        let _ = path;
        None
    }

    /// Revalidate this VFS's cached state against its underlying source.
    /// Called by the host's navigation layer when a pane is about to land
    /// on a path inside this VFS that wasn't its previous location — so a
    /// VFS that caches external state (an archive's central directory, an
    /// SFTP connection, etc.) can detect drift and rebuild that state
    /// without losing the mount's identity (`VfsId`, descriptor,
    /// `origin`).
    ///
    /// VFSes that have something to do here must also override
    /// `VfsDescriptor::can_revalidate` so the navigation layer knows to
    /// dispatch the call (and pay the RPC round-trip in remote sessions).
    /// The default implementation returns `not_supported`, which the
    /// navigation layer treats as a programming error if it ever fires:
    /// reaching it means a descriptor advertised the capability while the
    /// `Vfs` impl didn't follow through.
    ///
    /// Returning `Refreshed` is an instruction to navigation-layer caches
    /// (file listings, enricher results) to treat any prior data for this
    /// VFS as stale; the next `list_files` will reflect the rebuilt
    /// state. Returning `Err` aborts the navigation; the pane is left at
    /// its previous path.
    async fn revalidate(&self) -> Result<RevalidationOutcome, Error> {
        Err(Error::not_supported())
    }

    // --- Read ---
    async fn open_read_async(
        &self,
        path: &Path,
    ) -> Result<Box<dyn AsyncRead + Send + Unpin>, Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    async fn read_range(&self, path: &Path, offset: u64, length: u64) -> Result<FileChunk, Error> {
        let _ = (path, offset, length);
        Err(Error::not_supported())
    }

    async fn open_read_at(&self, path: &Path) -> Result<Box<dyn VfsRandomReader>, Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    /// One entry. Without `follow`, the entry itself (`lstat`), as a
    /// listing row has it — a link's `is_dir` comes from its target, so a
    /// link to a directory is enterable. With `follow`, what the path
    /// leads to (`stat`): a final link is followed, everything describes its
    /// target, `symlink` is `None`, and a link that leads nowhere is an error.
    /// Either way `name` is the path's last component.
    async fn file_info(&self, path: &Path, follow: bool) -> Result<File, Error> {
        let _ = (path, follow);
        Err(Error::not_supported())
    }

    // --- Write ---
    /// Non-default `options` the VFS cannot honour are a `NotSupported`
    /// error, never silently dropped: the caller decides whether to retry
    /// without them.
    async fn overwrite_async(
        &self,
        path: &Path,
        options: &attributes::WriteOptions,
    ) -> Result<Box<dyn VfsAsyncWriter>, Error> {
        let _ = (path, options);
        Err(Error::not_supported())
    }

    async fn create_directory(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    /// Create a symlink at `link` whose raw contents are `target`.
    /// `target` is opaque link text (may be relative, may contain `..`)
    /// — *not* a navigable VFS path — so it's a `&str`, not a `Path`.
    async fn create_symlink(&self, link: &Path, target: &str) -> Result<(), Error> {
        let _ = (link, target);
        Err(Error::not_supported())
    }

    async fn touch(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    /// Overwrite `data` at `offset` in place. The range must lie within
    /// the file, which is neither truncated nor extended.
    async fn write_range(&self, path: &Path, offset: u64, data: &[u8]) -> Result<(), Error> {
        let _ = (path, offset, data);
        Err(Error::not_supported())
    }

    async fn truncate(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    // --- Delete ---
    async fn remove_file(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    async fn remove_dir(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    async fn remove_tree(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    /// Move a file or an entire directory tree to the OS trash.
    async fn trash_item(&self, path: &Path) -> Result<(), Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    // --- Metadata ---
    /// The default derives from `file_info`, so any VFS that surfaces
    /// mode/owner/timestamps in listings automatically supports metadata
    /// preservation as a copy source. Override where a dedicated stat call
    /// is cheaper or more precise (local, SFTP), or to answer for the
    /// remote side (`RemoteVfs`).
    async fn get_metadata(&self, path: &Path) -> Result<VfsMetadata, Error> {
        Ok(VfsMetadata::from_listing(
            &self.file_info(path, false).await?,
        ))
    }

    /// Applies to `path` itself, never to a symlink's target. The owner and
    /// group take effect before the permissions: changing them drops the
    /// set-UID and set-GID bits.
    async fn set_metadata(&self, path: &Path, meta: &VfsMetadata) -> Result<(), Error> {
        let _ = (path, meta);
        Err(Error::not_supported())
    }

    async fn resolve_link(&self, path: &Path) -> Result<newt_common::path::PathBuf, Error> {
        let file = self.file_info(path, false).await?;
        let target = file
            .symlink_target()
            .ok_or_else(|| Error::custom("link target unavailable"))?;
        let parent = path
            .parent()
            .map(Path::to_owned)
            .unwrap_or_else(newt_common::path::PathBuf::root);
        let mut result = if target.starts_with('/') {
            newt_common::path::PathBuf::root()
        } else {
            parent.to_owned()
        };
        for part in target.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    result = result
                        .parent()
                        .map(Path::to_owned)
                        .unwrap_or_else(newt_common::path::PathBuf::root)
                }
                part => result.push(part),
            }
        }
        Ok(result)
    }

    /// Each path's position in the order this source reads cheapest, for
    /// a caller that reads many files and can pick its sequence — an
    /// archive decodes once when read in stream order. `None` when the
    /// order is immaterial; a path with no position gets `u64::MAX`.
    async fn read_order(
        &self,
        paths: &[newt_common::path::PathBuf],
    ) -> Result<Option<Vec<u64>>, Error> {
        let _ = paths;
        Ok(None)
    }

    /// Every entry under `prefix` at any depth, for a source that lists
    /// a subtree cheaper than one directory at a time (an object store's
    /// delimiter-less listing). Batches go out as they are produced, in
    /// path order (byte-wise), and a dropped receiver ends the listing
    /// with `Ok`. Directories may be left out; the walker synthesizes
    /// them from the paths. Called only where the descriptor's
    /// `can_list_recursive` says so.
    async fn list_recursive(
        &self,
        prefix: &Path,
        tx: mpsc::Sender<Vec<FlatEntry>>,
    ) -> Result<(), Error> {
        let _ = (prefix, tx);
        Err(Error::not_supported())
    }

    async fn read_attribute(
        &self,
        path: &Path,
        kind: attributes::AttributeKind,
    ) -> Result<Option<attributes::Attribute>, Error> {
        use attributes::{Attribute, AttributeKind};
        match kind {
            AttributeKind::Metadata
            | AttributeKind::Timestamps
            | AttributeKind::Permissions
            | AttributeKind::Owner { by_name: false }
            | AttributeKind::Group { by_name: false } => Ok(None),
            AttributeKind::Owner { by_name: true } | AttributeKind::Group { by_name: true } => {
                let file = self.file_info(path, false).await?;
                let owner = matches!(kind, AttributeKind::Owner { .. });
                match if owner { file.user } else { file.group } {
                    Some(UserGroup::Name(name)) if owner => Ok(Some(Attribute::OwnerName(name))),
                    Some(UserGroup::Name(name)) => Ok(Some(Attribute::GroupName(name))),
                    _ => Err(Error::custom("source account name is unavailable")),
                }
            }
            // A filesystem that keeps none of these has none to carry.
            _ => Ok(None),
        }
    }

    async fn write_attribute(
        &self,
        path: &Path,
        attribute: &attributes::Attribute,
    ) -> Result<(), Error> {
        let _ = (path, attribute);
        Err(Error::not_supported())
    }

    async fn available_space(&self, path: &Path) -> Result<VfsSpaceInfo, Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    // --- Extended properties ---
    // A VFS with a sheet overrides `get_property_sheet`, `apply_properties`
    // and `VfsDescriptor::has_extended_properties`.
    async fn get_property_sheet(&self, path: &Path) -> Result<PropertySheet, Error> {
        let _ = path;
        Err(Error::not_supported())
    }

    /// The sheets of `paths` folded into one, by the side that has the
    /// files: a selection costs one call, however large.
    async fn fold_property_sheets(
        &self,
        paths: &[newt_common::path::PathBuf],
    ) -> Result<PropertySheet, Error> {
        const CONCURRENCY: usize = 8;
        let sheets: Vec<_> = paths.iter().map(|p| self.get_property_sheet(p)).collect();
        let mut sheets = futures::stream::iter(sheets).buffered(CONCURRENCY);
        let mut fold = SheetFold::default();
        while let Some(sheet) = sheets.next().await {
            fold.add(sheet);
        }
        fold.finish()
    }

    /// Applies `change` to `path` itself, never to a symlink's target.
    async fn apply_properties(&self, path: &Path, change: &PropertyChange) -> Result<(), Error> {
        properties::apply_fixed_part(self, path, change).await?;
        if change.sheet.is_empty() {
            Ok(())
        } else {
            Err(Error::not_supported())
        }
    }

    // --- Identity ---
    /// Whether two paths in this VFS denote the same file — what the
    /// *filesystem* thinks, not what string comparison thinks. Case
    /// folding, Unicode normalization (HFS+ NFD), Windows short names and
    /// trailing-dot stripping, hardlinks and bind mounts all let distinct
    /// strings name one file, and no amount of folding on our side gets
    /// that right: NTFS's uppercase table is frozen per-volume, APFS has
    /// its own, and ext4 casefold is per-*directory*. So ask the FS.
    ///
    /// Callers use this to tell a genuine conflict from a re-spelling:
    /// copying a file onto itself is refused outright, while renaming
    /// `Foo` to `foo` on a case-insensitive volume is a legitimate rename
    /// rather than an `AlreadyExists`.
    ///
    /// `false` when either path is absent — a destination that doesn't
    /// exist is nothing's twin.
    ///
    /// The default answers by exact path equality, which is *correct*
    /// (not merely conservative) for byte-keyed namespaces: S3, archives,
    /// search results. Implementors backed by a real filesystem must
    /// override it, `RemoteVfs` included — inheriting the default there
    /// would quietly answer for the wrong machine.
    async fn same_file(&self, a: &Path, b: &Path) -> Result<bool, Error> {
        Ok(a.as_wire_str() == b.as_wire_str())
    }

    // --- Same-VFS fast paths ---
    /// Move `from` to `to` within this VFS. `options` the backend cannot
    /// honour are `NotSupported`, which for `no_replace` includes every case
    /// a plain rename isn't supported.
    async fn rename(
        &self,
        from: &Path,
        to: &Path,
        options: &attributes::RenameOptions,
    ) -> Result<(), Error> {
        let _ = (from, to, options);
        Err(Error::not_supported())
    }

    /// Whether an existing directory is one item to its filesystem — a
    /// package that macOS presents as a file — so that something landing
    /// on it replaces it rather than merging into it. `false` where the
    /// filesystem has no such notion, which is everywhere but macOS.
    async fn is_package(&self, path: &Path) -> Result<bool, Error> {
        let _ = path;
        Ok(false)
    }

    /// Swap the names of two entries in one directory, atomically.
    /// `NotSupported` where the backend has no such primitive.
    async fn exchange(&self, a: &Path, b: &Path) -> Result<(), Error> {
        let _ = (a, b);
        Err(Error::not_supported())
    }

    /// `options` follow the same rule as `overwrite_async`.
    async fn copy_within(
        &self,
        from: &Path,
        to: &Path,
        options: &attributes::WriteOptions,
    ) -> Result<(), Error> {
        let _ = (from, to, options);
        Err(Error::not_supported())
    }

    async fn hard_link(&self, link: &Path, target: &Path) -> Result<(), Error> {
        let _ = (link, target);
        Err(Error::not_supported())
    }
}
