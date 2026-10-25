//! The other file managers installed on this computer, with their icons,
//! for the About box. Nothing here is bundled: one that isn't installed is
//! simply left out.

// This is the only place where you get to see native icons.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

use base64::Engine;

use crate::common::Error;

/// Another file manager.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct Peer {
    pub name: String,
    /// Its application icon, as a data URL.
    pub icon: String,
}

/// The edge, in pixels, of the square the icons are rendered into.
const ICON_SIZE: u32 = 128;

fn png_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// `rgba` (straight alpha, rows top-down) as a PNG: uncompressed, which
/// the icons are small enough not to mind, so it needs no deflate.
#[cfg(any(windows, test))]
fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }

    // Each row behind a filter byte of 0 (none).
    let raw: Vec<u8> = rgba
        .chunks_exact(width as usize * 4)
        .flat_map(|row| std::iter::once(0).chain(row.iter().copied()))
        .collect();
    // A zlib stream of stored deflate blocks, 65535 bytes at most each.
    let mut zlib = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff);
    let count = blocks.len();
    for (i, block) in blocks.enumerate() {
        zlib.push(u8::from(i + 1 == count));
        let len = block.len() as u16;
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(block);
    }
    zlib.extend(adler32(&raw).to_be_bytes());

    let mut header = Vec::with_capacity(13);
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    // 8 bits a channel, RGBA, deflate, adaptive filtering, no interlace.
    header.extend([8, 6, 0, 0, 0]);

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(any(windows, test))]
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[cfg(any(windows, test))]
fn adler32(bytes: &[u8]) -> u32 {
    let (a, b) = bytes.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    (b << 16) | a
}

/// The file managers installed here, with their icons. The lookups are the
/// platform UI toolkit's, so they run on the main thread.
#[tauri::command]
#[specta::specta]
pub async fn peer_icons(app: tauri::AppHandle) -> Result<Vec<Peer>, Error> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(platform::peers());
    })
    .map_err(|e| Error::Custom(format!("run_on_main_thread: {e}")))?;
    rx.await
        .map_err(|_| Error::Custom("the icon lookup was dropped".into()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksums_match_their_reference_values() {
        assert_eq!(super::crc32(b"IEND"), 0xae42_6082);
        assert_eq!(super::adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn a_png_spans_several_stored_blocks() {
        let png = super::png(200, 200, &vec![0x7f; 200 * 200 * 4]);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]));
    }
}
