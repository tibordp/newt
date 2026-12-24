use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Platform;

/// User-facing preferences that can be set in settings.toml.
///
/// Serde defaults ensure every field has a compiled-in default. The JSON Schema
/// is derived via `schemars` so the frontend settings editor can be generated
/// automatically.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct AppPreferences {
    #[serde(default)]
    #[schemars(title = "Appearance")]
    pub appearance: AppearancePreferences,
    #[serde(default)]
    #[schemars(title = "Behavior")]
    pub behavior: BehaviorPreferences,
    #[serde(default)]
    #[schemars(title = "Enrichers")]
    pub enrichers: EnricherPreferences,
    #[serde(default)]
    #[schemars(title = "Archives")]
    pub archives: ArchivePreferences,
    #[serde(default)]
    #[schemars(title = "Hot Paths")]
    pub hot_paths: HotPathsPreferences,
    #[serde(default)]
    #[schemars(title = "Go to File")]
    pub quick_open: QuickOpenPreferences,
    #[serde(default)]
    #[schemars(title = "Environment")]
    pub environment: EnvironmentPreferences,
    #[serde(default)]
    #[schemars(title = "Terminal")]
    pub terminal: TerminalPreferences,
    #[serde(default)]
    #[schemars(title = "Editor")]
    pub editor: EditorPreferences,
    #[serde(default)]
    #[schemars(title = "Viewer")]
    pub viewer: ViewerPreferences,
}

impl AppPreferences {
    pub fn for_platform(platform: Platform) -> Self {
        Self {
            appearance: Default::default(),
            behavior: Default::default(),
            enrichers: Default::default(),
            archives: ArchivePreferences::for_platform(platform),
            hot_paths: Default::default(),
            quick_open: Default::default(),
            environment: EnvironmentPreferences::for_platform(platform),
            terminal: TerminalPreferences::for_platform(platform),
            editor: EditorPreferences::for_platform(platform),
            viewer: ViewerPreferences::for_platform(platform),
        }
    }
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct ViewerPreferences {
    /// Font of the viewer's text and hex modes and of the bytes and values in
    /// Structure, as a CSS font-family list: the first one installed is used.
    #[schemars(title = "Font")]
    pub font_family: String,
    /// Font size of the viewer's text and hex modes and of Structure's bytes,
    /// in pixels.
    #[schemars(title = "Font Size", range(min = 6, max = 72))]
    pub font_size: u32,
    /// Backdrop behind images in the viewer's image mode.
    #[schemars(title = "Image Background")]
    pub image_background: ImageBackground,
    /// The mode F3 switches to from the one a file opens in, and back. Hex
    /// switches to Text, and Table and Markdown to their source text,
    /// whatever this says.
    #[schemars(title = "F3 Switches To")]
    pub alternate_mode: AlternateMode,
}

impl ViewerPreferences {
    fn for_platform(platform: Platform) -> Self {
        Self {
            font_family: monospace_font(platform).into(),
            font_size: 13,
            image_background: Default::default(),
            alternate_mode: Default::default(),
        }
    }
}

impl Default for ViewerPreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum AlternateMode {
    #[default]
    #[schemars(title = "Structure")]
    Dissect,
    #[schemars(title = "Hex")]
    Hex,
}

#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum ImageBackground {
    Dark,
    #[default]
    Checkerboard,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct TerminalPreferences {
    /// Font of the built-in terminals, as a CSS font-family list: the first
    /// one installed is used.
    #[schemars(title = "Font")]
    pub font_family: String,
    /// Font size of the built-in terminals, in pixels.
    #[schemars(title = "Font Size", range(min = 6, max = 72))]
    pub font_size: u32,
    /// Lines a terminal keeps above the screen to scroll back to.
    #[schemars(title = "Scrollback", range(min = 0, max = 1000000))]
    pub scrollback: u32,
}

/// Each platform's own monospace font, then its predecessors, for the
/// terminal, the editor and the viewer. On Linux, fontconfig stands
/// Liberation Mono in for Courier New, so it stays off the list.
fn monospace_font(platform: Platform) -> &'static str {
    match platform {
        Platform::Macos => r#"Menlo, Monaco, "Courier New", monospace"#,
        Platform::Windows => r#""Cascadia Mono", Consolas, "Courier New", monospace"#,
        Platform::Linux => {
            r#""Adwaita Mono", "Source Code Pro", Hack, "DejaVu Sans Mono", monospace"#
        }
    }
}

impl TerminalPreferences {
    /// On Linux the size matches the UI's 13px, which reads as GTK's 11pt.
    fn for_platform(platform: Platform) -> Self {
        Self {
            font_family: monospace_font(platform).into(),
            font_size: if platform == Platform::Linux { 13 } else { 12 },
            scrollback: 1000,
        }
    }
}

impl Default for TerminalPreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct EditorPreferences {
    /// Font of the built-in text editor, as a CSS font-family list: the first
    /// one installed is used.
    #[schemars(title = "Font")]
    pub font_family: String,
    /// Font size of the built-in text editor, in pixels.
    #[schemars(title = "Font Size", range(min = 6, max = 72))]
    pub font_size: u32,
    /// Wrap long lines in the built-in text editor by default. Toggling wrap
    /// on an open file still overrides this for that file.
    #[schemars(title = "Word Wrap")]
    pub word_wrap: bool,
}

impl EditorPreferences {
    fn for_platform(platform: Platform) -> Self {
        Self {
            font_family: monospace_font(platform).into(),
            font_size: 13,
            word_wrap: false,
        }
    }
}

impl Default for EditorPreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct AppearancePreferences {
    /// Always show folders before files regardless of sort order.
    #[schemars(title = "Folders First")]
    pub folders_first: bool,
    /// Sort numbers in names by value, as Finder and Explorer do: `IMG_2`
    /// before `IMG_10`. Off, names sort character by character, as `ls`
    /// does.
    #[schemars(title = "Natural Sort")]
    pub natural_sort: bool,
    /// Show the F-key command bar at the bottom of the window.
    #[schemars(title = "Show Command Bar")]
    pub show_command_bar: bool,
    /// Show the top bar (path breadcrumbs, VFS selector, free space) on each pane.
    #[schemars(title = "Show Pane Header")]
    pub show_pane_header: bool,
    /// Show the status bar (file/directory counts, selection size) at the bottom of each pane.
    #[schemars(title = "Show Pane Status Bar")]
    pub show_pane_status: bool,
    /// Vertical spacing of file list rows.
    #[schemars(title = "Row Density")]
    pub density: Density,
    /// Color theme: "system" follows OS preference, or force "light" / "dark".
    #[schemars(title = "Theme")]
    pub theme: ThemeMode,
    /// Visible columns and their order.
    #[schemars(title = "Columns")]
    pub columns: Vec<String>,
    /// Show sizes in the Size column with unit prefixes ("1.5 GB") instead of exact byte counts.
    #[schemars(title = "Prefixed Sizes in Size Column")]
    pub si_size_prefixes: bool,
    /// Unit system for displayed sizes: decimal SI (kB/MB/GB, powers of 1000) or binary IEC (KiB/MiB/GiB, powers of 1024).
    #[schemars(title = "Size Units")]
    pub size_units: SizeUnits,
    /// BCP-47 locale for formatting numbers, dates and times (e.g. "de-DE"). Empty follows the system regional format.
    #[schemars(title = "Locale")]
    pub locale: String,
    /// strftime-style format for date columns (e.g. "%Y-%m-%d"). Empty uses the system locale.
    #[schemars(title = "Date Format")]
    pub date_format: String,
    /// strftime-style format for time columns (e.g. "%H:%M"). Empty uses the system locale.
    #[schemars(title = "Time Format")]
    pub time_format: String,
}

// Drives the `--row-height` CSS token; row icons and cell metrics are
// fractions of it.
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
    Spacious,
}

/// Which unit system displayed sizes use.
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum SizeUnits {
    /// Powers of 1000 — `kB`, `MB`, `GB`.
    #[default]
    Decimal,
    /// Powers of 1024 — `KiB`, `MiB`, `GiB`.
    Binary,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn to_tauri_theme(&self) -> Option<tauri::Theme> {
        match self {
            ThemeMode::System => None,
            ThemeMode::Light => Some(tauri::Theme::Light),
            ThemeMode::Dark => Some(tauri::Theme::Dark),
        }
    }
}

impl Default for AppearancePreferences {
    fn default() -> Self {
        Self {
            folders_first: true,
            natural_sort: false,
            show_command_bar: true,
            show_pane_header: true,
            show_pane_status: true,
            density: Density::default(),
            theme: ThemeMode::default(),
            // A superset: panes filter by their VFS's metadata traits, so
            // user/group/mode show on Unix-shaped panes and attributes on
            // Windows-shaped ones, out of the same default list.
            columns: vec![
                "name".into(),
                "size".into(),
                "modified_date".into(),
                "modified_time".into(),
                "user".into(),
                "group".into(),
                "mode".into(),
                "attributes".into(),
            ],
            si_size_prefixes: false,
            size_units: SizeUnits::default(),
            locale: String::new(),
            date_format: String::new(),
            time_format: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct DefaultSort {
    pub key: DefaultSortKey,
    pub ascending: bool,
}

impl Default for DefaultSort {
    fn default() -> Self {
        Self {
            key: DefaultSortKey::default(),
            ascending: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DefaultSortKey {
    #[default]
    Name,
    Extension,
    Size,
    Modified,
    Accessed,
    Created,
}

#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum RestoreLocations {
    #[default]
    #[schemars(title = "All sessions")]
    All,
    #[schemars(title = "Sessions on this machine")]
    Local,
    #[schemars(title = "Never")]
    None,
}

impl RestoreLocations {
    /// `local` covers every session on this machine: local, elevated, WSL.
    pub fn covers(self, target: &crate::main_window::ConnectionTarget) -> bool {
        use crate::main_window::ConnectionTarget;
        match self {
            RestoreLocations::All => true,
            RestoreLocations::Local => match target {
                ConnectionTarget::Spawn(_) => false,
                #[cfg(windows)]
                ConnectionTarget::Wsl { .. } => true,
                ConnectionTarget::Local | ConnectionTarget::Elevated => true,
            },
            RestoreLocations::None => false,
        }
    }
}

#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum NewWindowLocation {
    #[default]
    #[schemars(title = "Same as the current window")]
    Inherit,
    #[schemars(title = "Last closed window")]
    Restore,
    #[schemars(title = "Home")]
    Default,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct BehaviorPreferences {
    /// Ask for confirmation before deleting files.
    #[schemars(title = "Confirm Delete")]
    pub confirm_delete: bool,
    /// Ask before closing a window that has terminals open or operations
    /// running, which the close would end.
    #[schemars(title = "Confirm Close")]
    pub confirm_close: bool,
    /// Move deleted files to the system Trash instead of deleting them
    /// permanently. Applies to filesystems that have a trash (local files,
    /// remote hosts, agent mounts); Delete Permanently always bypasses it.
    #[schemars(title = "Delete to Trash")]
    pub delete_to_trash: bool,
    /// Keep terminal tab open after the shell process exits.
    #[schemars(title = "Keep Terminal Open After Exit")]
    pub keep_terminal_open: bool,
    /// Keep completed/cancelled operations visible in the operations bar.
    #[schemars(title = "Keep Finished Operations")]
    pub keep_finished_operations: bool,
    /// Show a system notification when an operation stops to ask something
    /// (a file that already exists, an error to retry or skip) while its
    /// window isn't focused.
    #[schemars(title = "Notify When an Operation Needs Input")]
    pub notify_on_prompt: bool,
    /// Use incremental quick-search when typing in a file pane. When disabled,
    /// typing opens the regex filter directly.
    #[schemars(title = "Quick Search")]
    pub quick_search: bool,
    /// Allow remote sessions to be given access to this host — its
    /// files (browsable from the session alongside the remote ones), and,
    /// through `newt cmd` in the session's terminals, the clipboard and
    /// Newt's commands. Each connection then chooses with "Allow access to
    /// this host". Grant it only to machines you trust: whoever controls
    /// the remote can use whatever it is given.
    #[schemars(title = "Allow Remote Sessions Access to This Host")]
    pub allow_remote_host_access: bool,
    /// Default sort order for new panes.
    #[schemars(title = "Default Sort")]
    pub default_sort: DefaultSort,
    /// Maximum number of entries kept in each pane's navigation history.
    /// `0` means unlimited (entries accumulate for the lifetime of the
    /// session). When the cap is reached, the oldest entries roll out as
    /// new ones are pushed.
    #[schemars(title = "History Retention", range(min = 0, max = 100000))]
    pub history_retention: u32,
    /// Expose the `newt` CLI inside built-in terminals and user commands
    /// (per-session control socket + PATH shim). Applies to local sessions;
    /// remote sessions currently always provide it.
    #[schemars(title = "Shell Integration")]
    pub shell_integration: bool,
    /// Reopen panes where they were when a session to the same target last
    /// closed: in `all` sessions, only `local` ones (local, elevated, WSL),
    /// or `none`. Only paths on the session's own filesystem come back; a
    /// pane on S3, SFTP or another mount reopens at the nearest such place.
    #[schemars(title = "Restore Pane Locations")]
    pub restore_locations: RestoreLocations,
    /// Where New Window's panes open: `inherit` the window it was opened
    /// from, `restore` the last closed local window's, or the `default`
    /// (home).
    #[schemars(title = "New Window Location")]
    pub new_window_location: NewWindowLocation,
    /// Reopen windows at their last size and position — main windows per
    /// connection target, viewer and editor windows at one size each.
    #[schemars(title = "Restore Window Geometry")]
    pub restore_window_geometry: bool,
    /// Enter opens app bundles and other packages (`.app`, `.xcodeproj`,
    /// `.pages`, …) instead of going into them. Browse Into in their
    /// context menu goes in either way.
    #[schemars(title = "Open Packages")]
    pub open_packages: bool,
}

impl Default for BehaviorPreferences {
    fn default() -> Self {
        Self {
            confirm_delete: true,
            confirm_close: true,
            delete_to_trash: true,
            keep_terminal_open: true,
            keep_finished_operations: false,
            notify_on_prompt: true,
            quick_search: true,
            allow_remote_host_access: false,
            default_sort: DefaultSort::default(),
            history_retention: 200,
            shell_integration: true,
            restore_locations: RestoreLocations::default(),
            new_window_location: NewWindowLocation::default(),
            restore_window_geometry: true,
            open_packages: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct EnricherPreferences {
    /// Show git status in file listings: per-row colors for
    /// modified/untracked/ignored entries and a branch badge in the pane
    /// header. Runs `git status` in the listed directory's repository
    /// (on the remote host in remote sessions).
    #[schemars(title = "Git Status")]
    pub git_status: bool,
}

impl EnricherPreferences {
    /// Enricher ids gated off by preferences. The pane's enrichment
    /// loop is generic over enrichers; the preference↔id mapping lives
    /// here with the user-facing toggles.
    pub fn disabled_enrichers(&self) -> Vec<String> {
        let mut disabled = Vec::new();
        if !self.git_status {
            disabled.push("git".to_string());
        }
        disabled
    }
}

impl Default for EnricherPreferences {
    fn default() -> Self {
        Self { git_status: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct HotPathsPreferences {
    /// Show standard folders (Home, Downloads, Documents, etc.)
    #[schemars(title = "Standard Folders")]
    pub standard_folders: bool,
    /// Show system bookmarks (GTK bookmarks on Linux)
    #[schemars(title = "System Bookmarks")]
    pub system_bookmarks: bool,
    /// Show mounted volumes and removable media
    #[schemars(title = "Mounted Volumes")]
    pub mounts: bool,
    /// Show recently visited folders
    #[schemars(title = "Recent Folders")]
    pub recent_folders: bool,
    /// Also list mounted volumes in the VFS selector dropdown.
    #[schemars(title = "Volumes in VFS Selector")]
    pub mounts_in_vfs_selector: bool,
}

impl Default for HotPathsPreferences {
    fn default() -> Self {
        Self {
            standard_folders: true,
            system_bookmarks: true,
            mounts: true,
            recent_folders: true,
            mounts_in_vfs_selector: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct QuickOpenPreferences {
    /// Leave out what `.gitignore` files and the repository's
    /// `.git/info/exclude` ignore.
    #[schemars(title = "Respect .gitignore")]
    pub gitignore: bool,
    /// Enter directories reached through symlinks.
    #[schemars(title = "Follow Symlinks")]
    pub follow_symlinks: bool,
    /// Names never shown or descended into, as globs (`node_modules`,
    /// `*.pyc`). `.git` is always left out.
    #[schemars(title = "Exclude")]
    pub exclude: Vec<String>,
    /// Entries looked at before the search stops.
    #[schemars(title = "Limit", range(min = 1))]
    pub limit: u32,
    /// Don't look inside apps and other packages (macOS); the packages
    /// themselves are still found.
    #[schemars(title = "Skip Package Contents")]
    pub skip_packages: bool,
}

impl Default for QuickOpenPreferences {
    fn default() -> Self {
        Self {
            gitignore: true,
            follow_symlinks: false,
            exclude: Vec::new(),
            limit: 200_000,
            skip_packages: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormatPref {
    // `title` is the dropdown label in the settings UI (extension form),
    // emitted per-variant into the JSON Schema `oneOf`.
    #[schemars(title = ".zip")]
    Zip,
    #[schemars(title = ".7z")]
    SevenZ,
    #[schemars(title = ".tar")]
    Tar,
    #[schemars(title = ".tar.gz")]
    TarGz,
    #[schemars(title = ".tar.xz")]
    TarXz,
    #[schemars(title = ".tar.zst")]
    TarZst,
}

impl ArchiveFormatPref {
    fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::Windows => Self::Zip,
            Platform::Macos | Platform::Linux => Self::TarZst,
        }
    }
}

impl Default for ArchiveFormatPref {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

impl From<ArchiveFormatPref> for newt_engine::operation::ArchiveFormat {
    fn from(pref: ArchiveFormatPref) -> Self {
        use newt_engine::operation::ArchiveFormat;
        match pref {
            ArchiveFormatPref::Zip => ArchiveFormat::Zip,
            ArchiveFormatPref::SevenZ => ArchiveFormat::SevenZ,
            ArchiveFormatPref::Tar => ArchiveFormat::Tar,
            ArchiveFormatPref::TarGz => ArchiveFormat::TarGz,
            ArchiveFormatPref::TarXz => ArchiveFormat::TarXz,
            ArchiveFormatPref::TarZst => ArchiveFormat::TarZst,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct ArchivePreferences {
    /// Format preselected in the Pack to Archive dialog.
    #[schemars(title = "Default Format")]
    pub default_format: ArchiveFormatPref,
    /// Store symlinks as symlinks (off: follow them into the archive).
    #[schemars(title = "Preserve Symlinks")]
    pub preserve_symlinks: bool,
    /// Deflate level for zip archives; 0 stores entries uncompressed.
    #[schemars(title = "Zip Compression Level", range(min = 0, max = 9))]
    pub zip_level: i32,
    /// LZMA2 level for 7z archives; 0 stores entries uncompressed.
    #[schemars(title = "7z Compression Level", range(min = 0, max = 9))]
    pub sevenz_level: i32,
    /// Compression level for tar.gz archives.
    #[schemars(title = "Gzip Compression Level", range(min = 0, max = 9))]
    pub gzip_level: i32,
    /// Compression level for tar.xz archives.
    #[schemars(title = "XZ Compression Level", range(min = 0, max = 9))]
    pub xz_level: i32,
    /// Compression level for tar.zst archives.
    #[schemars(title = "Zstd Compression Level", range(min = 1, max = 22))]
    pub zstd_level: i32,
}

impl ArchivePreferences {
    fn for_platform(platform: Platform) -> Self {
        Self {
            default_format: ArchiveFormatPref::for_platform(platform),
            preserve_symlinks: true,
            zip_level: 6,
            sevenz_level: 6,
            gzip_level: 6,
            xz_level: 6,
            zstd_level: 3,
        }
    }
}

impl Default for ArchivePreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, specta::Type)]
#[serde(default)]
pub struct EnvironmentPreferences {
    /// Directories searched after `PATH` for the programs Newt runs itself —
    /// `ssh`, `docker`, `podman`, `kubectl`, `git` — since an app started
    /// from the desktop doesn't inherit the shell's `PATH`. Terminals and
    /// user commands don't use them. A leading `~` is the home directory;
    /// directories that don't exist are skipped.
    #[schemars(title = "Extra PATH Entries")]
    pub extra_path: Vec<String>,
}

impl EnvironmentPreferences {
    /// The well-known install locations of common dev tools.
    fn for_platform(platform: Platform) -> Self {
        let extra_path = match platform {
            Platform::Macos => vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
            Platform::Linux => vec![
                "~/.local/bin".into(),
                "/snap/bin".into(),
                "/var/lib/flatpak/exports/bin".into(),
            ],
            Platform::Windows => Vec::new(),
        };
        Self { extra_path }
    }
}

impl Default for EnvironmentPreferences {
    fn default() -> Self {
        Self::for_platform(Platform::HOST)
    }
}

fn default_toml_table() -> toml::Value {
    toml::Value::Table(toml::map::Map::new())
}

/// Raw TOML file structure: the settings sections and the arrays of
/// keybindings, bookmarks, user commands and file associations.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct SettingsFile {
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub appearance: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub behavior: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub enrichers: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub archives: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub hot_paths: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub quick_open: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub environment: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub terminal: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub editor: toml::Value,
    #[serde(default = "default_toml_table")]
    #[specta(type = serde_json::Value)]
    pub viewer: toml::Value,

    /// Keybinding override entries.
    #[serde(default, rename = "bind")]
    pub bindings: Vec<KeybindingEntry>,

    /// User-defined bookmark entries.
    #[serde(default, rename = "bookmark")]
    pub bookmarks: Vec<BookmarkEntry>,

    /// User-defined command entries.
    #[serde(default, rename = "command")]
    pub commands: Vec<UserCommandEntry>,

    /// File association entries; see `crate::associations` for how they
    /// resolve.
    #[serde(default, rename = "association")]
    pub associations: Vec<AssociationEntry>,
}

impl SettingsFile {
    /// The raw table of the section `name`, one of `sections()`.
    pub fn section_mut(&mut self, name: &str) -> &mut toml::Value {
        match name {
            "appearance" => &mut self.appearance,
            "behavior" => &mut self.behavior,
            "enrichers" => &mut self.enrichers,
            "archives" => &mut self.archives,
            "hot_paths" => &mut self.hot_paths,
            "quick_open" => &mut self.quick_open,
            "environment" => &mut self.environment,
            "terminal" => &mut self.terminal,
            "editor" => &mut self.editor,
            "viewer" => &mut self.viewer,
            other => unreachable!("no settings section `{other}`"),
        }
    }

    /// Every settings section as `(name, raw TOML table)`. The single
    /// source of truth for section-wise processing (merging onto
    /// defaults, modified-key detection) — a new `AppPreferences` group
    /// must be added here, in `section_mut` and as a field above, or its
    /// TOML section is reported as not a setting on load.
    pub fn sections(&self) -> [(&'static str, &toml::Value); 10] {
        [
            ("appearance", &self.appearance),
            ("behavior", &self.behavior),
            ("enrichers", &self.enrichers),
            ("archives", &self.archives),
            ("hot_paths", &self.hot_paths),
            ("quick_open", &self.quick_open),
            ("environment", &self.environment),
            ("terminal", &self.terminal),
            ("editor", &self.editor),
            ("viewer", &self.viewer),
        ]
    }
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            appearance: default_toml_table(),
            behavior: default_toml_table(),
            enrichers: default_toml_table(),
            archives: default_toml_table(),
            hot_paths: default_toml_table(),
            quick_open: default_toml_table(),
            environment: default_toml_table(),
            terminal: default_toml_table(),
            editor: default_toml_table(),
            viewer: default_toml_table(),
            bindings: Vec::new(),
            bookmarks: Vec::new(),
            commands: Vec::new(),
            associations: Vec::new(),
        }
    }
}

/// A single `[[bind]]` entry in the TOML file.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct KeybindingEntry {
    pub key: String,
    pub command: String,
    #[serde(default)]
    pub when: Option<String>,
}

/// A single `[[command]]` entry in the TOML file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct UserCommandEntry {
    pub title: String,
    pub run: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub terminal: bool,
    /// Run without the progress window. Non-terminal commands only; a
    /// failure still surfaces.
    #[serde(default)]
    pub silent: bool,
    /// Keep the terminal open after the command exits even when
    /// `behavior.keep_terminal_open` is off. Terminal commands only; the
    /// global setting can't be turned off per command.
    #[serde(default)]
    pub keep_terminal_open: bool,
    /// Run-context filter — which file selection state allows this command
    /// to appear in the palette / be invoked. One of "file", "directory",
    /// "selection", or absent (= any). NOT to be confused with `[[bind]].when`,
    /// which is the keybinding *dispatch* context.
    #[serde(default)]
    pub applies_to: Option<String>,
}

impl UserCommandEntry {
    /// What to call it: its title, or the command itself without one.
    pub fn name(&self) -> &str {
        match self.title.trim() {
            "" => self.run.trim().lines().next().unwrap_or_default(),
            title => title,
        }
    }
}

/// A single `[[bookmark]]` entry in the TOML file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct BookmarkEntry {
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// A single `[[association]]` entry in the TOML file. Every property but
/// `match` is optional: one left out falls through to the next entry that
/// matches and sets it, and in the end to the shipped defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct AssociationEntry {
    /// Name globs (`*.tar.gz`, `Dockerfile`), matched case-insensitively.
    /// One string or a list.
    #[serde(rename = "match", deserialize_with = "one_or_many")]
    pub patterns: Vec<String>,
    #[serde(default)]
    pub kind: AssociationKind,
    /// What Enter (and a double-click) does.
    #[serde(default)]
    pub enter: Option<EnterAction>,
    /// What the file is browsed as, by Enter (`enter = "browse"`) or by
    /// Browse Into.
    #[serde(default)]
    pub format: Option<BrowseFormat>,
    /// The title of the `[[command]]` run by `enter = "command"`.
    #[serde(default)]
    pub command: Option<String>,
    /// The mode the viewer (F3, Quick View) opens the file in.
    #[serde(default)]
    pub viewer: Option<crate::viewer::ViewerMode>,
    /// The editor's (F4) language, a Monaco language id.
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type,
)]
#[serde(rename_all = "snake_case")]
pub enum AssociationKind {
    #[default]
    File,
    Directory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EnterAction {
    /// The system's default application.
    Open,
    /// Into the file as a filesystem (`format`), or into the directory.
    Browse,
    /// Newt's viewer.
    View,
    /// Newt's editor.
    Edit,
    /// A user command (`command`).
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum BrowseFormat {
    Zip,
    #[serde(rename = "7z")]
    SevenZ,
    /// tar, cpio or ar, plain or compressed.
    Tar,
    /// A single gzip, bzip2, xz or zstd file.
    Compressed,
    /// An ISO 9660 or UDF disc image.
    Disc,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}
