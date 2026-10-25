use std::path::PathBuf;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::core::HSTRING;

use super::{ICON_SIZE, Peer, png, png_data_url};

/// Name and where it installs: an environment variable naming a folder,
/// and the executable's path under it.
const FILE_MANAGERS: &[(&str, &[(&str, &str)])] = &[
    ("Explorer", &[("SystemRoot", "explorer.exe")]),
    (
        "Total Commander",
        &[
            ("SystemDrive", r"totalcmd\TOTALCMD64.EXE"),
            ("SystemDrive", r"totalcmd\TOTALCMD.EXE"),
            ("ProgramFiles", r"totalcmd\TOTALCMD64.EXE"),
        ],
    ),
    (
        "Directory Opus",
        &[("ProgramFiles", r"GPSoftware\Directory Opus\dopus.exe")],
    ),
    (
        "Double Commander",
        &[("ProgramFiles", r"Double Commander\doublecmd.exe")],
    ),
    (
        "FreeCommander",
        &[
            ("ProgramFiles", r"FreeCommander XE\FreeCommander.exe"),
            ("ProgramFiles(x86)", r"FreeCommander XE\FreeCommander.exe"),
        ],
    ),
    (
        "XYplorer",
        &[
            ("ProgramFiles", r"XYplorer\XYplorer.exe"),
            ("ProgramFiles(x86)", r"XYplorer\XYplorer.exe"),
        ],
    ),
    (
        "OneCommander",
        &[("LOCALAPPDATA", r"OneCommander\OneCommander.exe")],
    ),
    ("Far Manager", &[("ProgramFiles", r"Far Manager\Far.exe")]),
];

pub fn peers() -> Vec<Peer> {
    FILE_MANAGERS
        .iter()
        .filter_map(|&(name, places)| {
            let exe = places.iter().find_map(|&(var, path)| {
                let mut dir = PathBuf::from(std::env::var_os(var)?);
                // `SystemDrive` is `C:`, which joins as drive-relative.
                if var == "SystemDrive" {
                    dir.push("\\");
                }
                Some(dir.join(path)).filter(|exe| exe.is_file())
            })?;
            let (width, height, rgba) = icon(&HSTRING::from(exe.as_os_str()))?;
            Some(Peer {
                name: name.into(),
                icon: png_data_url(&png(width, height, &rgba)),
            })
        })
        .collect()
}

/// The shell's icon for `path`, as straight RGBA.
fn icon(path: &HSTRING) -> Option<(u32, u32, Vec<u8>)> {
    let size = SIZE {
        cx: ICON_SIZE as i32,
        cy: ICON_SIZE as i32,
    };
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(path, None).ok()?;
        let bitmap = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let pixels = pixels(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        pixels
    }
}

unsafe fn pixels(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut header = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut header).cast()),
        )
    };
    if read == 0 {
        return None;
    }
    let (width, height) = (header.bmWidth, header.bmHeight.abs());
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Top-down rows.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let lines = unsafe {
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        lines
    };
    if lines == 0 {
        return None;
    }
    // Premultiplied BGRA, as the shell hands images out, to straight RGBA.
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Some((width as u32, height as u32, bgra))
}
