//! Extended attributes, but for those that show as something else (tags,
//! the resource fork, ACLs).

use std::ffi::OsStr;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use newt_common::Error;

use super::RowChange;
use crate::vfs::properties::{PropertyFieldValue, PropertyRow, RowValue};

/// The longest value shown as text.
const MAX_TEXT: usize = 4096;
/// How much of a value that isn't text goes along to be shown.
const MAX_HEAD: usize = 32;

pub(super) fn read(path: &Path, _meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    let mut rows = Vec::new();
    for name in xattr::list(path)? {
        let bytes = name.as_bytes();
        if os::shown_elsewhere(bytes) {
            continue;
        }
        let writable = os::writable(bytes);
        let key = escape(bytes);
        let (label, value, editable) = match xattr::get(path, &name) {
            // Gone since the listing.
            Ok(None) => continue,
            Ok(Some(value)) => match os::decode(bytes, &value) {
                Some((label, value)) => (label.unwrap_or_else(|| key.clone()), value, false),
                None => match text(&value) {
                    Some(value) => (key.clone(), value.to_string().into(), true),
                    None => (key.clone(), binary(&value), false),
                },
            },
            Err(e) => (key.clone(), format!("Can't be read: {e}").into(), false),
        };
        rows.push(PropertyRow {
            key,
            label,
            value: Some(value),
            editable: editable && writable,
            removable: writable,
        });
    }
    // What only the system changes goes last.
    rows.sort_by_cached_key(|row| (!row.removable, row.label.to_lowercase()));
    Ok(Some(PropertyFieldValue::List {
        rows,
        add: Some(os::NEW_NAME.to_string()),
    }))
}

pub(super) fn apply(path: &Path, change: &RowChange) -> Result<(), Error> {
    // Linux keeps none of the user's on a link.
    if cfg!(target_os = "linux") && std::fs::symlink_metadata(path)?.is_symlink() {
        return Ok(());
    }
    for key in &change.delete {
        match xattr::remove(path, OsStr::from_bytes(&unescape(key))) {
            Err(e) if e.raw_os_error() != Some(os::NO_SUCH_ATTRIBUTE) => return Err(e.into()),
            _ => {}
        }
    }
    for (key, value) in &change.set {
        xattr::set(path, OsStr::from_bytes(&unescape(key)), value.as_bytes())?;
    }
    Ok(())
}

/// A name as text: bytes that aren't UTF-8 as `\xff`, a backslash doubled.
fn escape(name: &[u8]) -> String {
    let mut out = String::new();
    for chunk in name.utf8_chunks() {
        out.push_str(&chunk.valid().replace('\\', "\\\\"));
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out
}

fn unescape(key: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = key;
    while let Some(at) = rest.find('\\') {
        out.extend_from_slice(&rest.as_bytes()[..at]);
        rest = &rest[at..];
        let byte = rest
            .strip_prefix("\\x")
            .and_then(|r| r.get(..2))
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(byte) = byte {
            out.push(byte);
            rest = &rest[4..];
        } else {
            out.push(b'\\');
            rest = rest.strip_prefix("\\\\").unwrap_or(&rest[1..]);
        }
    }
    out.extend_from_slice(rest.as_bytes());
    out
}

/// `value` if a line of text can show and edit it without loss.
fn text(value: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(value).ok()?;
    (value.len() <= MAX_TEXT && !text.chars().any(char::is_control)).then_some(text)
}

fn binary(value: &[u8]) -> RowValue {
    RowValue::Binary {
        head: value[..value.len().min(MAX_HEAD)].to_vec(),
        size: value.len() as u64,
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::time::UNIX_EPOCH;

    use super::RowValue;
    use crate::vfs::local_sheet::tags;

    pub(super) const NEW_NAME: &str = "name";
    pub(super) const NO_SUCH_ATTRIBUTE: i32 = libc::ENOATTR;

    pub(super) fn shown_elsewhere(name: &[u8]) -> bool {
        name == b"com.apple.ResourceFork" || name == tags::XATTR.as_bytes()
    }

    /// The system keeps these to itself, some without saying so.
    pub(super) fn writable(name: &[u8]) -> bool {
        !matches!(
            name,
            b"com.apple.provenance" | b"com.apple.macl" | b"com.apple.rootless"
        )
    }

    /// A readable label and value for what is known.
    pub(super) fn decode(name: &[u8], value: &[u8]) -> Option<(Option<String>, RowValue)> {
        let known = |label: &str, value| Some((Some(label.to_string()), value));
        match name {
            b"com.apple.quarantine" => {
                // flags;time;application;id
                let app = std::str::from_utf8(value).ok()?.split(';').nth(2)?;
                let value = if app.is_empty() {
                    "Downloaded".to_string()
                } else {
                    format!("Downloaded by {app}")
                };
                known("Quarantine", value.into())
            }
            b"com.apple.FinderInfo" => {
                let text = finder_info(value).map(RowValue::Text);
                known("Finder info", text.unwrap_or_else(|| super::binary(value)))
            }
            b"com.apple.lastuseddate#PS" => {
                // A `timespec`.
                let (seconds, nanos) = value.split_first_chunk::<8>()?;
                let nanos = i64::from_le_bytes(*nanos.first_chunk()?);
                let millis = i64::from_le_bytes(*seconds).checked_mul(1000)?;
                known("Last opened", RowValue::Time(millis + nanos / 1_000_000))
            }
            b"com.apple.macl" => known("App access list", super::binary(value)),
            b"com.apple.provenance" => known("Provenance", super::binary(value)),
            _ => {
                let item = name.strip_prefix(b"com.apple.metadata:")?;
                let item = std::str::from_utf8(item).ok()?;
                let label = match item {
                    "kMDItemWhereFroms" => Some("Downloaded from".to_string()),
                    "kMDItemDownloadedDate" => Some("Downloaded at".to_string()),
                    "kMDItemIsScreenCapture" => Some("Screen capture".to_string()),
                    "kMDItemScreenCaptureGlobalRect" => Some("Screen capture area".to_string()),
                    _ => item.strip_prefix("kMDItem").map(words),
                };
                let value = plist::Value::from_reader(std::io::Cursor::new(value)).ok()?;
                Some((label, plist_value(&value)))
            }
        }
    }

    /// `FinderComment` as `Finder comment`.
    pub(super) fn words(camel: &str) -> String {
        let mut out = String::new();
        let mut last_lower = false;
        for c in camel.chars() {
            if c.is_uppercase() && last_lower {
                out.push(' ');
                out.extend(c.to_lowercase());
            } else {
                out.push(c);
            }
            last_lower = c.is_lowercase();
        }
        out
    }

    /// The flags and tag color; `None` for what else it may hold.
    pub(super) fn finder_info(value: &[u8]) -> Option<String> {
        const NAMED: [(u16, &str); 6] = [
            (0x0010, "Extension hidden"),
            (0x0400, "Custom icon"),
            (0x0800, "Stationery"),
            (0x2000, "Bundle"),
            (0x4000, "Hidden"),
            (0x8000, "Alias"),
        ];
        // Whether Finder has seen it, and other notes to itself.
        const IGNORED: u16 = 0x0100;
        const COLOR: u16 = 0x000E;

        let flags = u16::from_be_bytes([*value.get(8)?, *value.get(9)?]);
        let known = NAMED
            .iter()
            .fold(IGNORED | COLOR, |all, (bit, _)| all | bit);
        let rest = value[..8].iter().chain(&value[10..]);
        if flags & !known != 0 || rest.into_iter().any(|b| *b != 0) {
            return None;
        }
        let mut said: Vec<_> = NAMED
            .iter()
            .filter(|(bit, _)| flags & bit != 0)
            .map(|(_, name)| name.to_string())
            .collect();
        let color = usize::from((flags & COLOR) >> 1);
        if let Some((name, _)) = color.checked_sub(1).and_then(|at| tags::COLORS.get(at)) {
            said.push(format!("{name} label"));
        }
        Some(if said.is_empty() {
            "Nothing set".to_string()
        } else {
            said.join(", ")
        })
    }

    fn plist_value(value: &plist::Value) -> RowValue {
        match value {
            plist::Value::Array(items) if items.len() == 1 => plist_value(&items[0]),
            plist::Value::Data(data) => super::binary(data),
            plist::Value::Date(date) => {
                let time = std::time::SystemTime::from(*date);
                let millis = match time.duration_since(UNIX_EPOCH) {
                    Ok(after) => after.as_millis() as i64,
                    Err(before) => -(before.duration().as_millis() as i64),
                };
                RowValue::Time(millis)
            }
            _ => RowValue::Text(plist_text(value)),
        }
    }

    fn plist_text(value: &plist::Value) -> String {
        use plist::Value::*;
        match value {
            String(s) => s.clone(),
            Boolean(b) => if *b { "Yes" } else { "No" }.to_string(),
            Integer(i) => i.to_string(),
            Real(r) => r.to_string(),
            Date(d) => d.to_xml_format(),
            Data(data) => format!("{} bytes", data.len()),
            Array(items) => {
                let items: Vec<_> = items.iter().map(plist_text).collect();
                items.join(", ")
            }
            Dictionary(entries) => {
                let entries: Vec<_> = entries
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", plist_text(value)))
                    .collect();
                entries.join(", ")
            }
            _ => "\u{2026}".to_string(),
        }
    }
}

/// `linux/capability.h`, by number.
#[cfg(any(target_os = "linux", test))]
const CAPABILITIES: [&str; 41] = [
    "chown",
    "dac_override",
    "dac_read_search",
    "fowner",
    "fsetid",
    "kill",
    "setgid",
    "setuid",
    "setpcap",
    "linux_immutable",
    "net_bind_service",
    "net_broadcast",
    "net_admin",
    "net_raw",
    "ipc_lock",
    "ipc_owner",
    "sys_module",
    "sys_rawio",
    "sys_chroot",
    "sys_ptrace",
    "sys_pacct",
    "sys_admin",
    "sys_boot",
    "sys_nice",
    "sys_resource",
    "sys_time",
    "sys_tty_config",
    "mknod",
    "lease",
    "audit_write",
    "audit_control",
    "setfcap",
    "mac_override",
    "mac_admin",
    "syslog",
    "wake_alarm",
    "block_suspend",
    "audit_read",
    "perfmon",
    "bpf",
    "checkpoint_restore",
];

/// A `security.capability` attribute as `getcap` has it:
/// `cap_net_admin,cap_net_raw=ep`.
#[cfg(any(target_os = "linux", test))]
fn capabilities(value: &[u8]) -> Option<String> {
    const EFFECTIVE: u32 = 1;

    let (words, _) = value.as_chunks::<4>();
    let words: Vec<_> = words.iter().map(|w| u32::from_le_bytes(*w)).collect();
    // The revision is in the first word's top byte: 2, or 3 with the root
    // of a user namespace at the end.
    let [magic, p_low, i_low, p_high, i_high, root @ ..] = words.as_slice() else {
        return None;
    };
    let permitted = u64::from(*p_high) << 32 | u64::from(*p_low);
    let inheritable = u64::from(*i_high) << 32 | u64::from(*i_low);
    let effective = if magic & EFFECTIVE != 0 { "e" } else { "" };

    let mut out = Vec::new();
    for (set, how) in [
        (permitted & inheritable, "ip"),
        (permitted & !inheritable, "p"),
        (inheritable & !permitted, "i"),
    ] {
        let names: Vec<_> = (0..64)
            .filter(|bit| set & (1 << bit) != 0)
            .map(|bit| match CAPABILITIES.get(bit) {
                Some(name) => format!("cap_{name}"),
                None => bit.to_string(),
            })
            .collect();
        if !names.is_empty() {
            out.push(format!("{}={effective}{how}", names.join(",")));
        }
    }
    if let Some(root) = root.first().filter(|root| **root != 0) {
        out.push(format!("[rootid={root}]"));
    }
    Some(out.join(" "))
}

#[cfg(target_os = "linux")]
mod os {
    use super::RowValue;

    pub(super) const NEW_NAME: &str = "user.name";
    pub(super) const NO_SUCH_ATTRIBUTE: i32 = libc::ENODATA;

    pub(super) fn shown_elsewhere(name: &[u8]) -> bool {
        name.starts_with(b"system.posix_acl_")
    }

    pub(super) fn writable(name: &[u8]) -> bool {
        name.starts_with(b"user.")
    }

    /// A readable label and value for what is known.
    pub(super) fn decode(name: &[u8], value: &[u8]) -> Option<(Option<String>, RowValue)> {
        match name {
            b"security.selinux" => {
                let context = std::str::from_utf8(value).ok()?;
                let context = context.trim_end_matches('\0').to_string();
                Some((Some("SELinux label".to_string()), context.into()))
            }
            b"security.capability" => {
                let capabilities = super::capabilities(value)?;
                Some((Some("Capabilities".to_string()), capabilities.into()))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_survive_as_text() {
        for name in [
            &b"user.note"[..],
            b"a\\b",
            b"a\\x41",
            b"\xff\\\xfe z",
            "\u{17e}\u{e1}ba".as_bytes(),
        ] {
            assert_eq!(unescape(&escape(name)), name);
        }
        assert_eq!(escape(b"a\xffb"), "a\\xffb");
        // As someone may type one.
        assert_eq!(unescape("a\\b"), b"a\\b");
        assert_eq!(unescape("a\\"), b"a\\");
    }

    #[test]
    fn only_a_line_of_text_shows_as_text() {
        assert_eq!(text("na\u{ef}ve".as_bytes()), Some("na\u{ef}ve"));
        assert_eq!(text(b"two\nlines"), None);
    }

    #[test]
    fn capabilities_read_as_getcap_has_them() {
        let read = |words: &[u32]| {
            let value: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            capabilities(&value)
        };
        assert_eq!(
            read(&[0x0200_0001, 0x3000, 0, 0, 0]).as_deref(),
            Some("cap_net_admin,cap_net_raw=ep")
        );
        assert_eq!(
            read(&[0x0300_0000, 1, 0, 0, 1 << 7, 1000]).as_deref(),
            Some("cap_chown=p cap_bpf=i [rootid=1000]")
        );
        assert_eq!(read(&[0x0200_0001]), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_info_reads_as_words() {
        let info = |flags: u16| {
            let mut value = [0; 32];
            value[8..10].copy_from_slice(&flags.to_be_bytes());
            os::finder_info(&value)
        };
        assert_eq!(info(0).as_deref(), Some("Nothing set"));
        assert_eq!(info(0x0010).as_deref(), Some("Extension hidden"));
        assert_eq!(info(0x400C).as_deref(), Some("Hidden, Red label"));
        assert_eq!(info(0x0001), None);
        assert_eq!(os::finder_info(b"TEXTttxt\0\0"), None);
        assert_eq!(os::words("ScreenCaptureType"), "Screen capture type");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_time_a_file_was_last_opened_is_a_time() {
        let mut value = 1_798_117_863i64.to_le_bytes().to_vec();
        value.extend(500_000_000i64.to_le_bytes());
        let (label, value) = os::decode(b"com.apple.lastuseddate#PS", &value).unwrap();
        assert_eq!(label.as_deref(), Some("Last opened"));
        assert_eq!(value, RowValue::Time(1_798_117_863_500));
    }
}
