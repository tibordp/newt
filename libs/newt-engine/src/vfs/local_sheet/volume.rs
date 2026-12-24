//! What else there is to know about a volume, at its root.

use std::fs::Metadata;
use std::path::Path;

use crate::vfs::properties::{PropertyFieldValue, RowValue};

pub(super) fn read(path: &Path, meta: &Metadata) -> Option<PropertyFieldValue> {
    if !meta.is_dir() {
        return None;
    }
    let facts = os::facts(path)?.into_iter();
    Some(super::shown(
        facts.map(|(label, value)| (label.to_string(), value)),
    ))
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use crate::vfs::volume::{containing_mount, udev_name};

    pub(super) fn facts(path: &Path) -> Option<Vec<(&'static str, RowValue)>> {
        let mount = containing_mount(path).filter(|m| Path::new(&m.mount_point) == path)?;
        let mut facts = Vec::new();
        if mount.source.starts_with("/dev/") {
            facts.push(("Device", mount.source.clone().into()));
        }
        facts.push(("Mount options", mount.options.into()));
        facts.extend(udev_name("by-uuid", &mount.source).map(|uuid| ("UUID", uuid.into())));
        // Some allocate them as they go, and report none.
        if let Ok(stat) = nix::sys::statvfs::statvfs(path)
            && stat.files() > 0
        {
            facts.push(("Inodes", RowValue::Count(stat.files() as u64)));
            facts.push(("Free inodes", RowValue::Count(stat.files_free() as u64)));
        }
        Some(facts)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::*;

    use super::*;
    use crate::vfs::local_sheet::url::Url;

    pub(super) fn facts(path: &Path) -> Option<Vec<(&'static str, RowValue)>> {
        let mount_point = crate::vfs::volume::probe_native(path)?.mount_point?;
        if newt_common::path::PathBuf::from_native(path).as_wire_str() != mount_point {
            return None;
        }
        autoreleasepool(|_| {
            let url = Url::new(path)?;
            // SAFETY: the keys are constants of the framework.
            let (uuid, flags) = unsafe {
                (
                    url.text(NSURLVolumeUUIDStringKey),
                    [
                        ("Internal", url.flag(NSURLVolumeIsInternalKey)),
                        ("Read-only", url.flag(NSURLVolumeIsReadOnlyKey)),
                        ("Encrypted", url.flag(NSURLVolumeIsEncryptedKey)),
                        ("Journaled", url.flag(NSURLVolumeIsJournalingKey)),
                        (
                            "Case-sensitive",
                            url.flag(NSURLVolumeSupportsCaseSensitiveNamesKey),
                        ),
                    ],
                )
            };
            let flags = flags.map(|(label, flag)| {
                let text = flag.map(|flag| if flag { "Yes" } else { "No" }.to_string());
                (label, text)
            });
            let facts = [("UUID", uuid)].into_iter().chain(flags);
            Some(
                facts
                    .filter_map(|(label, text)| Some((label, text?.into())))
                    .collect(),
            )
        })
    }
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceW, GetVolumeInformationW};
    use windows_sys::Win32::System::SystemServices::*;

    use super::*;
    use crate::vfs::local_attributes::wide;

    const FEATURES: [(u32, &str); 9] = [
        (FILE_FILE_COMPRESSION, "compression"),
        (FILE_SUPPORTS_ENCRYPTION, "encryption"),
        (FILE_NAMED_STREAMS, "streams"),
        (FILE_PERSISTENT_ACLS, "access control"),
        (FILE_SUPPORTS_HARD_LINKS, "hard links"),
        (FILE_SUPPORTS_REPARSE_POINTS, "reparse points"),
        (FILE_SUPPORTS_SPARSE_FILES, "sparse files"),
        (FILE_SUPPORTS_BLOCK_REFCOUNTING, "block cloning"),
        (FILE_VOLUME_QUOTAS, "quotas"),
    ];

    pub(super) fn facts(path: &Path) -> Option<Vec<(&'static str, RowValue)>> {
        // `C:\` and `\\server\share\` have no parent.
        if path.parent().is_some() {
            return None;
        }
        let root = wide(path);
        let mut facts = Vec::new();
        let (mut serial, mut features) = (0, 0);
        // SAFETY: `root` is null-terminated, and null buffers are allowed.
        let known = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                &mut features,
                std::ptr::null_mut(),
                0,
            ) != 0
        };
        if known {
            let serial = format!("{:04X}-{:04X}", serial >> 16, serial & 0xFFFF);
            facts.push(("Serial number", serial.into()));
        }
        let (mut sectors, mut bytes, mut free, mut total) = (0, 0, 0, 0);
        // SAFETY: `root` is null-terminated.
        let sized = unsafe {
            GetDiskFreeSpaceW(
                root.as_ptr(),
                &mut sectors,
                &mut bytes,
                &mut free,
                &mut total,
            ) != 0
        };
        if sized {
            let cluster = u64::from(sectors) * u64::from(bytes);
            facts.push(("Cluster size", RowValue::Size(cluster)));
        }
        if known {
            let yes_no = |bit| if features & bit != 0 { "Yes" } else { "No" };
            let read_only = yes_no(FILE_READ_ONLY_VOLUME).to_string();
            facts.push(("Read-only", read_only.into()));
            let names: Vec<_> = FEATURES
                .iter()
                .filter(|(bit, _)| features & bit != 0)
                .map(|(_, name)| *name)
                .collect();
            if !names.is_empty() {
                facts.push(("Supports", names.join(", ").into()));
            }
        }
        Some(facts)
    }
}
