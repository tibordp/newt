//! What Foundation knows about a file.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDate, NSNumber, NSString, NSURL, NSURLResourceKey};

pub(super) struct Url(pub(super) Retained<NSURL>);

/// The keys are to be Foundation's own.
impl Url {
    /// `None` for a path with a NUL.
    pub(super) fn new(path: &Path) -> Option<Self> {
        let raw = CString::new(path.as_os_str().as_bytes()).ok()?;
        let raw = NonNull::new(raw.as_ptr().cast_mut()).expect("a CString is never null");
        // SAFETY: `raw` is a NUL-terminated path that outlives the call.
        Some(Self(unsafe {
            NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(raw, false, None)
        }))
    }

    unsafe fn value(&self, key: &NSURLResourceKey) -> Option<Retained<AnyObject>> {
        let mut value = None;
        // SAFETY: as the caller promises.
        unsafe { self.0.getResourceValue_forKey_error(&mut value, key) }.ok()?;
        value
    }

    pub(super) unsafe fn text(&self, key: &NSURLResourceKey) -> Option<String> {
        // SAFETY: as the caller promises.
        let value = unsafe { self.value(key) }?;
        Some(value.downcast::<NSString>().ok()?.to_string())
    }

    /// In milliseconds since the Unix epoch.
    pub(super) unsafe fn time(&self, key: &NSURLResourceKey) -> Option<i64> {
        // SAFETY: as the caller promises.
        let value = unsafe { self.value(key) }?;
        let seconds = value.downcast::<NSDate>().ok()?.timeIntervalSince1970();
        Some((seconds * 1000.0) as i64)
    }

    pub(super) unsafe fn flag(&self, key: &NSURLResourceKey) -> Option<bool> {
        // SAFETY: as the caller promises.
        let value = unsafe { self.value(key) }?;
        Some(value.downcast::<NSNumber>().ok()?.as_bool())
    }
}
