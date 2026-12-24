//! What a reparse point is, from its tag.

use std::fs::{Metadata, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use newt_common::Error;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileAttributeTagInfo,
    GetFileInformationByHandleEx,
};

use crate::vfs::properties::PropertyFieldValue;

pub(super) fn read(path: &Path, meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(None);
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // SAFETY: the handle is open, and the buffer is the struct the class
    // asks for.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(Some(PropertyFieldValue::Text {
        value: Some(describe(info.ReparseTag)),
    }))
}

/// The tags of `ntifs.h` a user may meet.
fn describe(tag: u32) -> String {
    let name = match tag {
        0xA000_000C => "Symbolic link",
        0xA000_0003 => "Junction or mounted volume",
        0x8000_001B => "App execution alias",
        0x8000_0017 => "Compressed by the system (WOF)",
        0x8000_0013 => "Deduplicated",
        0xA000_001D => "WSL symbolic link",
        0x8000_0023 => "Unix socket",
        // The provider numbers its own in bits 12 to 15.
        _ if tag & 0xFFFF_0FFF == 0x9000_001A => "Cloud file",
        _ => return format!("0x{tag:08X}"),
    };
    format!("{name} (0x{tag:08X})")
}
