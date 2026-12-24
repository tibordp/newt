//! What else there is to know about a file, for reading only.

use std::fs::Metadata;
use std::path::Path;

use newt_common::Error;

use crate::vfs::properties::{PropertyFieldValue, RowValue};

pub(super) fn read(path: &Path, meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    let mut facts = os::facts(path, meta);
    #[cfg(unix)]
    facts.extend(device(meta));
    let facts = facts
        .into_iter()
        .map(|(label, value)| (label.to_string(), value));
    Ok(Some(super::shown(facts)))
}

/// The numbers a device file stands for.
#[cfg(unix)]
fn device(meta: &Metadata) -> Option<(&'static str, RowValue)> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let kind = meta.file_type();
    if !kind.is_block_device() && !kind.is_char_device() {
        return None;
    }
    let device = meta.rdev() as libc::dev_t;
    let numbers = format!("{}, {}", libc::major(device), libc::minor(device));
    Some(("Device numbers", numbers.into()))
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;

    pub(super) fn facts(_path: &Path, _meta: &Metadata) -> Vec<(&'static str, RowValue)> {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod os {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSURLAddedToDirectoryDateKey, NSURLLocalizedTypeDescriptionKey};

    use super::*;
    use crate::vfs::local_sheet::url::Url;

    pub(super) fn facts(path: &Path, meta: &Metadata) -> Vec<(&'static str, RowValue)> {
        let kind = meta.file_type();
        if !kind.is_file() && !kind.is_dir() && !kind.is_symlink() {
            // To the system they are all an "item".
            return Vec::new();
        }
        autoreleasepool(|_| {
            let Some(url) = Url::new(path) else {
                return Vec::new();
            };
            // SAFETY: the keys are constants of the framework.
            let (kind, added) = unsafe {
                (
                    url.text(NSURLLocalizedTypeDescriptionKey),
                    url.time(NSURLAddedToDirectoryDateKey),
                )
            };
            let kind = kind.map(|kind| ("Kind", kind.into()));
            let added = added.map(|added| ("Date added", RowValue::Time(added)));
            kind.into_iter().chain(added).collect()
        })
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::OsString;
    use std::fs::OpenOptions;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, PathBuf};

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Security::GetSecurityDescriptorOwner;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };

    use super::*;
    use crate::vfs::attributes::{Attribute, AttributeKind};
    use crate::vfs::local_attributes::{self, wide};
    use crate::vfs::local_sheet::acl;

    pub(super) fn facts(path: &Path, meta: &Metadata) -> Vec<(&'static str, RowValue)> {
        let mut facts = Vec::new();
        let mut add = |label, text: Option<String>| {
            facts.extend(text.map(|text| (label, RowValue::Text(text))));
        };
        add("Kind", kind(path, meta));
        add("Owner", owner(path));
        add("Short name", short_name(path));
        add("File ID", file_id(path));
        // One that is alone is the path the dialog is about.
        let links = hard_links(path);
        if links.len() > 1 {
            for link in links {
                add("Hard link", Some(link));
            }
        }
        facts
    }

    fn text(buffer: &[u16]) -> Option<String> {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        (end > 0).then(|| String::from_utf16_lossy(&buffer[..end]))
    }

    /// As Explorer has it, going by the name alone.
    fn kind(path: &Path, meta: &Metadata) -> Option<String> {
        let name = wide(Path::new(path.file_name()?));
        let mut info = SHFILEINFOW::default();
        // SAFETY: `name` is null-terminated, and `info` as large as said.
        let found = unsafe {
            SHGetFileInfoW(
                name.as_ptr(),
                meta.file_attributes(),
                &mut info,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
            )
        };
        // The struct is packed on some targets: a copy, not a reference.
        let kind = info.szTypeName;
        if found == 0 { None } else { text(&kind) }
    }

    fn owner(path: &Path) -> Option<String> {
        let kind = AttributeKind::Owner { by_name: false };
        let Ok(Some(Attribute::NativeOwner { data, .. })) = local_attributes::read(path, kind)
        else {
            return None;
        };
        let mut sid = std::ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: `data` is a security descriptor the system wrote, and
        // outlives the pointer into it.
        unsafe {
            if GetSecurityDescriptorOwner(data.as_ptr() as _, &mut sid, &mut defaulted) == 0
                || sid.is_null()
            {
                return None;
            }
            let text = acl::sid_text(sid);
            Some(match acl::account_name(sid) {
                Some(name) => format!("{name} ({text})"),
                None => text,
            })
        }
    }

    /// The 8.3 name, where the file has another.
    fn short_name(path: &Path) -> Option<String> {
        let name = wide(path);
        let mut buffer = vec![0u16; 32 * 1024];
        // SAFETY: `name` is null-terminated, and `buffer` as long as said.
        let len = unsafe {
            GetShortPathNameW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) as usize
        };
        if len == 0 || len > buffer.len() {
            return None;
        }
        let short = PathBuf::from(OsString::from_wide(&buffer[..len]));
        let short = short.file_name()?;
        (short != path.file_name()?).then(|| short.to_string_lossy().into_owned())
    }

    fn file_id(path: &Path) -> Option<String> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let mut info = FILE_ID_INFO::default();
        // SAFETY: the handle is open, and the buffer is the struct the class
        // asks for.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileIdInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        (ok != 0).then(|| format!("0x{:032X}", u128::from_le_bytes(info.FileId.Identifier)))
    }

    /// Every path of the file on its volume.
    fn hard_links(path: &Path) -> Vec<String> {
        let Some(Component::Prefix(volume)) = path.components().next() else {
            return Vec::new();
        };
        let volume = Path::new(volume.as_os_str()).to_string_lossy().into_owned();
        let volume = volume.trim_start_matches(r"\\?\");
        let name = wide(path);
        let mut links = Vec::new();
        let mut buffer = vec![0u16; 32 * 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: `name` is null-terminated, `buffer` as long as `len` says
        // before each call, and the handle closed once.
        unsafe {
            let find = FindFirstFileNameW(name.as_ptr(), 0, &mut len, buffer.as_mut_ptr());
            if find == INVALID_HANDLE_VALUE {
                return links;
            }
            loop {
                links.extend(text(&buffer).map(|link| format!("{volume}{link}")));
                len = buffer.len() as u32;
                if FindNextFileNameW(find, &mut len, buffer.as_mut_ptr()) == 0 {
                    break;
                }
            }
            FindClose(find);
        }
        links
    }
}
