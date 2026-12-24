//! The flags a file has beyond its mode: macOS's `chflags`, Linux's
//! `chattr`, Windows's attributes.

use std::fs::Metadata;
use std::path::Path as StdPath;

use newt_common::Error;

use crate::vfs::properties::{PropertyField, PropertyFieldValue, PropertyGroup};

struct Flag {
    key: &'static str,
    label: &'static str,
    /// The system's own number for it, but for those it has elsewhere.
    bit: u64,
    kind: Kind,
}

#[derive(PartialEq)]
enum Kind {
    Editable,
    /// Editable, and while it's set the file refuses other changes.
    Lock,
    Shown,
}

const fn flag(key: &'static str, label: &'static str, bit: u32, kind: Kind) -> Flag {
    Flag {
        key,
        label,
        bit: bit as u64,
        kind,
    }
}

/// The bits of every flag that locks a file.
fn locks() -> u64 {
    os::FLAGS
        .iter()
        .filter(|f| f.kind == Kind::Lock)
        .fold(0, |bits, f| bits | f.bit)
}

pub(super) fn group(path: &StdPath, meta: &Metadata) -> Option<PropertyGroup> {
    let bits = os::bits(path, meta).ok()??;
    let settable = os::meaningful(meta) & os::supported(path);
    let fields = os::FLAGS
        .iter()
        .map(|flag| PropertyField {
            key: flag.key.to_string(),
            label: flag.label.to_string(),
            value: PropertyFieldValue::Flag {
                value: Some(bits & flag.bit != 0),
            },
            editable: flag.kind != Kind::Shown && settable & flag.bit != 0,
            write_only: false,
        })
        .collect();
    Some(PropertyGroup {
        tab: None,
        label: os::GROUP.to_string(),
        fields,
    })
}

/// Bits to force on and off.
#[derive(Clone, Copy, Default)]
pub(super) struct FlagChange {
    set: u64,
    clear: u64,
}

impl FlagChange {
    /// False if there is no such flag to change.
    pub(super) fn add(&mut self, key: &str, value: bool) -> bool {
        let Some(flag) = os::FLAGS
            .iter()
            .find(|f| f.key == key && f.kind != Kind::Shown)
        else {
            return false;
        };
        if value {
            self.set |= flag.bit;
        } else {
            self.clear |= flag.bit;
        }
        true
    }

    /// The locks this takes off.
    pub(super) fn unlock(self) -> Self {
        Self {
            set: 0,
            clear: self.clear & locks(),
        }
    }

    /// The locks this puts on.
    pub(super) fn lock(self) -> Self {
        Self {
            set: self.set & locks(),
            clear: 0,
        }
    }

    pub(super) fn without_locks(self) -> Self {
        Self {
            set: self.set & !locks(),
            clear: self.clear & !locks(),
        }
    }

    /// Changes `path`'s flags, except for those that mean nothing on such a
    /// file. Returns what undoes it.
    pub(super) fn apply(self, path: &StdPath) -> Result<Self, Error> {
        if self.set == 0 && self.clear == 0 {
            return Ok(self);
        }
        let meta = std::fs::symlink_metadata(path)?;
        let Some(bits) = os::bits(path, &meta)? else {
            return Ok(Self::default());
        };
        let wanted = (bits & !self.clear) | (self.set & os::meaningful(&meta));
        if wanted != bits {
            os::set(path, bits, wanted)?;
        }
        Ok(Self {
            set: bits & !wanted,
            clear: wanted & !bits,
        })
    }
}

/// Leaves nothing locked in `dir`, so a test's folder can be deleted.
#[cfg(test)]
pub(super) fn unlock_all(dir: &StdPath) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let unlock = FlagChange {
            set: 0,
            clear: locks(),
        };
        unlock.apply(&entry.unwrap().path()).unwrap();
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path as StdPath;

    use newt_common::Error;

    use super::{Flag, Kind::*, flag};

    // `linux/fs.h`; not in the libc crate.
    const FS_COMPR_FL: u32 = 0x0000_0004;
    const FS_SYNC_FL: u32 = 0x0000_0008;
    const FS_IMMUTABLE_FL: u32 = 0x0000_0010;
    const FS_APPEND_FL: u32 = 0x0000_0020;
    const FS_NODUMP_FL: u32 = 0x0000_0040;
    const FS_NOATIME_FL: u32 = 0x0000_0080;
    const FS_ENCRYPT_FL: u32 = 0x0000_0800;
    const FS_DIRSYNC_FL: u32 = 0x0001_0000;
    const FS_VERITY_FL: u32 = 0x0010_0000;
    const FS_NOCOW_FL: u32 = 0x0080_0000;
    const FS_CASEFOLD_FL: u32 = 0x4000_0000;

    // Declared with a `long`, though the kernel reads and writes an `int`.
    nix::ioctl_read!(get_flags, b'f', 1, libc::c_long);
    nix::ioctl_write_ptr!(set_flags, b'f', 2, libc::c_long);

    pub(super) const GROUP: &str = "Flags";
    pub(super) const FLAGS: &[Flag] = &[
        flag("linux.immutable", "Immutable", FS_IMMUTABLE_FL, Lock),
        flag("linux.append_only", "Append only", FS_APPEND_FL, Lock),
        flag("linux.no_dump", "No dump", FS_NODUMP_FL, Editable),
        flag("linux.no_atime", "No access time", FS_NOATIME_FL, Editable),
        flag("linux.compressed", "Compressed", FS_COMPR_FL, Editable),
        flag("linux.no_cow", "No copy-on-write", FS_NOCOW_FL, Editable),
        flag("linux.sync", "Synchronous", FS_SYNC_FL, Editable),
        flag(
            "linux.dirsync",
            "Synchronous entries",
            FS_DIRSYNC_FL,
            Editable,
        ),
        flag("linux.casefold", "Case-insensitive", FS_CASEFOLD_FL, Shown),
        flag("linux.encrypted", "Encrypted", FS_ENCRYPT_FL, Shown),
        flag("linux.verity", "Verity", FS_VERITY_FL, Shown),
    ];

    /// `None` for what isn't a file or a folder: a link has none, and a
    /// device would take the request for one of its own.
    fn open(path: &StdPath, meta: &Metadata) -> Result<Option<File>, Error> {
        if !meta.is_file() && !meta.is_dir() {
            return Ok(None);
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        Ok(Some(file))
    }

    pub(super) fn bits(path: &StdPath, meta: &Metadata) -> Result<Option<u64>, Error> {
        let Some(file) = open(path, meta)? else {
            return Ok(None);
        };
        let mut flags: libc::c_uint = 0;
        // SAFETY: the kernel writes an `int`, see above.
        unsafe { get_flags(file.as_raw_fd(), (&raw mut flags).cast()) }
            .map_err(std::io::Error::from)?;
        Ok(Some(flags.into()))
    }

    /// The flags that can be set on this kind of file.
    pub(super) fn meaningful(meta: &Metadata) -> u64 {
        let mut bits = !0;
        if !meta.is_dir() {
            bits &= !FS_DIRSYNC_FL;
            // Btrfs leaves a file with contents as it is, without an error.
            if meta.len() > 0 {
                bits &= !FS_NOCOW_FL;
            }
        }
        bits.into()
    }

    /// The flags the filesystem holding `path` has, and this process may
    /// set.
    pub(super) fn supported(path: &StdPath) -> u64 {
        // `linux/magic.h`
        const EXT4: i64 = 0xEF53;
        const XFS: i64 = 0x5846_5342;
        const BTRFS: i64 = 0x9123_683E;
        const F2FS: i64 = 0xF2F5_2010;

        let Ok(stat) = nix::sys::statfs::statfs(path) else {
            return 0;
        };
        // Its width and sign depend on the target.
        #[allow(clippy::unnecessary_cast)]
        let kind = stat.filesystem_type().0 as i64 & 0xFFFF_FFFF;
        let mut bits = FS_IMMUTABLE_FL | FS_APPEND_FL | FS_NODUMP_FL | FS_NOATIME_FL;
        bits |= match kind {
            EXT4 | F2FS => FS_SYNC_FL | FS_DIRSYNC_FL,
            XFS => FS_SYNC_FL,
            BTRFS => FS_SYNC_FL | FS_DIRSYNC_FL | FS_COMPR_FL | FS_NOCOW_FL,
            _ => 0,
        };
        if !may_lock() {
            bits &= !(FS_IMMUTABLE_FL | FS_APPEND_FL);
        }
        bits.into()
    }

    /// Whether this process has `CAP_LINUX_IMMUTABLE`.
    fn may_lock() -> bool {
        const CAP_LINUX_IMMUTABLE: u32 = 9;
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                let effective = status.lines().find_map(|l| l.strip_prefix("CapEff:"))?;
                u64::from_str_radix(effective.trim(), 16).ok()
            })
            .is_some_and(|effective| effective & (1 << CAP_LINUX_IMMUTABLE) != 0)
    }

    pub(super) fn set(path: &StdPath, _had: u64, wanted: u64) -> Result<(), Error> {
        let meta = std::fs::symlink_metadata(path)?;
        let Some(file) = open(path, &meta)? else {
            return Err(Error::not_supported());
        };
        let flags = wanted as libc::c_uint;
        // SAFETY: the kernel reads an `int`, see above.
        unsafe { set_flags(file.as_raw_fd(), (&raw const flags).cast()) }
            .map_err(std::io::Error::from)?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::os::darwin::fs::MetadataExt;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path as StdPath;

    use newt_common::Error;

    use super::{Flag, Kind::*, flag};

    // `sys/stat.h`; not in the libc crate.
    const SF_RESTRICTED: u32 = 0x0008_0000;
    const SF_NOUNLINK: u32 = 0x0010_0000;
    const SF_DATALESS: u32 = 0x4000_0000;

    /// Not one of `chflags`: Finder keeps it in an attribute.
    const HIDE_EXTENSION: u64 = 1 << 32;
    const FINDER_INFO: &str = "com.apple.FinderInfo";
    /// Of the Finder flags, at the attribute's bytes 8 and 9.
    const EXTENSION_HIDDEN: u8 = 0x10;

    pub(super) const GROUP: &str = "Flags";
    pub(super) const FLAGS: &[Flag] = &[
        flag("macos.locked", "Locked", libc::UF_IMMUTABLE, Lock),
        flag(
            "macos.hidden",
            "Hidden in Finder",
            libc::UF_HIDDEN,
            Editable,
        ),
        Flag {
            key: "macos.hide_extension",
            label: "Hide extension",
            bit: HIDE_EXTENSION,
            kind: Editable,
        },
        flag("macos.append_only", "Append only", libc::UF_APPEND, Lock),
        flag("macos.no_dump", "No dump", libc::UF_NODUMP, Editable),
        flag(
            "macos.system_locked",
            "Locked by the system",
            libc::SF_IMMUTABLE,
            Shown,
        ),
        flag(
            "macos.system_append_only",
            "Append only, by the system",
            libc::SF_APPEND,
            Shown,
        ),
        flag(
            "macos.restricted",
            "Protected by the system",
            SF_RESTRICTED,
            Shown,
        ),
        flag("macos.no_unlink", "Can't be deleted", SF_NOUNLINK, Shown),
        flag("macos.compressed", "Compressed", libc::UF_COMPRESSED, Shown),
        flag("macos.dataless", "Not downloaded", SF_DATALESS, Shown),
        flag("macos.archived", "Archived", libc::SF_ARCHIVED, Shown),
    ];

    /// Nothing where there is no attribute, or one of another length.
    fn finder_info(path: &StdPath) -> std::io::Result<[u8; 32]> {
        let info = xattr::get(path, FINDER_INFO)?;
        Ok(info
            .and_then(|info| info.try_into().ok())
            .unwrap_or_default())
    }

    pub(super) fn bits(path: &StdPath, meta: &std::fs::Metadata) -> Result<Option<u64>, Error> {
        let mut bits = u64::from(meta.st_flags());
        // A filesystem may have no attributes.
        if finder_info(path).is_ok_and(|info| info[9] & EXTENSION_HIDDEN != 0) {
            bits |= HIDE_EXTENSION;
        }
        Ok(Some(bits))
    }

    pub(super) fn meaningful(_meta: &std::fs::Metadata) -> u64 {
        !0
    }

    pub(super) fn supported(_path: &StdPath) -> u64 {
        !0
    }

    pub(super) fn set(path: &StdPath, had: u64, wanted: u64) -> Result<(), Error> {
        let changed = had ^ wanted;
        if changed & HIDE_EXTENSION != 0 {
            let mut info = finder_info(path)?;
            info[9] ^= EXTENSION_HIDDEN;
            // The system drops the attribute once it is all zeros.
            xattr::set(path, FINDER_INFO, &info)?;
        }
        if changed & !HIDE_EXTENSION == 0 {
            return Ok(());
        }
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|e| Error::custom(e.to_string()))?;
        // SAFETY: `path` is a C string.
        if unsafe { libc::lchflags(path.as_ptr(), wanted as u32) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(windows)]
mod os {
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path as StdPath;

    use newt_common::Error;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;
    use windows_sys::Win32::System::SystemServices::{
        FILE_FILE_COMPRESSION, FILE_SUPPORTS_ENCRYPTION,
    };

    use super::{Flag, Kind::*, flag};
    use crate::vfs::local_attributes::wide;

    pub(super) const GROUP: &str = "Attributes";
    pub(super) const FLAGS: &[Flag] = &[
        flag(
            "windows.read_only",
            "Read-only",
            FILE_ATTRIBUTE_READONLY,
            Lock,
        ),
        flag("windows.hidden", "Hidden", FILE_ATTRIBUTE_HIDDEN, Editable),
        flag("windows.system", "System", FILE_ATTRIBUTE_SYSTEM, Editable),
        flag(
            "windows.archive",
            "Archive",
            FILE_ATTRIBUTE_ARCHIVE,
            Editable,
        ),
        flag(
            "windows.not_indexed",
            "Not content indexed",
            FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            Editable,
        ),
        flag(
            "windows.temporary",
            "Temporary",
            FILE_ATTRIBUTE_TEMPORARY,
            Editable,
        ),
        flag(
            "windows.compressed",
            "Compressed",
            FILE_ATTRIBUTE_COMPRESSED,
            Editable,
        ),
        flag(
            "windows.encrypted",
            "Encrypted",
            FILE_ATTRIBUTE_ENCRYPTED,
            Editable,
        ),
        flag(
            "windows.sparse",
            "Sparse",
            FILE_ATTRIBUTE_SPARSE_FILE,
            Shown,
        ),
        flag("windows.offline", "Offline", FILE_ATTRIBUTE_OFFLINE, Shown),
        flag(
            "windows.reparse_point",
            "Reparse point",
            FILE_ATTRIBUTE_REPARSE_POINT,
            Shown,
        ),
        flag(
            "windows.pinned",
            "Always on this device",
            FILE_ATTRIBUTE_PINNED,
            Shown,
        ),
        flag(
            "windows.unpinned",
            "Online only",
            FILE_ATTRIBUTE_UNPINNED,
            Shown,
        ),
    ];

    /// Changed by rewriting the contents, not through `SetFileAttributesW`.
    const REWRITES: u32 = FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_ENCRYPTED;

    pub(super) fn bits(_path: &StdPath, meta: &std::fs::Metadata) -> Result<Option<u64>, Error> {
        Ok(Some(meta.file_attributes().into()))
    }

    /// The flags that can be set on this kind of file.
    pub(super) fn meaningful(meta: &std::fs::Metadata) -> u64 {
        let mut bits = !0u32;
        if meta.is_dir() {
            bits &= !FILE_ATTRIBUTE_TEMPORARY;
        }
        if meta.is_symlink() {
            bits &= !REWRITES;
        }
        bits.into()
    }

    /// The flags the volume holding `path` has.
    pub(super) fn supported(path: &StdPath) -> u64 {
        let mut features = 0;
        let known = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            // SAFETY: the handle is open, and null buffers are allowed.
            .is_ok_and(|file| unsafe {
                GetVolumeInformationByHandleW(
                    file.as_raw_handle() as _,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut features,
                    std::ptr::null_mut(),
                    0,
                ) != 0
            });
        let mut bits = !0u32;
        if !known || features & FILE_FILE_COMPRESSION == 0 {
            bits &= !FILE_ATTRIBUTE_COMPRESSED;
        }
        if !known || features & FILE_SUPPORTS_ENCRYPTION == 0 {
            bits &= !FILE_ATTRIBUTE_ENCRYPTED;
        }
        bits.into()
    }

    pub(super) fn set(path: &StdPath, had: u64, wanted: u64) -> Result<(), Error> {
        let (had, wanted) = (had as u32, wanted as u32);
        let changed = had ^ wanted;
        if changed & wanted & REWRITES == REWRITES {
            return Err(Error::custom(
                "a file can't be both compressed and encrypted",
            ));
        }
        let name = wide(path);
        if changed & !REWRITES != 0 {
            let attributes = match wanted & !REWRITES {
                0 => FILE_ATTRIBUTE_NORMAL,
                attributes => attributes,
            };
            // SAFETY: `name` is a null-terminated wide string.
            check(unsafe { SetFileAttributesW(name.as_ptr(), attributes) })?;
        }
        // Off before on: a file is one or the other.
        if changed & had & FILE_ATTRIBUTE_ENCRYPTED != 0 {
            // SAFETY: as above.
            check(unsafe { DecryptFileW(name.as_ptr(), 0) })?;
        }
        if changed & FILE_ATTRIBUTE_COMPRESSED != 0 {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)?;
            compress(&file, wanted & FILE_ATTRIBUTE_COMPRESSED != 0)?;
        }
        if changed & wanted & FILE_ATTRIBUTE_ENCRYPTED != 0 {
            // SAFETY: as above.
            check(unsafe { EncryptFileW(name.as_ptr()) })?;
        }
        Ok(())
    }

    fn compress(file: &File, on: bool) -> Result<(), Error> {
        let format: u16 = if on {
            COMPRESSION_FORMAT_DEFAULT
        } else {
            COMPRESSION_FORMAT_NONE
        };
        let mut returned = 0;
        // SAFETY: the handle is open for reading and writing, and the input
        // is the `u16` the call takes.
        check(unsafe {
            DeviceIoControl(
                file.as_raw_handle() as _,
                FSCTL_SET_COMPRESSION,
                (&raw const format).cast(),
                size_of::<u16>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        })
    }

    fn check(succeeded: windows_sys::core::BOOL) -> Result<(), Error> {
        if succeeded == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}
