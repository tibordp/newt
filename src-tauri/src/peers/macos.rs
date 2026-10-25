use objc2::AllocAnyThread;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace,
    NSGraphicsContext, NSImage, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::{ICON_SIZE, Peer, png_data_url};

/// Name and bundle identifiers, older ones after.
const FILE_MANAGERS: &[(&str, &[&str])] = &[
    ("Finder", &["com.apple.finder"]),
    (
        "ForkLift",
        &["com.binarynights.forklift4", "com.binarynights.ForkLift-3"],
    ),
    ("Marta", &["org.yanex.marta"]),
    ("Commander One", &["com.eltima.cmd1", "com.eltima.cmd1.pro"]),
    ("Path Finder", &["com.cocoatech.PathFinder"]),
    ("Nimble Commander", &["info.filesmanager.Files"]),
    ("Double Commander", &["com.company.doublecommander"]),
];

pub fn peers() -> Vec<Peer> {
    let workspace = NSWorkspace::sharedWorkspace();
    FILE_MANAGERS
        .iter()
        .filter_map(|&(name, bundle_ids)| {
            let url = bundle_ids.iter().find_map(|id| {
                workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(id))
            })?;
            let path = url.path()?;
            let icon = workspace.iconForFile(&path);
            Some(Peer {
                name: name.into(),
                icon: png_data_url(&render(&icon)?),
            })
        })
        .collect()
}

/// `image` drawn into an `ICON_SIZE` square, as PNG.
fn render(image: &NSImage) -> Option<Vec<u8>> {
    let edge = ICON_SIZE as isize;
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            edge,
            edge,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let size = f64::from(ICON_SIZE);
    image.drawInRect_fromRect_operation_fraction(
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size, size)),
        NSRect::ZERO,
        NSCompositingOperation::SourceOver,
        1.0,
    );
    NSGraphicsContext::restoreGraphicsState_class();
    let png = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    #[test]
    fn finder_is_always_on_the_menu() {
        let peers = super::peers();
        let finder = peers.iter().find(|p| p.name == "Finder").unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(finder.icon.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
