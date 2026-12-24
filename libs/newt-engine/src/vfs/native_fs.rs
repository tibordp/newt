//! The descriptor of a machine's own filesystem, however it is reached: this
//! process's (`LocalVfs`), or one proxied over RPC (`RemoteVfs`).

use serde::{Deserialize, Serialize};

use newt_common::Error;
use newt_common::path::{Path, PathBuf};

use super::path_style::{self, NamedStreams, PathStyle};
use super::registry::decode_descriptor;
use super::{
    Breadcrumb, DisplayPathMatch, EncodedDescriptor, MetadataTraits, VfsDescriptor, VfsType,
};

/// What a machine says of its own filesystem. Only code running on that
/// machine can tell, so anyone else gets it from there.
///
/// It holds for as long as the filesystem is mounted. What can change
/// meanwhile (a Windows filesystem's drives) is asked for when needed
/// (`Vfs::roots`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct NativeFs {
    pub style: PathStyle,
    pub streams: NamedStreams,
    /// Whether a file's created time can be set; Linux only reports it.
    pub sets_created: bool,
    /// Whether the machine's own copy keeps extended attributes. On macOS
    /// they are Finder tags, quarantine, signatures of scripts. Linux's `cp`
    /// keeps them only when asked, and there they are mostly security labels
    /// not to copy blindly; Windows has no user extended attributes to read.
    pub copies_xattrs: bool,
    /// Whether files have flags beyond their mode, which make up their
    /// property sheet: Windows's attributes, macOS's `chflags`.
    pub has_flags: bool,
}

impl NativeFs {
    /// The filesystem of the machine this process runs on.
    pub fn this_machine() -> Self {
        Self {
            style: PathStyle::host(),
            streams: NamedStreams::host(),
            sets_created: cfg!(any(target_os = "macos", windows)),
            copies_xattrs: cfg!(target_os = "macos"),
            has_flags: cfg!(any(target_os = "macos", windows)),
        }
    }
}

/// How a machine's filesystem is reached from the registry it is mounted in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
    /// It belongs to the process that holds the registry.
    Local,
    /// The app's machine, exposed into a remote session.
    Remote,
    /// Through an FS-only agent (`vfs::agent`).
    Agent {
        /// The transport, shown as the filesystem's name: `Docker`, `SSH`.
        kind: String,
        /// The target: the container's name, the host.
        label: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeFsDescriptor {
    pub fs: NativeFs,
    pub reach: Reach,
}

impl NativeFsDescriptor {
    pub fn this_machine() -> Self {
        Self {
            fs: NativeFs::this_machine(),
            reach: Reach::Local,
        }
    }

    /// The filesystem an agent serves: `own` is the agent's description of
    /// it, and the mounting side only names it.
    pub fn of_agent(own: &EncodedDescriptor, kind: String, label: String) -> Self {
        let own: Self = own.decode_as("local");
        Self {
            fs: own.fs,
            reach: Reach::Agent { kind, label },
        }
    }
}

inventory::submit!(VfsType {
    name: "local",
    display_name: "Local",
    auto_mount_request: None,
    decode: decode_descriptor::<NativeFsDescriptor>,
});
inventory::submit!(VfsType {
    name: "remote",
    display_name: "Remote",
    auto_mount_request: None,
    decode: decode_descriptor::<NativeFsDescriptor>,
});
inventory::submit!(VfsType {
    name: "agent",
    display_name: "Remote",
    auto_mount_request: None,
    decode: decode_descriptor::<NativeFsDescriptor>,
});

impl VfsDescriptor for NativeFsDescriptor {
    fn type_name(&self) -> &'static str {
        match self.reach {
            Reach::Local => "local",
            Reach::Remote => "remote",
            Reach::Agent { .. } => "agent",
        }
    }
    fn display_name(&self) -> &str {
        match &self.reach {
            Reach::Local => "Local",
            Reach::Remote => "Remote",
            Reach::Agent { kind, .. } => kind,
        }
    }
    fn mount_label(&self) -> Option<String> {
        match &self.reach {
            Reach::Local | Reach::Remote => None,
            Reach::Agent { label, .. } => Some(label.clone()),
        }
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
    fn can_set_created(&self) -> bool {
        self.fs.sets_created
    }
    fn can_set_owner_by_name(&self) -> bool {
        self.fs.style == PathStyle::Unix
    }
    fn has_extended_properties(&self) -> bool {
        self.fs.has_flags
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

    fn copies_xattrs(&self) -> bool {
        self.fs.copies_xattrs
    }

    /// Where files have streams, the machine's own copy keeps them (Finder
    /// and `cp` on macOS, Explorer on Windows): a resource fork, or the Mark
    /// of the Web, which Windows keeps in a stream.
    fn copies_streams(&self) -> bool {
        self.fs.streams != NamedStreams::None
    }

    fn path_style(&self) -> PathStyle {
        self.fs.style
    }

    fn format_path(&self, path: &Path) -> String {
        path_style::local_display_path(path, self.fs.style)
    }

    fn breadcrumbs(&self, path: &Path) -> Vec<Breadcrumb> {
        path_style::local_breadcrumbs(path, self.fs.style)
    }

    fn navigable_parent(&self, path: &Path) -> Option<PathBuf> {
        path_style::navigable_parent(path, self.fs.style)
    }

    /// Not a question of how many roots there are: a Windows filesystem
    /// with only a `C:` drive is split all the same, its root `C:\` and
    /// never `/`.
    fn has_unified_root(&self) -> bool {
        self.fs.style == PathStyle::Unix
    }

    fn try_parse_display_path(&self, input: &str) -> Option<DisplayPathMatch> {
        // Windows syntax is distinctive (`C:\…`, `\\server\share`), and a
        // Windows-styled client-local mount is the only place it can mean
        // anything in a Unix-rooted remote session — so claim it here and
        // Ctrl+L / Shift+<drive> land on the right VFS. Unix-style input
        // deliberately stays unclaimed: it belongs to the session root via
        // shell expansion on the agent.
        if self.reach != Reach::Remote || self.fs.style != PathStyle::Windows {
            return None;
        }
        Some(DisplayPathMatch::exact(PathBuf::from_typed_display(input)?))
    }

    fn metadata_traits(&self) -> MetadataTraits {
        MetadataTraits {
            unix_owner: self.fs.style == PathStyle::Unix,
            windows_attributes: self.fs.style == PathStyle::Windows,
        }
    }

    fn stream_path(&self, path: &Path, name: &str) -> Result<PathBuf, Error> {
        path_style::stream_path(path, name, self.fs.streams)
    }
}
