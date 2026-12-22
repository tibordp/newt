//! Shell integration: the `newt` CLI inside built-in terminals remote-controls
//! the owning session over per-session HTTP (Unix domain socket / Windows
//! named pipe). See `design_docs/done/DESIGN_SHELL_INTEGRATION.md`.
//!
//! Unlike the host↔agent RPC, this protocol crosses versions: shells outlive
//! app restarts and upgrades, so unknown routes and malformed requests are
//! answered with HTTP errors, never panics.

use serde::{Deserialize, Serialize};

use crate::filesystem::ByteStream;
use newt_common::path::VfsPath;

mod cli;
mod server;

pub use cli::{is_cli_invocation, run_cli, verbs};
pub use server::ShellIntegration;

pub const ENV_SOCK: &str = "NEWT_SHELL_SOCK";
pub const ENV_TERMINAL: &str = "NEWT_TERMINAL";
/// Set by the Windows `newt.cmd` shim, where argv[0] can't be `newt`.
pub const ENV_CLI: &str = "NEWT_CLI";

// ---------------------------------------------------------------------------
// Control-plane types. These also ride API_HOST_SHELL_CONTROL (bincode)
// between agent and host, where normal internal-ABI rules apply.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneSelector {
    Active,
    Other,
    Left,
    Right,
}

impl PaneSelector {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(Self::Active),
            "other" => Some(Self::Other),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ControlRequest {
    Pwd {
        pane: PaneSelector,
    },
    /// `ls`: the pane's entries as listed, its effective selection, or
    /// (`all`) every entry including those the pane hides.
    List {
        pane: PaneSelector,
        selection: bool,
        all: bool,
    },
    /// `cd` and `focus`: non-strict navigate (a leaf path lands on the
    /// parent with the entry focused).
    Navigate {
        pane: PaneSelector,
        path: String,
        cwd: String,
    },
    /// `select`: set the pane's selection by pattern or by explicit names.
    Select {
        pane: PaneSelector,
        /// Same syntax as the Select by Pattern dialog, matches unioned;
        /// empty selects `names` instead.
        patterns: Vec<String>,
        /// Bare names match pane entries directly; anything with a
        /// separator is resolved against `cwd` and must land in the
        /// pane's directory.
        names: Vec<String>,
        cwd: String,
        mode: SelectMode,
    },
    /// Tier-1 registry command dispatch (same ids as keybindings/palette).
    Command {
        pane: PaneSelector,
        id: String,
    },
    ListCommands,
    /// Resolve a path argument to a VfsPath (data plane for `cat` reads the
    /// result on the session side that owns the VFS registry).
    ResolveFile {
        pane: PaneSelector,
        path: String,
        cwd: String,
    },
    /// Open the built-in viewer (or editor) on the host. `wait` answers
    /// only once the window has closed.
    Open {
        pane: PaneSelector,
        path: String,
        cwd: String,
        edit: bool,
        wait: bool,
    },
    /// `cp` / `mv` through the operations framework. `pane` only anchors
    /// path resolution (which mount a relative fragment lives in). `wait`
    /// answers only once the operation has ended, and cancels it if the
    /// request is dropped first.
    Transfer {
        pane: PaneSelector,
        move_files: bool,
        sources: Vec<String>,
        dest: String,
        cwd: String,
        wait: bool,
    },
    /// `rm` through the operations framework; `wait` as for `Transfer`.
    Delete {
        pane: PaneSelector,
        paths: Vec<String>,
        cwd: String,
        recursive: bool,
        permanent: bool,
        wait: bool,
    },
    /// `mkdir`; `parents` creates missing ancestors and accepts an
    /// existing directory.
    MakeDirectory {
        pane: PaneSelector,
        paths: Vec<String>,
        cwd: String,
        parents: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectMode {
    Replace,
    Add,
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandListEntry {
    pub id: String,
    pub name: String,
}

/// One entry of `newt ls`, as its `--json` prints it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListEntry {
    pub name: String,
    /// Display path, which `newt cd` and the other verbs accept back; the
    /// real file for an entry of a synthetic VFS such as search results.
    pub path: String,
    pub kind: EntryKind,
    pub size: Option<u64>,
    /// Seconds since the Unix epoch.
    pub modified: Option<i64>,
    /// `st_mode`, type bits included.
    pub mode: Option<u32>,
    pub user: Option<String>,
    pub group: Option<String>,
    /// A symlink's target.
    pub target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    /// A FIFO, socket or device.
    Special,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ControlResponse {
    Ok,
    Text(String),
    Commands(Vec<CommandListEntry>),
    Entries(Vec<ListEntry>),
    ResolvedFile(VfsPath),
}

pub type ControlResult = Result<ControlResponse, String>;

/// Session-side verb handler. The control plane always reaches the host
/// (directly in a local session, via API_HOST_SHELL_CONTROL from the agent);
/// the data plane reads on whichever side owns the session's VFS registry.
#[async_trait::async_trait]
pub trait ShellControlHandler: Send + Sync + 'static {
    async fn control(&self, req: ControlRequest) -> ControlResult;
    async fn read_file(&self, path: VfsPath) -> Result<ByteStream, String>;
}
