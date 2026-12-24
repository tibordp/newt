use super::*;
use crate::vfs::properties::{PropertyRow, RowValue};
use crate::vfs::{PropertyPatchOp, Vfs};
use newt_common::path::PathBuf;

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

    async fn field(&self, key: &str) -> PropertyFieldValue {
        let sheet = LocalVfs::new()
            .get_property_sheet(&self.path)
            .await
            .unwrap();
        let mut fields = sheet.groups.into_iter().flat_map(|g| g.fields);
        fields.find(|f| f.key == key).unwrap().value
    }

    async fn rows(&self, key: &str) -> Vec<PropertyRow> {
        match self.field(key).await {
            PropertyFieldValue::List { rows, .. } => rows,
            _ => panic!("not a list"),
        }
    }

    /// The rows as `label=value`.
    async fn shown(&self, key: &str) -> Vec<String> {
        let rows = self.rows(key).await.into_iter();
        rows.map(|r| match r.value.unwrap() {
            RowValue::Text(text) => format!("{}={text}", r.label),
            other => format!("{}={other:?}", r.label),
        })
        .collect()
    }
}

// A locked file would outlive its folder.
impl Drop for Fixture {
    fn drop(&mut self) {
        flags::unlock_all(self.dir.path());
    }
}

fn rows(key: &str, set: &[(&str, &str)], delete: &[&str]) -> PropertyChange {
    PropertyChange {
        sheet: PropertyPatch {
            ops: vec![PropertyPatchOp {
                key: key.to_string(),
                op: PropertyValuePatch::ListPatch {
                    set: set
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    delete: delete.iter().map(|k| k.to_string()).collect(),
                },
            }],
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn an_unknown_target_changes_nothing() {
    let file = Fixture::new();
    file.apply(rows("local.acl", &[], &["x"]))
        .await
        .unwrap_err();
}

#[cfg(unix)]
#[tokio::test]
async fn extended_attributes_are_set_and_removed() {
    let file = Fixture::new();
    let native = file.path.to_native();
    if xattr::set(&native, "user.binary", b"\0\x01").is_err() {
        // A filesystem without them.
        return;
    }
    file.apply(rows(
        XATTRS,
        &[("user.note", "a"), ("user.other", "b")],
        &[],
    ))
    .await
    .unwrap();
    // One that isn't there is no error to remove.
    file.apply(rows(
        XATTRS,
        &[("user.note", "c")],
        &["user.other", "user.none"],
    ))
    .await
    .unwrap();
    let binary = RowValue::Binary {
        head: vec![0, 1],
        size: 2,
    };
    let mut shown = file.rows(XATTRS).await;
    shown.retain(|r| r.key.starts_with("user."));
    let shown: Vec<_> = shown
        .into_iter()
        .map(|r| (r.key, r.value.unwrap(), r.editable, r.removable))
        .collect();
    assert_eq!(
        shown,
        [
            ("user.binary".into(), binary, false, true),
            ("user.note".into(), RowValue::Text("c".into()), true, true),
        ]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_device_shows_its_numbers() {
    let mut file = Fixture::new();
    file.path = PathBuf::from_native("/dev/null".as_ref());
    let shown = file.shown("local.facts").await;
    let numbers = shown.iter().find(|r| r.starts_with("Device numbers="));
    #[cfg(target_os = "linux")]
    assert_eq!(numbers.unwrap(), "Device numbers=1, 3");
    #[cfg(not(target_os = "linux"))]
    assert!(numbers.is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn a_volume_is_described_at_its_root_only() {
    let mut file = Fixture::new();
    file.path = PathBuf::from_native(file.dir.path());
    let sheet = LocalVfs::new()
        .get_property_sheet(&file.path)
        .await
        .unwrap();
    assert!(!sheet.groups.iter().any(|g| g.label == "Volume"));
    file.path = PathBuf::root();
    let shown = file.shown(crate::vfs::properties::VOLUME_FIELD).await;
    assert!(!shown.is_empty());
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    async fn flag(file: &Fixture, key: &str) -> Option<(bool, bool)> {
        let sheet = LocalVfs::new().get_property_sheet(&file.path).await;
        let mut fields = sheet.unwrap().groups.into_iter().flat_map(|g| g.fields);
        let field = fields.find(|f| f.key == key)?;
        match field.value {
            PropertyFieldValue::Flag { value } => Some((value.unwrap(), field.editable)),
            _ => panic!("not a flag"),
        }
    }

    fn set(key: &str, value: bool) -> PropertyChange {
        PropertyChange {
            sheet: PropertyPatch {
                ops: vec![PropertyPatchOp {
                    key: key.to_string(),
                    op: PropertyValuePatch::SetFlag { value },
                }],
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_flag_is_set_and_cleared() {
        let file = Fixture::new();
        // A filesystem without them.
        if flag(&file, "linux.no_dump").await.is_none() {
            return;
        }
        file.apply(set("linux.no_dump", true)).await.unwrap();
        assert_eq!(flag(&file, "linux.no_dump").await, Some((true, true)));
        assert_eq!(flag(&file, "linux.no_atime").await, Some((false, true)));
        file.apply(set("linux.no_dump", false)).await.unwrap();
        assert_eq!(flag(&file, "linux.no_dump").await, Some((false, true)));
    }

    #[tokio::test]
    async fn an_immutable_file_is_unlocked_and_changed() {
        let file = Fixture::new();
        // Takes `CAP_LINUX_IMMUTABLE`.
        if !flag(&file, "linux.immutable").await.is_some_and(|f| f.1) {
            return;
        }
        file.apply(set("linux.immutable", true)).await.unwrap();
        let change = PropertyChange {
            mode_set: 0o100,
            ..Default::default()
        };
        file.apply(change.clone()).await.unwrap_err();
        let unlock = PropertyChange {
            sheet: set("linux.immutable", false).sheet,
            ..change
        };
        file.apply(unlock).await.unwrap();
        assert_eq!(flag(&file, "linux.immutable").await, Some((false, true)));
    }

    #[tokio::test]
    async fn a_link_has_no_flags() {
        let file = Fixture::new();
        let link = Fixture {
            path: PathBuf::from_native(&file.dir.path().join("link")),
            dir: tempfile::tempdir().unwrap(),
        };
        std::os::unix::fs::symlink(file.path.to_native(), link.path.to_native()).unwrap();
        assert_eq!(flag(&link, "linux.no_dump").await, None);
        link.apply(set("linux.no_dump", true)).await.unwrap();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    #[tokio::test]
    async fn a_files_kind_and_when_it_was_added_are_known() {
        let mut file = Fixture::new();
        let native = file.dir.path().join("a.txt");
        std::fs::write(&native, b"x").unwrap();
        file.path = PathBuf::from_native(&native);
        let rows = file.rows("local.facts").await;
        let labels: Vec<_> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Kind", "Date added"]);
        let Some(RowValue::Time(added)) = rows[1].value else {
            panic!("not a time");
        };
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        let age = now - added;
        assert!((-1000..60_000).contains(&age), "{age}");
    }

    #[tokio::test]
    async fn an_extension_is_hidden_as_finder_does() {
        let file = Fixture::new();
        let native = file.path.to_native();
        let hide = |value| PropertyChange {
            sheet: PropertyPatch {
                ops: vec![PropertyPatchOp {
                    key: "macos.hide_extension".to_string(),
                    op: PropertyValuePatch::SetFlag { value },
                }],
            },
            ..Default::default()
        };
        file.apply(hide(true)).await.unwrap();
        assert!(
            file.shown(XATTRS)
                .await
                .contains(&"Finder info=Extension hidden".to_string())
        );
        file.apply(hide(false)).await.unwrap();
        assert_eq!(xattr::get(&native, "com.apple.FinderInfo").unwrap(), None);
    }

    fn labels(file: &Fixture) -> Option<u8> {
        let info = xattr::get(file.path.to_native(), "com.apple.FinderInfo").unwrap();
        info.map(|info| info[9] >> 1 & 7)
    }

    async fn tags(file: &Fixture) -> Vec<String> {
        let field = file.field(TAGS).await;
        let PropertyFieldValue::Tags { tags } = field else {
            panic!("not tags");
        };
        tags.into_iter()
            .map(|t| match t.color {
                Some(color) => format!("{} {color:?}", t.name),
                None => t.name,
            })
            .collect()
    }

    #[tokio::test]
    async fn tags_keep_their_colors_and_finders_label_follows() {
        let file = Fixture::new();
        let entries = plist::Value::Array(vec!["Red\n6".into(), "Mine\n2".into()]);
        let mut value = Vec::new();
        entries.to_writer_binary(&mut value).unwrap();
        xattr::set(file.path.to_native(), tags::XATTR, &value).unwrap();

        file.apply(rows(TAGS, &[("Work", ""), ("Mine", "")], &["None"]))
            .await
            .unwrap();
        assert_eq!(tags(&file).await, ["Red Red", "Mine Green", "Work"]);
        assert_eq!(labels(&file), Some(6));

        file.apply(rows(TAGS, &[], &["Red", "Mine", "Work"]))
            .await
            .unwrap();
        assert_eq!(tags(&file).await, [""; 0]);
        assert_eq!(labels(&file).unwrap_or(0), 0);
        // It shows as tags, not twice.
        assert!(!file.shown(XATTRS).await.iter().any(|r| r.contains("Tags")));
    }

    #[tokio::test]
    async fn a_link_isnt_tagged_nor_its_target() {
        let file = Fixture::new();
        let link = PathBuf::from_native(&file.dir.path().join("link"));
        std::os::unix::fs::symlink(file.path.to_native(), link.to_native()).unwrap();
        LocalVfs::new()
            .apply_properties(&link, &rows(TAGS, &[("Red", "")], &[]))
            .await
            .unwrap();
        assert_eq!(tags(&file).await, [""; 0]);
    }

    #[tokio::test]
    async fn known_attributes_are_readable() {
        let file = Fixture::new();
        let native = file.path.to_native();
        let mut from = Vec::new();
        plist::Value::Array(vec![
            "https://a.example/f".into(),
            "https://a.example".into(),
        ])
        .to_writer_binary(&mut from)
        .unwrap();
        xattr::set(&native, "com.apple.metadata:kMDItemWhereFroms", &from).unwrap();
        xattr::set(&native, "com.apple.quarantine", b"0083;5f;Safari;ID").unwrap();
        let shown = file.shown(XATTRS).await;
        for row in [
            "Downloaded from=https://a.example/f, https://a.example",
            "Quarantine=Downloaded by Safari",
        ] {
            assert!(shown.iter().any(|r| r == row), "{row} in {shown:?}");
        }
        file.apply(rows(XATTRS, &[], &["com.apple.quarantine"]))
            .await
            .unwrap();
        assert_eq!(xattr::get(&native, "com.apple.quarantine").unwrap(), None);
    }

    #[tokio::test]
    async fn a_resource_fork_is_a_stream() {
        let file = Fixture::new();
        let native = file.path.to_native();
        xattr::set(&native, "com.apple.ResourceFork", b"fork").unwrap();
        assert_eq!(file.shown(STREAMS).await, ["Resource fork=Size(4)"]);
        file.apply(rows(STREAMS, &[], &["com.apple.ResourceFork"]))
            .await
            .unwrap();
        assert_eq!(file.shown(STREAMS).await, [""; 0]);
        assert_eq!(std::fs::read(&native).unwrap(), b"x");
    }

    #[tokio::test]
    async fn an_acl_is_shown() {
        let file = Fixture::new();
        assert_eq!(file.shown("local.acl").await, [""; 0]);
        let status = std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone deny delete"])
            .arg(file.path.to_native())
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            file.shown("local.acl").await,
            ["everyone (group)=Deny: delete"]
        );
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    #[tokio::test]
    async fn the_mark_of_the_web_can_be_removed() {
        let file = Fixture::new();
        let native = file.path.to_native();
        let mut stream = native.clone().into_os_string();
        stream.push(":Zone.Identifier");
        std::fs::write(&stream, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();

        let shown = file.rows(STREAMS).await;
        assert_eq!(shown[0].label, "Mark of the Web");
        assert_eq!(shown[0].value, Some(RowValue::Text("Internet".into())));
        file.apply(rows(STREAMS, &[], &[&shown[0].key]))
            .await
            .unwrap();
        assert_eq!(file.shown(STREAMS).await, [""; 0]);
        assert_eq!(std::fs::read(&native).unwrap(), b"x");
    }

    #[tokio::test]
    async fn an_acl_is_shown() {
        let file = Fixture::new();
        let shown = file.shown("local.acl").await;
        assert!(
            shown.iter().any(|r| r.contains("=Allow: Full control")),
            "{shown:?}"
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
mod locking {
    use super::*;
    use crate::vfs::UserGroup;

    #[cfg(target_os = "macos")]
    const LOCK: &str = "macos.locked";
    #[cfg(windows)]
    const LOCK: &str = "windows.read_only";
    #[cfg(target_os = "macos")]
    const HIDDEN: &str = "macos.hidden";
    #[cfg(windows)]
    const HIDDEN: &str = "windows.hidden";

    impl Fixture {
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

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_links_flags_are_its_own() {
        use std::os::darwin::fs::MetadataExt;

        let file = Fixture::new();
        let link = file.dir.path().join("link");
        std::os::unix::fs::symlink(file.path.to_native(), &link).unwrap();
        let vfs = LocalVfs::new();
        vfs.apply_properties(&PathBuf::from_native(&link), &flags(&[(LOCK, true)]))
            .await
            .unwrap();
        assert!(!file.flag(LOCK).await);
        assert_ne!(
            std::fs::symlink_metadata(&link).unwrap().st_flags() & libc::UF_IMMUTABLE,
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
