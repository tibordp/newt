//! VFS property sheets: a generic, schema-driven surface for per-VFS
//! extras (S3 ACLs / user metadata, xattrs, …) that the fixed
//! `VfsMetadata` cannot express. See design_docs/done/DESIGN_VFS_PROPERTY_SHEETS.md.
//!
//! The same types serve two roles: a VFS emits a concrete per-path sheet
//! (`Option` values always `Some`), and the host folds sheets across a
//! multi-selection into one merged sheet where `None` means "mixed".
//! Everything here crosses both RPC layers, so: plain serializable data,
//! no `std::path`.

use std::collections::BTreeMap;

use newt_common::Error;
use newt_common::path::Path;
use serde::{Deserialize, Serialize};

use super::attributes::Attribute;
use super::file::from_unix;
use super::{UserGroup, Vfs, VfsMetadata};

// ---------------------------------------------------------------------------
// Sheet
// ---------------------------------------------------------------------------

/// The field, in a group without a tab, that says more about the volume a
/// path is the root of.
pub const VOLUME_FIELD: &str = "volume";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertySheet {
    pub groups: Vec<PropertyGroup>,
    /// Shown next to the apply button (e.g. S3: applying rewrites objects
    /// in place, which may be slow on large ones).
    pub apply_hint: Option<String>,
    /// How many of the selection's files couldn't be read. Every value is
    /// mixed when there are any.
    pub unreadable: u32,
}

impl PropertySheet {
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.fields.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertyGroup {
    /// The tab it goes in, one of `VfsDescriptor::property_tabs`. `None`
    /// puts it beside the metadata every file has.
    pub tab: Option<String>,
    pub label: String,
    pub fields: Vec<PropertyField>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertyField {
    /// Stable key (e.g. `s3.meta`) — patch target and i18n/docs anchor.
    pub key: String,
    pub label: String,
    pub value: PropertyFieldValue,
    pub editable: bool,
    /// Accepts a value but has no readable current state (e.g. S3 canned
    /// ACL, which reads back as grants). Rendered without a current value.
    pub write_only: bool,
}

/// Field kind + current value. `None` values mean "mixed across the
/// selection" in a folded sheet (or "no current value" on a write-only
/// field); a VFS itself always emits concrete values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PropertyFieldValue {
    Text {
        value: Option<String>,
    },
    Choice {
        choices: Vec<String>,
        value: Option<String>,
    },
    /// Named rows, as many as the file has (`x-amz-meta-*`, extended
    /// attributes).
    List {
        rows: Vec<PropertyRow>,
        /// Shown where a new row's name is typed; `None` where rows can't
        /// be added.
        add: Option<String>,
    },
    /// Names, some with a color. Patched as a list whose values are empty.
    Tags {
        tags: Vec<PropertyTag>,
    },
    /// An on/off flag.
    Flag {
        value: Option<bool>,
    },
    /// Access-grant list, compared whole across a selection.
    Grants {
        permission_choices: Vec<String>,
        value: Option<Vec<PropertyGrant>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct PropertyRow {
    /// What a patch calls it.
    pub key: String,
    pub label: String,
    /// `None`: on only part of the selection, or with differing values.
    pub value: Option<RowValue>,
    /// Of a text.
    pub editable: bool,
    pub removable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RowValue {
    Text(String),
    /// Milliseconds since the Unix epoch.
    Time(i64),
    /// In bytes.
    Size(u64),
    Count(u64),
    /// What has no better reading: how it starts, and its whole size.
    Binary {
        head: Vec<u8>,
        size: u64,
    },
}

impl From<String> for RowValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct PropertyTag {
    pub name: String,
    pub color: Option<TagColor>,
    /// Whether all of the selection has it.
    pub on_all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum TagColor {
    Gray,
    Green,
    Purple,
    Blue,
    Yellow,
    Red,
    Orange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct PropertyGrant {
    pub grantee: PropertyGrantee,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PropertyGrantee {
    User {
        id: String,
        display_name: Option<String>,
    },
    Group {
        uri: String,
    },
    Email {
        address: String,
    },
}

// ---------------------------------------------------------------------------
// Patch
// ---------------------------------------------------------------------------

/// Carries only the fields the user changed; unmentioned fields are left
/// alone (same philosophy as the permission editor's set/clear masks).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertyPatch {
    pub ops: Vec<PropertyPatchOp>,
}

impl PropertyPatch {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertyPatchOp {
    /// Field key the op targets.
    pub key: String,
    pub op: PropertyValuePatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PropertyValuePatch {
    /// Text/Choice: set the value.
    Set {
        value: String,
    },
    SetFlag {
        value: bool,
    },
    /// List: rows to set and delete by key, over each file's own.
    /// Deleting one a file doesn't have is no error.
    ListPatch {
        set: BTreeMap<String, String>,
        delete: Vec<String>,
    },
    /// Grants: whole-list replace (no per-grant merge semantics).
    ReplaceGrants {
        grants: Vec<PropertyGrant>,
    },
}

/// Everything the Properties dialog changes about a file. The filesystem
/// applies it whole (`Vfs::apply_properties`), since only it knows which
/// change gets in the way of which.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PropertyChange {
    /// Mode bits to force on; those in neither mask stay as each file has
    /// them.
    pub mode_set: u32,
    /// Mode bits to force off.
    pub mode_clear: u32,
    pub owner: Option<UserGroup>,
    pub group: Option<UserGroup>,
    /// Times in Unix milliseconds.
    pub modified: Option<i64>,
    pub accessed: Option<i64>,
    pub created: Option<i64>,
    /// Edits to the property sheet.
    pub sheet: PropertyPatch,
}

impl PropertyChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The part of `change` that isn't the sheet, through `set_metadata` and
/// `write_attribute`.
pub async fn apply_fixed_part<V: Vfs + ?Sized>(
    vfs: &V,
    path: &Path,
    change: &PropertyChange,
) -> Result<(), Error> {
    let time = |ms: Option<i64>| {
        ms.map(|ms| from_unix(ms).ok_or_else(|| Error::custom("the time is out of range")))
            .transpose()
    };
    let mut meta = VfsMetadata {
        atime: time(change.accessed)?,
        mtime: time(change.modified)?,
        created: time(change.created)?,
        ..Default::default()
    };

    // Read before the owner changes, which drops set-UID and set-GID.
    if change.mode_set != 0 || change.mode_clear != 0 {
        let file = vfs.file_info(path, false).await?;
        // A link's own mode is fixed or meaningless; its target is changed
        // as itself, if it's selected.
        if !file.is_symlink() {
            let mode = file.mode.ok_or_else(Error::not_supported)?;
            meta.permissions = Some((mode.0 | change.mode_set) & !change.mode_clear);
        }
    }

    match &change.owner {
        Some(UserGroup::Name(name)) => {
            vfs.write_attribute(path, &Attribute::OwnerName(name.clone()))
                .await?
        }
        Some(UserGroup::Id(id)) => meta.uid = Some(*id),
        None => {}
    }
    match &change.group {
        Some(UserGroup::Name(name)) => {
            vfs.write_attribute(path, &Attribute::GroupName(name.clone()))
                .await?
        }
        Some(UserGroup::Id(id)) => meta.gid = Some(*id),
        None => {}
    }

    if meta == VfsMetadata::default() {
        return Ok(());
    }
    vfs.set_metadata(path, &meta).await
}

// ---------------------------------------------------------------------------
// Folding — merge per-path sheets into one multi-selection sheet
// ---------------------------------------------------------------------------

/// Folds a selection's sheets into one, as they come in.
///
/// Structure (groups/fields) is intersected by key across all sheets;
/// per-kind value fold: equal → shown, differing → `None` (mixed). Lists
/// fold per row over the union of rows. Grant lists are compared whole. A
/// field is editable only if editable in every sheet.
#[derive(Default)]
pub struct SheetFold {
    folded: Option<PropertySheet>,
    unreadable: u32,
    error: Option<Error>,
}

impl SheetFold {
    pub fn add(&mut self, sheet: Result<PropertySheet, Error>) {
        match sheet {
            Ok(sheet) => {
                self.folded = Some(match self.folded.take() {
                    Some(folded) => fold_pair(folded, sheet),
                    None => sheet,
                });
            }
            Err(e) => {
                self.unreadable += 1;
                self.error = Some(e);
            }
        }
    }

    /// An error only if no file could be read.
    pub fn finish(self) -> Result<PropertySheet, Error> {
        let mut sheet = match (self.folded, self.error) {
            (Some(sheet), _) => sheet,
            (None, Some(e)) => return Err(e),
            (None, None) => return Ok(PropertySheet::default()),
        };
        sheet.unreadable = self.unreadable;
        if self.unreadable > 0 {
            for field in sheet.groups.iter_mut().flat_map(|g| &mut g.fields) {
                field.value.make_mixed();
            }
        }
        Ok(sheet)
    }
}

impl PropertyFieldValue {
    fn make_mixed(&mut self) {
        match self {
            Self::Text { value } | Self::Choice { value, .. } => *value = None,
            Self::Flag { value } => *value = None,
            Self::List { rows, .. } => rows.iter_mut().for_each(|r| r.value = None),
            Self::Tags { tags } => tags.iter_mut().for_each(|t| t.on_all = false),
            Self::Grants { value, .. } => *value = None,
        }
    }
}

fn fold_pair(folded: PropertySheet, mut other: PropertySheet) -> PropertySheet {
    let mut take = |label: &str, key: &str| -> Option<PropertyField> {
        let group = other.groups.iter_mut().find(|g| g.label == label)?;
        let at = group.fields.iter().position(|f| f.key == key)?;
        Some(group.fields.swap_remove(at))
    };
    let mut groups = folded.groups;
    for group in &mut groups {
        let label = &group.label;
        // A field missing from either sheet, or of another kind there, is
        // dropped.
        group.fields = std::mem::take(&mut group.fields)
            .into_iter()
            .filter_map(|field| {
                let other = take(label, &field.key)?;
                fold_field(field, other)
            })
            .collect();
    }
    groups.retain(|g| !g.fields.is_empty());
    PropertySheet { groups, ..folded }
}

fn same<T: PartialEq>(a: Option<T>, b: Option<T>) -> Option<T> {
    if a == b { a } else { None }
}

fn fold_rows(mut rows: Vec<PropertyRow>, mut other: Vec<PropertyRow>) -> Vec<PropertyRow> {
    for row in &mut rows {
        match other.iter().position(|o| o.key == row.key) {
            Some(at) => {
                let o = other.remove(at);
                row.value = same(row.value.take(), o.value);
                row.editable &= o.editable;
                row.removable &= o.removable;
            }
            // On part of the selection.
            None => row.value = None,
        }
    }
    rows.extend(
        other
            .into_iter()
            .map(|row| PropertyRow { value: None, ..row }),
    );
    rows
}

fn fold_tags(mut tags: Vec<PropertyTag>, mut other: Vec<PropertyTag>) -> Vec<PropertyTag> {
    for tag in &mut tags {
        match other.iter().position(|o| o.name == tag.name) {
            Some(at) => {
                let o = other.remove(at);
                tag.color = same(tag.color, o.color);
                tag.on_all &= o.on_all;
            }
            None => tag.on_all = false,
        }
    }
    tags.extend(other.into_iter().map(|tag| PropertyTag {
        on_all: false,
        ..tag
    }));
    tags
}

fn fold_field(field: PropertyField, other: PropertyField) -> Option<PropertyField> {
    use PropertyFieldValue::*;
    let value = match (field.value, other.value) {
        (Text { value: a }, Text { value: b }) => Text { value: same(a, b) },
        (Choice { choices, value: a }, Choice { value: b, .. }) => Choice {
            choices,
            value: same(a, b),
        },
        (Flag { value: a }, Flag { value: b }) => Flag { value: same(a, b) },
        (
            List { rows, add: a },
            List {
                rows: other,
                add: b,
            },
        ) => List {
            rows: fold_rows(rows, other),
            add: if a == b { a } else { None },
        },
        (Tags { tags }, Tags { tags: other }) => Tags {
            tags: fold_tags(tags, other),
        },
        (
            Grants {
                permission_choices,
                value: a,
            },
            Grants { value: b, .. },
        ) => Grants {
            permission_choices,
            value: same(a, b),
        },
        _ => return None,
    };
    Some(PropertyField {
        value,
        editable: field.editable && other.editable,
        ..field
    })
}

/// Single-value editable text field.
pub fn text_field(key: &str, label: &str, value: &str) -> PropertyField {
    PropertyField {
        key: key.to_string(),
        label: label.to_string(),
        value: PropertyFieldValue::Text {
            value: Some(value.to_string()),
        },
        editable: true,
        write_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_field(key: &str, value: &str) -> PropertyField {
        PropertyField {
            key: key.to_string(),
            label: key.to_string(),
            value: PropertyFieldValue::Text {
                value: Some(value.to_string()),
            },
            editable: true,
            write_only: false,
        }
    }

    fn list_field(key: &str, rows: &[(&str, &str)]) -> PropertyField {
        PropertyField {
            key: key.to_string(),
            label: key.to_string(),
            value: PropertyFieldValue::List {
                rows: rows
                    .iter()
                    .map(|(key, value)| PropertyRow {
                        key: key.to_string(),
                        label: key.to_string(),
                        value: Some(value.to_string().into()),
                        editable: true,
                        removable: true,
                    })
                    .collect(),
                add: Some("key".to_string()),
            },
            editable: true,
            write_only: false,
        }
    }

    fn sheet(fields: Vec<PropertyField>) -> PropertySheet {
        PropertySheet {
            groups: vec![PropertyGroup {
                tab: None,
                label: "G".to_string(),
                fields,
            }],
            ..Default::default()
        }
    }

    fn fold_sheets(sheets: &[PropertySheet]) -> PropertySheet {
        let mut fold = SheetFold::default();
        for sheet in sheets {
            fold.add(Ok(sheet.clone()));
        }
        fold.finish().unwrap()
    }

    fn flag_field(key: &str, value: bool) -> PropertyField {
        PropertyField {
            value: PropertyFieldValue::Flag { value: Some(value) },
            ..text_field(key, "")
        }
    }

    fn flags(sheet: &PropertySheet) -> Vec<Option<bool>> {
        sheet.groups[0]
            .fields
            .iter()
            .map(|f| match f.value {
                PropertyFieldValue::Flag { value } => value,
                _ => panic!("expected a flag"),
            })
            .collect()
    }

    #[test]
    fn fold_flags() {
        let of = |a, b, c| {
            sheet(vec![
                flag_field("a", a),
                flag_field("b", b),
                flag_field("c", c),
            ])
        };
        // Mixed stays mixed, whatever comes after.
        let folded = fold_sheets(&[
            of(true, false, true),
            of(true, false, false),
            of(true, false, true),
        ]);
        assert_eq!(flags(&folded), [Some(true), Some(false), None]);
    }

    #[test]
    fn an_unreadable_file_makes_every_value_mixed() {
        let mut fold = SheetFold::default();
        fold.add(Ok(sheet(vec![flag_field("a", true)])));
        fold.add(Err(Error::custom("denied")));
        let folded = fold.finish().unwrap();
        assert_eq!((flags(&folded), folded.unreadable), (vec![None], 1));

        let mut fold = SheetFold::default();
        fold.add(Err(Error::custom("denied")));
        assert_eq!(fold.finish().unwrap_err().message, "denied");
    }

    #[test]
    fn fold_equal_and_mixed_text() {
        let folded = fold_sheets(&[
            sheet(vec![text_field("a", "same"), text_field("b", "one")]),
            sheet(vec![text_field("a", "same"), text_field("b", "two")]),
        ]);
        let fields = &folded.groups[0].fields;
        assert_eq!(
            fields[0].value,
            PropertyFieldValue::Text {
                value: Some("same".to_string())
            }
        );
        assert_eq!(fields[1].value, PropertyFieldValue::Text { value: None });
    }

    #[test]
    fn a_list_folds_per_row() {
        let rows = |sheet: PropertySheet| match &sheet.groups[0].fields[0].value {
            PropertyFieldValue::List { rows, .. } => rows
                .iter()
                .map(|r| (r.key.clone(), r.value.clone()))
                .collect::<Vec<_>>(),
            _ => panic!("expected a list"),
        };
        let row =
            |key: &str, value: Option<&str>| (key.to_string(), value.map(|v| v.to_string().into()));

        let folded = fold_sheets(&[
            sheet(vec![list_field(
                "m",
                &[("same", "v"), ("differs", "x"), ("first", "v")],
            )]),
            sheet(vec![list_field(
                "m",
                &[("last", "v"), ("differs", "y"), ("same", "v")],
            )]),
        ]);
        assert_eq!(
            rows(folded),
            [
                row("same", Some("v")),
                row("differs", None),
                row("first", None),
                row("last", None)
            ]
        );
    }

    #[test]
    fn a_tag_folds_to_whether_all_have_it() {
        let tags = |names: &[(&str, Option<TagColor>)]| {
            let mut field = list_field("t", &[]);
            let tags = names.iter().map(|(name, color)| PropertyTag {
                name: name.to_string(),
                color: *color,
                on_all: true,
            });
            field.value = PropertyFieldValue::Tags {
                tags: tags.collect(),
            };
            sheet(vec![field])
        };
        let red = Some(TagColor::Red);
        let folded = fold_sheets(&[
            tags(&[("a", red), ("b", None)]),
            tags(&[("c", red), ("a", red)]),
        ]);
        let PropertyFieldValue::Tags { tags } = &folded.groups[0].fields[0].value else {
            panic!("expected tags");
        };
        let tags: Vec<_> = tags
            .iter()
            .map(|t| (t.name.as_str(), t.color, t.on_all))
            .collect();
        assert_eq!(
            tags,
            [("a", red, true), ("b", None, false), ("c", red, false)]
        );
    }

    #[test]
    fn a_row_is_editable_where_every_file_lets_it_be() {
        let mut fixed = list_field("m", &[("k", "v")]);
        let PropertyFieldValue::List { rows, add, .. } = &mut fixed.value else {
            unreachable!()
        };
        (rows[0].editable, rows[0].removable, *add) = (false, false, None);
        let folded = fold_sheets(&[
            sheet(vec![list_field("m", &[("k", "v")])]),
            sheet(vec![fixed.clone()]),
        ]);
        assert_eq!(folded.groups[0].fields[0].value, fixed.value);
    }

    #[test]
    fn fold_drops_fields_missing_in_any_sheet() {
        let folded = fold_sheets(&[
            sheet(vec![text_field("a", "v"), text_field("b", "v")]),
            sheet(vec![text_field("a", "v")]),
        ]);
        let fields = &folded.groups[0].fields;
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].key, "a");
    }

    #[test]
    fn fold_single_sheet_is_identity() {
        let s = sheet(vec![text_field("a", "v")]);
        assert_eq!(fold_sheets(std::slice::from_ref(&s)), s);
    }

    #[test]
    fn fold_editable_requires_all() {
        let mut ro = text_field("a", "v");
        ro.editable = false;
        let folded = fold_sheets(&[sheet(vec![text_field("a", "v")]), sheet(vec![ro])]);
        assert!(!folded.groups[0].fields[0].editable);
    }
}
