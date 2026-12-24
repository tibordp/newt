//! Alternate streams: Windows's named ones, macOS's resource fork. They can
//! be removed, not edited.

use std::fs::Metadata;
use std::path::Path;

use newt_common::Error;

use super::RowChange;
use crate::vfs::attributes::{Attribute, AttributeKind, NamedStream};
use crate::vfs::local_attributes;
use crate::vfs::properties::{PropertyFieldValue, PropertyRow, RowValue};

fn streams(path: &Path) -> Result<Vec<NamedStream>, Error> {
    match local_attributes::read(path, AttributeKind::Streams)? {
        Some(Attribute::Streams(streams)) => Ok(streams),
        _ => Ok(Vec::new()),
    }
}

pub(super) fn read(path: &Path, _meta: &Metadata) -> Result<Option<PropertyFieldValue>, Error> {
    let rows = streams(path)?
        .into_iter()
        .map(|stream| {
            let (label, value) = os::describe(&stream);
            PropertyRow {
                key: stream.name,
                label,
                value: Some(value),
                editable: false,
                removable: true,
            }
        })
        .collect();
    Ok(Some(PropertyFieldValue::List { rows, add: None }))
}

pub(super) fn apply(path: &Path, change: &RowChange) -> Result<(), Error> {
    if change.delete.is_empty() {
        return Ok(());
    }
    for stream in streams(path)? {
        if change.delete.contains(&stream.name) {
            os::remove(path, &stream)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    pub(super) fn describe(stream: &NamedStream) -> (String, RowValue) {
        ("Resource fork".to_string(), RowValue::Size(stream.size))
    }

    pub(super) fn remove(path: &Path, stream: &NamedStream) -> Result<(), Error> {
        Ok(xattr::remove(path, &stream.name)?)
    }
}

#[cfg(windows)]
mod os {
    use super::*;

    pub(super) fn describe(stream: &NamedStream) -> (String, RowValue) {
        // `:name:$DATA`
        let name = stream.name.trim_start_matches(':');
        let name = name.strip_suffix(":$DATA").unwrap_or(name);
        if name == "Zone.Identifier"
            && stream.size <= 64 * 1024
            && let Ok(content) = std::fs::read(stream.path.to_native())
            && let Some(origin) = origin(&String::from_utf8_lossy(&content))
        {
            return ("Mark of the Web".to_string(), origin.into());
        }
        (name.to_string(), RowValue::Size(stream.size))
    }

    pub(super) fn remove(_path: &Path, stream: &NamedStream) -> Result<(), Error> {
        Ok(std::fs::remove_file(stream.path.to_native())?)
    }
}

/// Where a `Zone.Identifier` stream says a file is from.
#[cfg(any(windows, test))]
fn origin(content: &str) -> Option<String> {
    let value = |key: &str| {
        content.lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim() == key && !v.trim().is_empty()).then(|| v.trim().to_string())
        })
    };
    let zone = match value("ZoneId")?.as_str() {
        "0" => "This computer".to_string(),
        "1" => "Local network".to_string(),
        "2" => "Trusted sites".to_string(),
        "3" => "Internet".to_string(),
        "4" => "Restricted sites".to_string(),
        other => format!("Zone {other}"),
    };
    Some(
        match value("HostUrl")
            .filter(|url| url != "about:internet")
            .or_else(|| value("ReferrerUrl"))
        {
            Some(url) => format!("{zone}: {url}"),
            None => zone,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::origin;

    #[test]
    fn a_zone_says_where_a_file_is_from() {
        let zone = |content| origin(content).unwrap_or_default();
        assert_eq!(zone("[ZoneTransfer]\r\nZoneId=3\r\n"), "Internet");
        assert_eq!(
            zone(
                "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://a.example/\r\nHostUrl=https://a.example/f?x=1\r\n"
            ),
            "Internet: https://a.example/f?x=1"
        );
        assert_eq!(
            zone("[ZoneTransfer]\nZoneId=3\nHostUrl=about:internet\n"),
            "Internet"
        );
        assert_eq!(origin("nothing"), None);
    }
}
