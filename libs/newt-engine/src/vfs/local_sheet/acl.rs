//! Access control lists, for reading only.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::Path;

use newt_common::Error;

use crate::vfs::properties::{PropertyFieldValue, PropertyRow};

struct Entry {
    who: String,
    rights: String,
}

pub(super) fn read(path: &Path, meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    let rows = os::entries(path, meta)?
        .into_iter()
        .map(|entry| {
            // One account can have several entries.
            let nth = seen.entry(entry.who.clone()).or_default();
            *nth += 1;
            PropertyRow {
                key: format!("{} {}", entry.who, nth),
                label: entry.who,
                value: Some(entry.rights.into()),
                editable: false,
                removable: false,
            }
        })
        .collect();
    Ok(Some(PropertyFieldValue::List { rows, add: None }))
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    pub(super) fn entries(path: &Path, _meta: &Metadata) -> Result<Vec<Entry>, Error> {
        let text = crate::vfs::local_attributes::acl_text(path)?;
        Ok(text.lines().filter_map(entry).collect())
    }

    /// `group:<uuid>:everyone:12:deny,inherited:delete,append`. The first
    /// line is a header, without the colons.
    fn entry(line: &str) -> Option<Entry> {
        let mut parts = line.split(':');
        let (kind, uuid, name) = (parts.next()?, parts.next()?, parts.next()?);
        let _id = parts.next()?;
        let mut flags = parts.next()?.split(',');
        let verb = match flags.next()? {
            "allow" => "Allow",
            "deny" => "Deny",
            other => other,
        };
        let rights = parts.next().unwrap_or_default().replace(',', ", ");
        let inherited = flags.any(|f| f == "inherited");
        Some(Entry {
            who: format!("{} ({kind})", if name.is_empty() { uuid } else { name }),
            rights: format!(
                "{verb}: {rights}{}",
                if inherited { " (inherited)" } else { "" }
            ),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::entry;

        #[test]
        fn entries_read_as_text() {
            let read = |line| entry(line).map(|e| (e.who, e.rights));
            assert_eq!(read("!#acl 1"), None);
            assert_eq!(
                read("group:ABCDEFAB-CDEF-ABCD-EFAB-CDEF0000000C:everyone:12:deny:delete"),
                Some(("everyone (group)".into(), "Deny: delete".into()))
            );
            assert_eq!(
                read("user:UUID:::allow,inherited,file_inherit:read,write"),
                Some((
                    "UUID (user)".into(),
                    "Allow: read, write (inherited)".into()
                ))
            );
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;

    pub(super) fn entries(path: &Path, meta: &Metadata) -> Result<Vec<Entry>, Error> {
        let mut entries = Vec::new();
        // A link has none, and the kernel would answer for its target.
        if meta.is_symlink() {
            return Ok(entries);
        }
        for (name, prefix) in [
            ("system.posix_acl_access", ""),
            ("system.posix_acl_default", "Default: "),
        ] {
            if let Some(value) = xattr::get(path, name)? {
                entries.extend(super::posix_entries(&value, prefix, &user, &group));
            }
        }
        Ok(entries)
    }

    fn user(id: u32) -> Option<String> {
        let user = nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(id));
        Some(user.ok()??.name)
    }

    fn group(id: u32) -> Option<String> {
        let group = nix::unistd::Group::from_gid(nix::unistd::Gid::from_raw(id));
        Some(group.ok()??.name)
    }
}

/// The entries of a `system.posix_acl_*` attribute: a version, then for
/// each a tag, its permissions and an account's number.
#[cfg(any(target_os = "linux", test))]
fn posix_entries(
    value: &[u8],
    prefix: &str,
    user: &dyn Fn(u32) -> Option<String>,
    group: &dyn Fn(u32) -> Option<String>,
) -> Vec<Entry> {
    let (entries, _) = value.get(4..).unwrap_or_default().as_chunks::<8>();
    entries
        .iter()
        .map(|e| {
            let tag = u16::from_le_bytes([e[0], e[1]]);
            let perm = u16::from_le_bytes([e[2], e[3]]);
            let id = u32::from_le_bytes([e[4], e[5], e[6], e[7]]);
            let who = match tag {
                0x01 => "Owner".to_string(),
                0x02 => format!("{} (user)", user(id).unwrap_or_else(|| id.to_string())),
                0x04 => "Group".to_string(),
                0x08 => format!("{} (group)", group(id).unwrap_or_else(|| id.to_string())),
                0x10 => "Mask".to_string(),
                0x20 => "Other".to_string(),
                _ => format!("0x{tag:02x}"),
            };
            let rights: String = [(4, 'r'), (2, 'w'), (1, 'x')]
                .map(|(bit, c)| if perm & bit != 0 { c } else { '-' })
                .into_iter()
                .collect();
            Entry {
                who: format!("{prefix}{who}"),
                rights,
            }
        })
        .collect()
}

#[cfg(windows)]
mod os {
    use super::*;
    use crate::vfs::attributes::{Attribute, AttributeKind};
    use crate::vfs::local_attributes;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, GetAce, GetSecurityDescriptorDacl, LookupAccountSidW,
        PSID,
    };

    const ALLOWED: u8 = 0;
    const DENIED: u8 = 1;
    const INHERITED: u8 = 0x10;

    pub(super) fn entries(path: &Path, meta: &Metadata) -> Result<Vec<Entry>, Error> {
        if meta.is_symlink() {
            return Ok(Vec::new());
        }
        let Some(Attribute::AccessControl { data, .. }) =
            local_attributes::read(path, AttributeKind::AccessControl)?
        else {
            return Ok(Vec::new());
        };
        let mut present = 0;
        let mut defaulted = 0;
        let mut acl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `data` is a security descriptor the system wrote, and
        // outlives the pointers into it below.
        unsafe {
            if GetSecurityDescriptorDacl(data.as_ptr() as _, &mut present, &mut acl, &mut defaulted)
                == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            if present == 0 || acl.is_null() {
                return Ok(vec![Entry {
                    who: "Everyone".to_string(),
                    rights: "Allow: Full control (no list)".to_string(),
                }]);
            }
            let mut entries = Vec::new();
            for i in 0..u32::from((*acl).AceCount) {
                let mut ace = std::ptr::null_mut();
                if GetAce(acl, i, &mut ace) == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                let header = *ace.cast::<ACE_HEADER>();
                let verb = match header.AceType {
                    ALLOWED => "Allow",
                    DENIED => "Deny",
                    // Files have no others in practice.
                    _ => continue,
                };
                // Both kinds are laid out alike.
                let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                let inherited = header.AceFlags & INHERITED != 0;
                entries.push(Entry {
                    who: account((&raw mut (*ace).SidStart).cast()),
                    rights: format!(
                        "{verb}: {}{}",
                        super::windows_rights((*ace).Mask),
                        if inherited { " (inherited)" } else { "" }
                    ),
                });
            }
            Ok(entries)
        }
    }

    /// `DOMAIN\name`, or the SID where nobody knows its name.
    ///
    /// # Safety
    /// `sid` points to a valid SID.
    unsafe fn account(sid: PSID) -> String {
        let mut name = [0u16; 256];
        let mut domain = [0u16; 256];
        let mut name_len = name.len() as u32;
        let mut domain_len = domain.len() as u32;
        let mut kind = 0;
        // SAFETY: the buffers are as long as said.
        let found = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                sid,
                name.as_mut_ptr(),
                &mut name_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut kind,
            )
        };
        if found != 0 {
            let name = String::from_utf16_lossy(&name[..name_len as usize]);
            let domain = String::from_utf16_lossy(&domain[..domain_len as usize]);
            return if domain.is_empty() {
                name
            } else {
                format!("{domain}\\{name}")
            };
        }
        let mut text = std::ptr::null_mut();
        // SAFETY: on success `text` is a NUL-terminated string to be freed.
        unsafe {
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return "Unknown account".to_string();
            }
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            sid
        }
    }
}

/// An access mask by the names Explorer has for its usual values.
#[cfg(any(windows, test))]
fn windows_rights(mask: u32) -> String {
    const FULL: u32 = 0x001F_01FF;
    const MODIFY: u32 = 0x0013_01BF;
    const READ_EXECUTE: u32 = 0x0012_00A9;
    const READ: u32 = 0x0012_0089;
    const WRITE: u32 = 0x0010_0116;
    // Granted or not by itself, for waiting on a handle.
    const SYNCHRONIZE: u32 = 0x0010_0000;

    let has = |rights: u32| mask & rights | SYNCHRONIZE == rights | SYNCHRONIZE;
    let full = [
        (FULL, "Full control"),
        (MODIFY, "Modify"),
        (READ_EXECUTE | WRITE, "Read & execute, Write"),
        (READ_EXECUTE, "Read & execute"),
        (READ | WRITE, "Read, Write"),
        (READ, "Read"),
        (WRITE, "Write"),
    ];
    match full.iter().find(|(rights, _)| has(*rights)) {
        Some((rights, name)) if mask & !(rights | SYNCHRONIZE) == 0 => name.to_string(),
        Some((_, name)) => format!("{name}, Special (0x{mask:08X})"),
        // For what is inside: the generic rights are not yet a file's.
        None if mask == 0x1000_0000 => "Full control".to_string(),
        None if mask == 0xA000_0000 => "Read & execute".to_string(),
        None if mask == 0xE001_0000 => "Modify".to_string(),
        None => format!("Special (0x{mask:08X})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_entries_name_their_accounts() {
        let mut value = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [
            (0x01u16, 6u16, !0u32),
            (0x02, 4, 1000),
            (0x08, 5, 7),
            (0x10, 7, !0),
            (0x20, 0, !0),
        ] {
            value.extend(tag.to_le_bytes());
            value.extend(perm.to_le_bytes());
            value.extend(id.to_le_bytes());
        }
        let user = |id| (id == 1000).then(|| "ana".to_string());
        let entries: Vec<_> = posix_entries(&value, "", &user, &|_| None)
            .into_iter()
            .map(|e| format!("{} {}", e.who, e.rights))
            .collect();
        assert_eq!(
            entries,
            [
                "Owner rw-",
                "ana (user) r--",
                "7 (group) r-x",
                "Mask rwx",
                "Other ---"
            ]
        );
    }

    #[test]
    fn windows_rights_go_by_explorers_names() {
        for (mask, name) in [
            (0x001F_01FF, "Full control"),
            (0x0013_01BF, "Modify"),
            (0x0012_00A9, "Read & execute"),
            (0x0012_0089, "Read"),
            (0x0010_0116, "Write"),
            (0x0012_01BF, "Read & execute, Write"),
            (0x0000_0040, "Special (0x00000040)"),
            (0x0013_00A9, "Read & execute, Special (0x001300A9)"),
        ] {
            assert_eq!(windows_rights(mask), name, "{mask:#x}");
        }
    }
}
