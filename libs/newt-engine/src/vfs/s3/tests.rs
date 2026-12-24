use crate::vfs::{DisplayPathPriority, VfsDescriptor};
use newt_common::path::PathBuf;

use super::S3VfsDescriptor;

// ---------------------------------------------------------------------------
// S3VfsDescriptor — try_parse_display_path
// ---------------------------------------------------------------------------

fn unscoped() -> S3VfsDescriptor {
    S3VfsDescriptor { bucket: None }
}

fn scoped(bucket: &str) -> S3VfsDescriptor {
    S3VfsDescriptor {
        bucket: Some(bucket.to_string()),
    }
}

fn pb(s: &str) -> PathBuf {
    PathBuf::from_wire_str(s)
}

#[test]
fn s3_unscoped_matches_any_s3_path() {
    let desc = unscoped();

    let m = desc
        .try_parse_display_path("s3://my-bucket/some/key")
        .unwrap();
    assert_eq!(m.path, pb("/my-bucket/some/key"));
    assert_eq!(m.priority, DisplayPathPriority::Generic);
}

#[test]
fn s3_unscoped_root() {
    let desc = unscoped();
    let m = desc.try_parse_display_path("s3://").unwrap();
    assert!(m.path.is_root());
    assert_eq!(m.priority, DisplayPathPriority::Generic);
}

#[test]
fn s3_scoped_exact_match() {
    let desc = scoped("my-bucket");

    let m = desc
        .try_parse_display_path("s3://my-bucket/some/key")
        .unwrap();
    assert_eq!(m.path, pb("/some/key"));
    assert_eq!(m.priority, DisplayPathPriority::Exact);
}

#[test]
fn s3_scoped_bucket_root_with_slash() {
    let desc = scoped("my-bucket");
    let m = desc.try_parse_display_path("s3://my-bucket/").unwrap();
    assert!(m.path.is_root());
}

#[test]
fn s3_scoped_bucket_root_without_slash() {
    let desc = scoped("my-bucket");
    let m = desc.try_parse_display_path("s3://my-bucket").unwrap();
    assert!(m.path.is_root());
}

#[test]
fn s3_scoped_does_not_match_different_bucket() {
    let desc = scoped("my-bucket");

    // "other-bucket" should not match a mount for "my-bucket"
    let result = desc.try_parse_display_path("s3://other-bucket/key");
    assert!(result.is_none());
}

#[test]
fn s3_non_s3_url_returns_none() {
    let desc = unscoped();
    assert!(desc.try_parse_display_path("/home/user").is_none());
    assert!(desc.try_parse_display_path("sftp://host/path").is_none());
}

// ---------------------------------------------------------------------------
// S3VfsDescriptor — format_path
// ---------------------------------------------------------------------------

#[test]
fn s3_format_path_scoped_root() {
    let desc = scoped("my-bucket");
    assert_eq!(desc.format_path(&PathBuf::root()), "s3://my-bucket/");
}

#[test]
fn s3_format_path_scoped_key() {
    let desc = scoped("my-bucket");
    assert_eq!(
        desc.format_path(&pb("/some/key")),
        "s3://my-bucket/some/key"
    );
}

#[test]
fn s3_format_path_unscoped_root() {
    let desc = unscoped();
    assert_eq!(desc.format_path(&PathBuf::root()), "s3://");
}

#[test]
fn s3_format_path_unscoped_bucket() {
    let desc = unscoped();
    assert_eq!(desc.format_path(&pb("/bucket/key")), "s3://bucket/key");
}

// ---------------------------------------------------------------------------
// S3VfsDescriptor — breadcrumbs
// ---------------------------------------------------------------------------

#[test]
fn s3_breadcrumbs_scoped_root() {
    let desc = scoped("my-bucket");
    let crumbs = desc.breadcrumbs(&PathBuf::root());
    assert_eq!(crumbs.len(), 1);
    assert_eq!(crumbs[0].label, "s3://my-bucket/");
    assert_eq!(crumbs[0].nav_path, "/");
}

#[test]
fn s3_breadcrumbs_scoped_nested() {
    let desc = scoped("my-bucket");
    let crumbs = desc.breadcrumbs(&pb("/a/b/c"));
    assert_eq!(crumbs.len(), 4); // root + a/ + b/ + c
    assert_eq!(crumbs[0].label, "s3://my-bucket/");
    assert_eq!(crumbs[1].label, "a/");
    assert_eq!(crumbs[1].nav_path, "/a");
    assert_eq!(crumbs[2].label, "b/");
    assert_eq!(crumbs[2].nav_path, "/a/b");
    assert_eq!(crumbs[3].label, "c");
    assert_eq!(crumbs[3].nav_path, "/a/b/c");
}

#[test]
fn s3_breadcrumbs_unscoped_root() {
    let desc = unscoped();
    let crumbs = desc.breadcrumbs(&PathBuf::root());
    assert_eq!(crumbs.len(), 1);
    assert_eq!(crumbs[0].label, "s3://");
}

// ---------------------------------------------------------------------------
// Archive — breadcrumbs and display path
// ---------------------------------------------------------------------------

#[test]
fn copy_source_percent_encodes_the_key_but_not_its_slashes() {
    use super::copy_source;
    assert_eq!(copy_source("b", "dir/plain.txt"), "b/dir/plain.txt");
    assert_eq!(copy_source("b", "100%.txt"), "b/100%25.txt");
    assert_eq!(copy_source("b", "a+b c.txt"), "b/a%2Bb%20c.txt");
    assert_eq!(copy_source("b", "q?versionId=x"), "b/q%3FversionId%3Dx");
    assert_eq!(copy_source("b", "π/ü.txt"), "b/%CF%80/%C3%BC.txt");
}
