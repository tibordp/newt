//! Finder tags.

use std::fs::Metadata;
use std::path::Path;

use newt_common::Error;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSArray, NSString, NSURLTagNamesKey};

use super::RowChange;
use super::url::Url;
use crate::vfs::properties::{PropertyFieldValue, PropertyTag, TagColor};

/// Holds a property list of strings, each a tag's name and, after a line
/// break, the number of its color.
pub(super) const XATTR: &str = "com.apple.metadata:_kMDItemUserTags";

/// The colors, by number from 1, under the names of Finder's own tags.
pub(super) const COLORS: [(&str, TagColor); 7] = [
    ("Gray", TagColor::Gray),
    ("Green", TagColor::Green),
    ("Purple", TagColor::Purple),
    ("Blue", TagColor::Blue),
    ("Yellow", TagColor::Yellow),
    ("Red", TagColor::Red),
    ("Orange", TagColor::Orange),
];

/// The color of a number, 0 being none.
pub(super) fn color(number: usize) -> Option<TagColor> {
    COLORS.get(number.checked_sub(1)?).map(|(_, color)| *color)
}

struct Tag {
    name: String,
    color: usize,
}

fn tags(path: &Path) -> Result<Vec<Tag>, Error> {
    let Some(value) = xattr::get(path, XATTR)? else {
        return Ok(Vec::new());
    };
    let entries: Vec<String> =
        plist::from_bytes(&value).map_err(|e| Error::custom(e.to_string()))?;
    Ok(entries
        .into_iter()
        .map(|entry| {
            let (name, color) = entry.split_once('\n').unwrap_or((&entry, ""));
            Tag {
                name: name.to_string(),
                color: color.parse().unwrap_or(0),
            }
        })
        .collect())
}

pub(super) fn read(path: &Path, meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    if meta.is_symlink() {
        return Ok(None);
    }
    let tags = tags(path)?
        .into_iter()
        .map(|tag| PropertyTag {
            name: tag.name,
            color: color(tag.color),
            on_all: true,
        })
        .collect();
    Ok(Some(PropertyFieldValue::Tags { tags }))
}

pub(super) fn apply(path: &Path, change: &RowChange) -> Result<(), Error> {
    // Foundation would tag the link's target.
    if (change.set.is_empty() && change.delete.is_empty())
        || std::fs::symlink_metadata(path)?.is_symlink()
    {
        return Ok(());
    }
    let mut tags = tags(path)?;
    tags.retain(|tag| !change.delete.contains(&tag.name));
    for name in change.set.keys() {
        if !tags.iter().any(|tag| tag.name == *name) {
            tags.push(Tag {
                name: name.clone(),
                color: COLORS
                    .iter()
                    .position(|(own, _)| own == name)
                    .map_or(0, |at| at + 1),
            });
        }
    }

    // Foundation keeps Finder's older color label in step, which goes on
    // showing otherwise, but drops the colors of tags that aren't Finder's
    // own. So the attribute is written once more, with them.
    autoreleasepool(|_| set_names(path, &tags))?;
    if tags.iter().any(|tag| tag.color != 0) {
        let entries: Vec<_> = tags
            .iter()
            .map(|tag| format!("{}\n{}", tag.name, tag.color))
            .collect();
        let mut value = Vec::new();
        plist::to_writer_binary(&mut value, &entries).map_err(|e| Error::custom(e.to_string()))?;
        xattr::set(path, XATTR, &value)?;
    }
    Ok(())
}

fn set_names(path: &Path, tags: &[Tag]) -> Result<(), Error> {
    let url = Url::new(path).ok_or_else(|| Error::custom("path contains a NUL byte"))?;
    let names: Vec<_> = tags
        .iter()
        .map(|tag| NSString::from_str(&tag.name))
        .collect();
    let names = NSArray::from_retained_slice(&names);
    // SAFETY: an array of strings is what the key takes.
    unsafe {
        url.0
            .setResourceValue_forKey_error(Some(&names), NSURLTagNamesKey)
    }
    .map_err(|e| Error::custom(e.localizedDescription().to_string()))
}
