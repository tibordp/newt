use gio::prelude::*;
use gtk::prelude::*;

use super::{ICON_SIZE, Peer, png_data_url};

/// Name and desktop file ids, as distributions spell them.
const FILE_MANAGERS: &[(&str, &[&str])] = &[
    ("Nautilus", &["org.gnome.Nautilus.desktop"]),
    ("Dolphin", &["org.kde.dolphin.desktop"]),
    (
        "Thunar",
        &[
            "thunar.desktop",
            "org.xfce.thunar.desktop",
            "Thunar.desktop",
        ],
    ),
    ("Nemo", &["nemo.desktop"]),
    ("Caja", &["caja.desktop", "caja-browser.desktop"]),
    ("PCManFM", &["pcmanfm.desktop", "pcmanfm-qt.desktop"]),
    ("Konqueror", &["org.kde.konqueror.desktop"]),
    ("Krusader", &["org.kde.krusader.desktop"]),
    ("Double Commander", &["doublecmd.desktop"]),
    ("Midnight Commander", &["mc.desktop"]),
    ("COSMIC Files", &["com.system76.CosmicFiles.desktop"]),
];

/// Each one's `Icon=`, as the GTK icon theme draws it.
pub fn peers() -> Vec<Peer> {
    let Some(theme) = gtk::IconTheme::default() else {
        return Vec::new();
    };
    FILE_MANAGERS
        .iter()
        .filter_map(|&(name, ids)| {
            let app = ids
                .iter()
                .find_map(|id| gio_unix::DesktopAppInfo::new(id))?;
            let png = theme
                .lookup_by_gicon(
                    &app.icon()?,
                    ICON_SIZE as i32,
                    gtk::IconLookupFlags::FORCE_SIZE,
                )?
                .load_icon()
                .ok()?
                .save_to_bufferv("png", &[])
                .ok()?;
            Some(Peer {
                name: name.into(),
                icon: png_data_url(&png),
            })
        })
        .collect()
}
