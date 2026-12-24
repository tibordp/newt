//! `LocalVfs`'s property sheet: what a file has here beyond the metadata
//! every filesystem has.

mod acl;
mod facts;
mod flags;
#[cfg(windows)]
mod reparse;
#[cfg(any(target_os = "macos", windows))]
mod streams;
#[cfg(target_os = "macos")]
mod tags;
#[cfg(target_os = "macos")]
mod url;
mod volume;
#[cfg(unix)]
mod xattrs;

use std::collections::{BTreeMap, HashMap};
use std::fs::Metadata;
use std::path::Path as StdPath;

use newt_common::Error;
use newt_common::path::Path;

use super::LocalVfs;
use super::properties::{
    PropertyChange, PropertyField, PropertyFieldValue, PropertyGroup, PropertyPatch, PropertyRow,
    PropertySheet, PropertyValuePatch, RowValue, VOLUME_FIELD, apply_fixed_part,
};
use flags::FlagChange;

pub(super) const TABS: &[&str] = &["Details"];

const TAGS: &str = "local.tags";
const XATTRS: &str = "local.xattrs";
const STREAMS: &str = "local.streams";

type Read = fn(&StdPath, &Metadata) -> Result<Option<PropertyFieldValue>, Error>;

/// What makes up the Details tab: key, label, how it's read.
const DETAILS: &[(&str, &str, Read)] = &[
    #[cfg(target_os = "macos")]
    (TAGS, "Tags", tags::read),
    ("local.facts", "Information", facts::read),
    #[cfg(windows)]
    ("local.reparse_point", "Reparse point", reparse::read),
    #[cfg(unix)]
    (XATTRS, "Extended attributes", xattrs::read),
    #[cfg(any(target_os = "macos", windows))]
    (STREAMS, "Streams", streams::read),
    ("local.acl", "Access control", acl::read),
];

/// A list that is only shown, of labels and values. A label can come more
/// than once.
fn shown(rows: impl IntoIterator<Item = (String, RowValue)>) -> PropertyFieldValue {
    let mut seen: HashMap<String, u32> = HashMap::new();
    let rows = rows
        .into_iter()
        .map(|(label, value)| {
            let nth = seen.entry(label.clone()).or_default();
            *nth += 1;
            PropertyRow {
                key: format!("{label} {nth}"),
                label,
                value: Some(value),
                editable: false,
                removable: false,
            }
        })
        .collect();
    PropertyFieldValue::List { rows, add: None }
}

fn editable(key: &str) -> bool {
    [TAGS, XATTRS, STREAMS].contains(&key)
}

pub(super) fn sheet(path: &StdPath) -> Result<PropertySheet, Error> {
    let meta = std::fs::symlink_metadata(path)?;
    let mut groups: Vec<_> = flags::group(path, &meta).into_iter().collect();
    for (key, label, read) in DETAILS {
        let value = match read(path, &meta) {
            Ok(Some(value)) => value,
            Ok(None) => continue,
            Err(e) => {
                log::debug!("{} of {} left out: {}", key, path.display(), e);
                continue;
            }
        };
        groups.push(PropertyGroup {
            tab: Some(TABS[0].to_string()),
            label: label.to_string(),
            fields: vec![PropertyField {
                key: key.to_string(),
                // The group's says it.
                label: String::new(),
                value,
                editable: editable(key),
                write_only: false,
            }],
        });
    }
    if let Some(value) = volume::read(path, &meta) {
        groups.push(PropertyGroup {
            tab: None,
            label: "Volume".to_string(),
            fields: vec![PropertyField {
                key: VOLUME_FIELD.to_string(),
                label: String::new(),
                value,
                editable: false,
                write_only: false,
            }],
        });
    }
    Ok(PropertySheet {
        groups,
        ..Default::default()
    })
}

/// Rows to set and delete, by key.
#[derive(Clone, Default)]
struct RowChange {
    set: BTreeMap<String, String>,
    delete: Vec<String>,
}

#[derive(Default)]
struct SheetChange {
    flags: FlagChange,
    /// By the key of the list.
    rows: BTreeMap<String, RowChange>,
}

impl SheetChange {
    fn of(patch: &PropertyPatch) -> Result<Self, Error> {
        let mut change = Self::default();
        for op in &patch.ops {
            let known = match &op.op {
                PropertyValuePatch::SetFlag { value } => change.flags.add(&op.key, *value),
                PropertyValuePatch::ListPatch { set, delete } => {
                    let rows = RowChange {
                        set: set.clone(),
                        delete: delete.clone(),
                    };
                    change.rows.insert(op.key.clone(), rows);
                    editable(&op.key) && DETAILS.iter().any(|(key, ..)| *key == op.key)
                }
                _ => false,
            };
            if !known {
                return Err(Error::custom(format!(
                    "unknown property patch target: {}",
                    op.key
                )));
            }
        }
        Ok(change)
    }

    /// Everything but the locks.
    fn apply(&self, path: &StdPath) -> Result<(), Error> {
        self.flags.without_locks().apply(path)?;
        for (key, rows) in &self.rows {
            match key.as_str() {
                #[cfg(target_os = "macos")]
                TAGS => tags::apply(path, rows)?,
                #[cfg(unix)]
                XATTRS => xattrs::apply(path, rows)?,
                #[cfg(any(target_os = "macos", windows))]
                STREAMS => streams::apply(path, rows)?,
                _ => unreachable!("`of` lets no others through"),
            }
        }
        Ok(())
    }
}

async fn change_flags(path: &StdPath, change: FlagChange) -> Result<FlagChange, Error> {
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
    let sheet = SheetChange::of(&change.sheet)?;
    let flags = sheet.flags;
    let native = path.to_native();

    let relock = change_flags(&native, flags.unlock()).await?;

    let result = async {
        let target = native.clone();
        tokio::task::spawn_blocking(move || sheet.apply(&target)).await??;
        apply_fixed_part(vfs, path, change).await?;
        change_flags(&native, flags.lock()).await
    }
    .await;

    if let Err(e) = result {
        if let Err(e) = change_flags(&native, relock).await {
            log::warn!("couldn't lock {} again: {}", path, e);
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
