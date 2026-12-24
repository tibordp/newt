//! The flags a local file has beyond its mode: macOS's `chflags`, Windows's
//! attributes. They make up `LocalVfs`'s property sheet.

use std::path::Path as StdPath;

use newt_common::Error;
use newt_common::path::Path;

use super::LocalVfs;
use super::properties::{
    PropertyChange, PropertyField, PropertyFieldValue, PropertyGroup, PropertyPatch, PropertySheet,
    PropertyValuePatch, apply_fixed_part,
};

struct Flag {
    key: &'static str,
    label: &'static str,
    bit: u32,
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

pub(super) fn sheet(path: &StdPath) -> Result<PropertySheet, Error> {
    let meta = std::fs::symlink_metadata(path)?;
    let bits = os::bits(&meta);
    let settable = os::meaningful(&meta) & os::supported(path);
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
    Ok(PropertySheet {
        groups: vec![PropertyGroup {
            label: os::GROUP.to_string(),
            fields,
        }],
        ..Default::default()
    })
}

/// Bits to force on and off.
#[derive(Clone, Copy, Default)]
struct FlagChange {
    set: u32,
    clear: u32,
}

impl FlagChange {
    fn of(patch: &PropertyPatch) -> Result<Self, Error> {
        let mut change = Self::default();
        for op in &patch.ops {
            let flag = os::FLAGS
                .iter()
                .find(|f| f.key == op.key && f.kind != Kind::Shown);
            match (flag, &op.op) {
                (Some(flag), PropertyValuePatch::SetFlag { value: true }) => change.set |= flag.bit,
                (Some(flag), PropertyValuePatch::SetFlag { value: false }) => {
                    change.clear |= flag.bit
                }
                _ => {
                    return Err(Error::custom(format!(
                        "unknown property patch target: {}",
                        op.key
                    )));
                }
            }
        }
        Ok(change)
    }

    /// Changes `path`'s flags, except for those that mean nothing on such a
    /// file. Returns the ones it had.
    fn apply(self, path: &StdPath) -> Result<u32, Error> {
        let meta = std::fs::symlink_metadata(path)?;
        let bits = os::bits(&meta);
        let wanted = (bits & !self.clear) | (self.set & os::meaningful(&meta));
        if wanted != bits {
            os::set(path, bits, wanted)?;
        }
        Ok(bits)
    }
}

async fn change_flags(path: &StdPath, change: FlagChange) -> Result<u32, Error> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || change.apply(&path)).await?
}

/// `Vfs::apply_properties` for `LocalVfs`: locks come off first and go on
/// last, so one Apply can unlock a file and change it, or change it and
/// lock it. If anything fails, the locks taken off are put back.
pub(super) async fn apply(
    vfs: &LocalVfs,
    path: &Path,
    change: &PropertyChange,
) -> Result<(), Error> {
    if change.sheet.is_empty() {
        return apply_fixed_part(vfs, path, change).await;
    }
    let flags = FlagChange::of(&change.sheet)?;
    let locks = locks();
    let native = path.to_native();

    let had = change_flags(
        &native,
        FlagChange {
            set: 0,
            clear: flags.clear & locks,
        },
    )
    .await?;

    let result = async {
        change_flags(
            &native,
            FlagChange {
                set: flags.set & !locks,
                clear: flags.clear & !locks,
            },
        )
        .await?;
        apply_fixed_part(vfs, path, change).await?;
        change_flags(
            &native,
            FlagChange {
                set: flags.set & locks,
                clear: 0,
            },
        )
        .await
    }
    .await;

    if let Err(e) = result {
        let relock = FlagChange {
            set: had & flags.clear & locks,
            clear: 0,
        };
        if let Err(e) = change_flags(&native, relock).await {
            log::warn!("couldn't lock {} again: {}", path, e);
        }
        return Err(e);
    }
    Ok(())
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

    use super::super::local_attributes::wide;
    use super::{Flag, Kind::*, flag};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::{PropertyPatchOp, UserGroup, Vfs};
    use newt_common::path::PathBuf;

    #[cfg(target_os = "macos")]
    const LOCK: &str = "macos.locked";
    #[cfg(windows)]
    const LOCK: &str = "windows.read_only";
    #[cfg(target_os = "macos")]
    const HIDDEN: &str = "macos.hidden";
    #[cfg(windows)]
    const HIDDEN: &str = "windows.hidden";

    struct Fixture {
        dir: tempfile::TempDir,
        path: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let native = dir.path().join("file");
            std::fs::write(&native, b"x").unwrap();
            Self {
                path: PathBuf::from_native(&native),
                dir,
            }
        }

        async fn apply(&self, change: PropertyChange) -> Result<(), Error> {
            LocalVfs::new().apply_properties(&self.path, &change).await
        }

        async fn flag(&self, key: &str) -> bool {
            let sheet = LocalVfs::new()
                .get_property_sheet(&self.path)
                .await
                .unwrap();
            let field = sheet.groups[0]
                .fields
                .iter()
                .find(|f| f.key == key)
                .unwrap();
            assert!(field.editable);
            match field.value {
                PropertyFieldValue::Flag { value } => value.unwrap(),
                _ => panic!("not a flag"),
            }
        }

        async fn modified(&self) -> Option<i64> {
            let vfs = LocalVfs::new();
            vfs.file_info(&self.path, false).await.unwrap().modified
        }
    }

    // A locked file would outlive its folder.
    impl Drop for Fixture {
        fn drop(&mut self) {
            for entry in std::fs::read_dir(self.dir.path()).unwrap() {
                let unlock = FlagChange {
                    set: 0,
                    clear: locks(),
                };
                unlock.apply(&entry.unwrap().path()).unwrap();
            }
        }
    }

    fn flags(ops: &[(&str, bool)]) -> PropertyChange {
        PropertyChange {
            sheet: PropertyPatch {
                ops: ops
                    .iter()
                    .map(|(key, value)| PropertyPatchOp {
                        key: key.to_string(),
                        op: PropertyValuePatch::SetFlag { value: *value },
                    })
                    .collect(),
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_flag_is_set_and_the_others_stay() {
        let file = Fixture::new();
        file.apply(flags(&[(HIDDEN, true)])).await.unwrap();
        assert_eq!(
            (file.flag(HIDDEN).await, file.flag(LOCK).await),
            (true, false)
        );
        file.apply(flags(&[(LOCK, true)])).await.unwrap();
        assert_eq!(
            (file.flag(HIDDEN).await, file.flag(LOCK).await),
            (true, true)
        );
        file.apply(flags(&[(HIDDEN, false), (LOCK, false)]))
            .await
            .unwrap();
        assert_eq!(
            (file.flag(HIDDEN).await, file.flag(LOCK).await),
            (false, false)
        );
    }

    #[tokio::test]
    async fn one_change_unlocks_and_edits_and_one_edits_and_locks() {
        let file = Fixture::new();
        let at = |modified, locked| PropertyChange {
            modified: Some(modified),
            ..flags(&[(LOCK, locked)])
        };
        file.apply(at(1_000, true)).await.unwrap();
        assert_eq!(
            (file.modified().await, file.flag(LOCK).await),
            (Some(1_000), true)
        );
        file.apply(at(2_000, false)).await.unwrap();
        assert_eq!(
            (file.modified().await, file.flag(LOCK).await),
            (Some(2_000), false)
        );
    }

    #[tokio::test]
    async fn a_failed_change_leaves_the_file_locked() {
        let file = Fixture::new();
        file.apply(flags(&[(LOCK, true)])).await.unwrap();
        file.apply(PropertyChange {
            owner: Some(UserGroup::Name("no-such-account".into())),
            ..flags(&[(LOCK, false)])
        })
        .await
        .unwrap_err();
        assert!(file.flag(LOCK).await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_links_flags_are_its_own() {
        let file = Fixture::new();
        let link = file.dir.path().join("link");
        std::os::unix::fs::symlink(file.path.to_native(), &link).unwrap();
        let vfs = LocalVfs::new();
        vfs.apply_properties(&PathBuf::from_native(&link), &flags(&[(LOCK, true)]))
            .await
            .unwrap();
        assert!(!file.flag(LOCK).await);
        assert_ne!(
            os::bits(&std::fs::symlink_metadata(&link).unwrap()) & locks(),
            0
        );
    }

    #[tokio::test]
    async fn a_selection_folds() {
        let file = Fixture::new();
        let other = PathBuf::from_native(&file.dir.path().join("other"));
        std::fs::write(other.to_native(), b"y").unwrap();
        file.apply(flags(&[(HIDDEN, true)])).await.unwrap();
        let vfs = LocalVfs::new();
        let sheet = vfs
            .fold_property_sheets(&[file.path.clone(), other])
            .await
            .unwrap();
        let value = |key: &str| {
            let fields = &sheet.groups[0].fields;
            fields.iter().find(|f| f.key == key).unwrap().value.clone()
        };
        assert_eq!(value(HIDDEN), PropertyFieldValue::Flag { value: None });
        assert_eq!(value(LOCK), PropertyFieldValue::Flag { value: Some(false) });
    }
}
