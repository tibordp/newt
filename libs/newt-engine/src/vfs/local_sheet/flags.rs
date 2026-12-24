//! The flags a file has beyond its mode: macOS's `chflags`, Windows's
//! attributes.

use std::fs::Metadata;
use std::path::Path as StdPath;

use newt_common::Error;

use crate::vfs::properties::{PropertyField, PropertyFieldValue, PropertyGroup};

#[cfg_attr(target_os = "linux", allow(dead_code, reason = "no flags there"))]
struct Flag {
    key: &'static str,
    label: &'static str,
    bit: u32,
    kind: Kind,
}

#[derive(PartialEq)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "no flags there"))]
enum Kind {
    Editable,
    /// Editable, and while it's set the file refuses other changes.
    Lock,
    Shown,
}

#[cfg(any(target_os = "macos", windows))]
const fn flag(key: &'static str, label: &'static str, bit: u32, kind: Kind) -> Flag {
    Flag {
        key,
        label,
        bit,
        kind,
    }
}

/// The bits of every flag that locks a file.
fn locks() -> u32 {
    os::FLAGS
        .iter()
        .filter(|f| f.kind == Kind::Lock)
        .fold(0, |bits, f| bits | f.bit)
}

pub(super) fn group(path: &StdPath, meta: &Metadata) -> Option<PropertyGroup> {
    if os::FLAGS.is_empty() {
        return None;
    }
    let bits = os::bits(meta);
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
    set: u32,
    clear: u32,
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
        let bits = os::bits(&meta);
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
    use super::*;

    pub(super) const GROUP: &str = "Flags";
    pub(super) const FLAGS: &[Flag] = &[];

    pub(super) fn bits(_meta: &Metadata) -> u32 {
        0
    }

    pub(super) fn meaningful(_meta: &Metadata) -> u32 {
        0
    }

    pub(super) fn supported(_path: &StdPath) -> u32 {
        0
    }

    pub(super) fn set(_path: &StdPath, _had: u32, _wanted: u32) -> Result<(), Error> {
        Err(Error::not_supported())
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

    pub(super) const GROUP: &str = "Flags";
    pub(super) const FLAGS: &[Flag] = &[
        flag("macos.locked", "Locked", libc::UF_IMMUTABLE, Lock),
        flag(
            "macos.hidden",
            "Hidden in Finder",
            libc::UF_HIDDEN,
            Editable,
        ),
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

    pub(super) fn bits(meta: &std::fs::Metadata) -> u32 {
        meta.st_flags()
    }

    pub(super) fn meaningful(_meta: &std::fs::Metadata) -> u32 {
        !0
    }

    pub(super) fn supported(_path: &StdPath) -> u32 {
        !0
    }

    pub(super) fn set(path: &StdPath, _had: u32, wanted: u32) -> Result<(), Error> {
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|e| Error::custom(e.to_string()))?;
        // SAFETY: `path` is a C string.
        if unsafe { libc::lchflags(path.as_ptr(), wanted) } != 0 {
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

    pub(super) fn bits(meta: &std::fs::Metadata) -> u32 {
        meta.file_attributes()
    }

    /// The flags that can be set on this kind of file.
    pub(super) fn meaningful(meta: &std::fs::Metadata) -> u32 {
        let mut bits = !0;
        if meta.is_dir() {
            bits &= !FILE_ATTRIBUTE_TEMPORARY;
        }
        if meta.is_symlink() {
            bits &= !REWRITES;
        }
        bits
    }

    /// The flags the volume holding `path` has.
    pub(super) fn supported(path: &StdPath) -> u32 {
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
        let mut bits = !0;
        if !known || features & FILE_FILE_COMPRESSION == 0 {
            bits &= !FILE_ATTRIBUTE_COMPRESSED;
        }
        if !known || features & FILE_SUPPORTS_ENCRYPTION == 0 {
            bits &= !FILE_ATTRIBUTE_ENCRYPTED;
        }
        bits
    }

    pub(super) fn set(path: &StdPath, had: u32, wanted: u32) -> Result<(), Error> {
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
