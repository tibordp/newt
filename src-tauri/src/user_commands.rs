use newt_common::path::VfsPath;
use newt_engine::operation::{OperationRequest, StartOperationRequest};
use newt_engine::shell::ShellFlavor;

use crate::GlobalContext;
use crate::common::Error;
use crate::main_window::MainWindowContext;
use crate::main_window::PaneHandle;
use crate::preferences::schema::UserCommandEntry;

#[cfg(unix)]
fn host_hostname() -> String {
    nix::unistd::gethostname()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_default()
}

#[cfg(windows)]
fn host_hostname() -> String {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNamePhysicalDnsHostname, GetComputerNameExW,
    };
    // Probe size first (call returns 0 + sets `size` to required len when
    // buffer is too small), then issue the real call.
    let mut size: u32 = 0;
    unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            std::ptr::null_mut(),
            &mut size,
        );
    }
    if size == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; size as usize];
    let ok =
        unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, buf.as_mut_ptr(), &mut size) };
    if ok == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..size as usize])
}

// --- Template types ---

/// Template object for file data in minijinja templates.
#[derive(Debug)]
struct FileTemplateObject {
    name: String,
    path: String,
    /// For virtual entries that alias a real file in another location
    /// (e.g. a search hit), this is the underlying path. `None` for
    /// ordinary filesystem entries.
    source: Option<String>,
    ext: String,
    stem: String,
    is_dir: bool,
    size: Option<u64>,
    modified: Option<i64>,
}

impl std::fmt::Display for FileTemplateObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)
    }
}

impl minijinja::value::Object for FileTemplateObject {
    /// Also what makes `{% if file %}` true: an object with nothing in it
    /// counts as false.
    fn enumerate(self: &std::sync::Arc<Self>) -> minijinja::value::Enumerator {
        minijinja::value::Enumerator::Str(FILE_ATTRIBUTES)
    }

    fn get_value(self: &std::sync::Arc<Self>, key: &minijinja::Value) -> Option<minijinja::Value> {
        match key.as_str()? {
            "name" => Some(minijinja::Value::from(self.name.clone())),
            "path" => Some(minijinja::Value::from(self.path.clone())),
            "source" => match &self.source {
                Some(s) => Some(minijinja::Value::from(s.clone())),
                None => Some(minijinja::Value::from(())),
            },
            "ext" => Some(minijinja::Value::from(self.ext.clone())),
            "stem" => Some(minijinja::Value::from(self.stem.clone())),
            "is_dir" => Some(minijinja::Value::from(self.is_dir)),
            "size" => match self.size {
                Some(s) => Some(minijinja::Value::from(s)),
                None => Some(minijinja::Value::from(())),
            },
            "modified" => match self.modified {
                Some(ns) => Some(minijinja::Value::from(ns / 1_000_000_000)),
                None => Some(minijinja::Value::from(())),
            },
            // Fails wherever it's used. Without a value it would only be
            // left out, and `rm -r {{ file.pth }}/` is another command.
            key => Some(
                minijinja::Error::new(
                    minijinja::ErrorKind::UndefinedError,
                    format!(
                        "unknown attribute “{key}”. Available: {}",
                        FILE_ATTRIBUTES.join(", ")
                    ),
                )
                .into(),
            ),
        }
    }
}

const FILE_ATTRIBUTES: &[&str] = &[
    "name", "path", "source", "stem", "ext", "is_dir", "size", "modified",
];

/// Environment variables accessor for minijinja templates.
#[derive(Debug)]
struct EnvObject;

impl std::fmt::Display for EnvObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<env>")
    }
}

impl minijinja::value::Object for EnvObject {
    fn get_value(self: &std::sync::Arc<Self>, key: &minijinja::Value) -> Option<minijinja::Value> {
        let key_str = key.as_str()?;
        match std::env::var(key_str) {
            Ok(val) => Some(minijinja::Value::from(val)),
            Err(_) => Some(minijinja::Value::from(())),
        }
    }
}

/// Collected prompt/confirm calls from a template scanning pass.
#[derive(Default, Clone)]
struct CollectedInputs {
    prompts: Vec<crate::main_window::UserCommandPrompt>,
    confirms: Vec<String>,
}

/// What `prompt()` and `confirm()` return.
#[derive(Clone, Copy)]
enum Answers<'a> {
    /// Nothing yet: what they ask is collected.
    Ask,
    Given {
        prompts: &'a [String],
        confirms: &'a [bool],
    },
    /// What the dialog would start out with, to show what the command looks
    /// like. `marked` puts each inserted value between `MARKS`.
    Sample { marked: bool },
}

/// Neither can be in a command: `sh` and `cmd` both stop at the first.
const MARKS: [char; 2] = ['\0', '\u{1}'];

// --- Template engine setup ---

/// An error for a value that isn't there, such as an attribute no file has.
/// The engine raises it for `file.pth` itself, but not for what a filter
/// returns.
fn present(value: minijinja::Value) -> Result<minijinja::Value, minijinja::Error> {
    if value.kind() != minijinja::value::ValueKind::Invalid {
        return Ok(value);
    }
    // There is no other way to the error in it.
    let text = value.to_string();
    let error = text
        .trim_start_matches("<invalid value: ")
        .trim_start_matches("undefined value: ")
        .trim_end_matches('>');
    Err(minijinja::Error::new(
        minijinja::ErrorKind::UndefinedError,
        error.to_string(),
    ))
}

fn items(list: &minijinja::Value) -> Result<Vec<minijinja::Value>, minijinja::Error> {
    list.try_iter()?.map(present).collect()
}

/// `value` as it goes into the command line: quoted as one word per item
/// unless marked safe (`| raw`, or already quoted by `| shell_quote`).
fn shell_render(flavor: ShellFlavor, value: &minijinja::Value) -> Result<String, minijinja::Error> {
    let value = &present(value.clone())?;
    if value.is_undefined() || value.is_none() {
        return Ok(String::new());
    }
    if value.is_safe() {
        return Ok(value.to_string());
    }
    if value.kind() == minijinja::value::ValueKind::Seq {
        let words = items(value)?
            .iter()
            .map(|item| shell_render(flavor, item))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(words.join(" "));
    }
    flavor
        .quote(&value.to_string())
        .map_err(|e| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e))
}

/// Set up the minijinja environment with all custom filters and functions.
fn setup_template_env(
    env: &mut minijinja::Environment<'_>,
    flavor: ShellFlavor,
    answers: Answers<'_>,
    collected: &std::sync::Arc<parking_lot::Mutex<CollectedInputs>>,
) {
    env.set_undefined_behavior(minijinja::UndefinedBehavior::SemiStrict);

    // Everything interpolated is quoted for the shell the command runs in
    // (the agent's, in a remote session); `| raw` opts out.
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Custom("shell"));
    let marked = matches!(answers, Answers::Sample { marked: true });
    env.set_formatter(move |out, _state, value| {
        let mut text = shell_render(flavor, value)?;
        if marked {
            text = format!("{}{text}{}", MARKS[0], MARKS[1]);
        }
        out.write_str(&text)
            .map_err(|e| minijinja::Error::new(minijinja::ErrorKind::WriteFailure, e.to_string()))
    });

    // Filters
    env.add_filter(
        "shell_quote",
        move |value: minijinja::Value| -> Result<minijinja::Value, minijinja::Error> {
            if value.is_undefined() {
                return Ok(value);
            }
            shell_render(flavor, &value).map(minijinja::Value::from_safe_string)
        },
    );
    env.add_filter(
        "raw",
        |value: minijinja::Value| -> Result<minijinja::Value, minijinja::Error> {
            let value = present(value)?;
            if value.is_undefined() {
                return Ok(value);
            }
            let text = if value.kind() == minijinja::value::ValueKind::Seq {
                let words: Vec<String> = items(&value)?.iter().map(ToString::to_string).collect();
                words.join(" ")
            } else if value.is_none() {
                String::new()
            } else {
                value.to_string()
            };
            Ok(minijinja::Value::from_safe_string(text))
        },
    );
    // As in Jinja, plain values join into one string — text for a prompt,
    // or one word on the command line — except that values already quoted
    // (`map('shell_quote')`) stay separate words around a literal joiner.
    env.add_filter(
        "join",
        move |value: minijinja::Value,
              joiner: Option<String>|
              -> Result<minijinja::Value, minijinja::Error> {
            let items = items(&value)?;
            let joiner = joiner.unwrap_or_default();
            if !items.iter().any(minijinja::Value::is_safe) {
                let text: Vec<String> = items.iter().map(ToString::to_string).collect();
                return Ok(minijinja::Value::from(text.join(&joiner)));
            }
            let words = items
                .iter()
                .map(|item| shell_render(flavor, item))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(minijinja::Value::from_safe_string(words.join(&joiner)))
        },
    );
    env.add_filter("basename", |value: String| -> String {
        std::path::Path::new(&value)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(value)
    });
    env.add_filter("dirname", |value: String| -> String {
        std::path::Path::new(&value)
            .parent()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    });
    env.add_filter("stem", |value: String| -> String {
        std::path::Path::new(&value)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(value)
    });
    env.add_filter("ext", |value: String| -> String {
        std::path::Path::new(&value)
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    });
    env.add_filter(
        "regex_replace",
        |value: String, pattern: String, replacement: String| -> Result<String, minijinja::Error> {
            let re = regex::Regex::new(&pattern).map_err(|e| {
                minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    format!("invalid regex: {}", e),
                )
            })?;
            Ok(re.replace_all(&value, replacement.as_str()).to_string())
        },
    );
    env.add_filter("join_path", |parts: Vec<String>| -> String {
        let mut path = std::path::PathBuf::new();
        for part in parts {
            path.push(part);
        }
        path.to_string_lossy().to_string()
    });

    let sample = matches!(answers, Answers::Sample { .. });
    if let Answers::Given { prompts, confirms } = answers {
        let prompts = prompts.to_vec();
        let counter = std::sync::atomic::AtomicUsize::new(0);
        env.add_function(
            "prompt",
            move |_label: String, _default: Option<String>| -> String {
                let i = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                prompts.get(i).cloned().unwrap_or_default()
            },
        );
        let confirms = confirms.to_vec();
        let counter = std::sync::atomic::AtomicUsize::new(0);
        env.add_function("confirm", move |_message: String| -> bool {
            let i = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            confirms.get(i).copied().unwrap_or(true)
        });
        return;
    }
    let inputs = collected.clone();
    env.add_function(
        "prompt",
        move |label: String, default: Option<String>| -> minijinja::Value {
            let default = default.unwrap_or_default();
            let answer = match (sample, default.as_str()) {
                (false, _) => "".into(),
                (true, "") => minijinja::Value::from_safe_string("…".into()),
                (true, default) => default.into(),
            };
            let prompt = crate::main_window::UserCommandPrompt { label, default };
            inputs.lock().prompts.push(prompt);
            answer
        },
    );
    let inputs = collected.clone();
    env.add_function("confirm", move |message: String| -> bool {
        inputs.lock().confirms.push(message);
        true
    });
}

// --- Template context and rendering ---

/// Build the template context (file objects, dir, env, hostname) for a user command.
/// Paths are rendered by `format`, which is what Copy Path gives.
fn build_template_context(
    pane_path: &VfsPath,
    effective_files: &[&newt_engine::vfs::File],
    format: &dyn Fn(&VfsPath) -> String,
) -> (
    minijinja::Value,
    Vec<minijinja::Value>,
    String,
    String,
    minijinja::Value,
) {
    let dir = format(pane_path);

    let file_objects: Vec<minijinja::Value> = effective_files
        .iter()
        .map(|f| {
            // Use `key()` for the in-VFS path component: for ordinary
            // entries it equals `name`, for virtual entries (e.g. nested
            // search hits) it's the unique identifier under the pane root.
            let path = format(&pane_path.join(f.key()));
            let source = f.source.as_ref().map(format);
            minijinja::Value::from_object(FileTemplateObject {
                name: f.name.clone(),
                path,
                source,
                ext: std::path::Path::new(&f.name)
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_default(),
                stem: std::path::Path::new(&f.name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
                is_dir: f.is_dir,
                size: f.size,
                modified: f.modified,
            })
        })
        .collect();

    let file_value = file_objects
        .first()
        .cloned()
        .unwrap_or(minijinja::Value::UNDEFINED);

    let hostname = host_hostname();

    let env_obj = minijinja::Value::from_object(EnvObject);

    (file_value, file_objects, dir, hostname, env_obj)
}

/// What a template can refer to, besides what it sets itself.
#[derive(Debug)]
struct Variables {
    variables: minijinja::Value,
    /// These are looked up after the variables, and only if not among them.
    globals: std::collections::HashSet<String>,
}

impl minijinja::value::Object for Variables {
    fn get_value(self: &std::sync::Arc<Self>, key: &minijinja::Value) -> Option<minijinja::Value> {
        let name = key.as_str()?;
        if self.globals.contains(name) {
            return None;
        }
        if matches!(
            name,
            "dir" | "other_dir" | "file" | "files" | "hostname" | "env"
        ) {
            return self.variables.get_attr(name).ok();
        }
        // As for a file's attributes.
        Some(
            minijinja::Error::new(
                minijinja::ErrorKind::UndefinedError,
                format!("unknown variable “{name}”. Available: file, files, dir, other_dir, hostname, env"),
            )
            .into(),
        )
    }
}

/// Why a template can't be rendered.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct TemplateProblem {
    pub message: String,
    /// It can't be rendered anywhere, not just on what is selected now.
    pub mistake: bool,
}

impl From<TemplateProblem> for Error {
    fn from(problem: TemplateProblem) -> Self {
        Error::Custom(problem.message)
    }
}

impl From<minijinja::Error> for TemplateProblem {
    /// Without what a command of one line has no use for: the kind of error,
    /// the template's name.
    fn from(e: minijinja::Error) -> Self {
        let message = match e.detail() {
            Some(detail) => detail.to_string(),
            None => e.kind().to_string(),
        };
        Self {
            message: match e.line() {
                Some(line) if line > 1 => format!("line {line}: {message}"),
                _ => message,
            },
            // One without a detail is the engine's, for a value that some
            // files may well have.
            mistake: e.kind() != minijinja::ErrorKind::UndefinedError || e.detail().is_some(),
        }
    }
}

/// What a command is rendered for.
struct Target {
    flavor: ShellFlavor,
    pane_path: VfsPath,
    other_dir: String,
    files: Vec<newt_engine::vfs::File>,
}

fn render_template(
    target: &Target,
    template_str: &str,
    format: &dyn Fn(&VfsPath) -> String,
    answers: Answers<'_>,
) -> Result<(String, CollectedInputs), TemplateProblem> {
    let files: Vec<&newt_engine::vfs::File> = target.files.iter().collect();
    let (file_value, file_objects, dir, hostname, env_obj) =
        build_template_context(&target.pane_path, &files, format);

    let collected = std::sync::Arc::new(parking_lot::Mutex::new(CollectedInputs::default()));

    let mut env = minijinja::Environment::new();
    setup_template_env(&mut env, target.flavor, answers, &collected);
    env.add_template("cmd", template_str)?;

    let variables = minijinja::context! {
        dir => dir,
        other_dir => target.other_dir,
        file => file_value,
        files => file_objects,
        hostname => hostname,
        env => env_obj,
    };
    let template_ctx = minijinja::Value::from_object(Variables {
        variables,
        globals: env.globals().map(|(name, _)| name.to_string()).collect(),
    });

    let tmpl = env.get_template("cmd")?;
    let rendered = tmpl.render(&template_ctx).map_err(|e| {
        let problem = TemplateProblem::from(e);
        if !problem.mistake && files.is_empty() {
            return TemplateProblem {
                message: "no file selected".to_string(),
                ..problem
            };
        }
        problem
    })?;

    let inputs = collected.lock().clone();
    Ok((rendered, inputs))
}

/// Extract the per-pane keys for a selection. Each selected `VfsPath`
/// is constructed as `pane_path.path.join(key)` by the pane layer, so
/// stripping that prefix recovers the keys. Returning keys (rather than
/// basenames) preserves identity for synthetic VFSes like search results
/// where multiple entries can share the same `name`.
fn selection_keys(pane_path: &VfsPath, selection: &[VfsPath]) -> std::collections::HashSet<String> {
    selection
        .iter()
        .filter_map(|p| p.strip_prefix(pane_path))
        .map(|tail| tail.to_string())
        .collect()
}

// --- Execution ---

/// The shell user commands run in: the session's own, on the agent in a
/// remote session.
fn shell_flavor(ctx: &MainWindowContext) -> Result<ShellFlavor, Error> {
    let style = ctx
        .vfs_info()?
        .descriptor(newt_common::path::VfsId::ROOT)
        .map(|desc| desc.path_style())
        .unwrap_or(newt_engine::vfs::PathStyle::Unix);
    Ok(ShellFlavor::of(style))
}

fn target(ctx: &MainWindowContext, pane_handle: PaneHandle) -> Result<Target, Error> {
    let pane = ctx.panes().require(pane_handle)?;
    let pane_path = pane.path();
    let other_pane = ctx.with_update(|gs| gs.other_pane(pane_handle))?;
    let other_dir = ctx.format_vfs_path(&other_pane.path());

    let selection = pane.get_effective_selection();
    let selection_keys = selection_keys(&pane_path, &selection);

    let files = pane
        .file_list()
        .files()
        .iter()
        .filter(|f| selection_keys.contains(f.key()))
        .cloned()
        .collect();

    Ok(Target {
        flavor: shell_flavor(ctx)?,
        pane_path,
        other_dir,
        files,
    })
}

/// Execute a rendered command (terminal or operation mode).
async fn execute_rendered(
    ctx: &MainWindowContext,
    command: &UserCommandEntry,
    rendered: String,
    pane_path: newt_common::path::PathBuf,
) -> Result<(), Error> {
    if command.terminal {
        let terminal_client = ctx.terminal_client()?;
        let options = newt_engine::terminal::TerminalOptions {
            working_dir: Some(pane_path),
            shell_command: Some(rendered),
            ..Default::default()
        };

        let handle = terminal_client.create(options).await?;
        let terminal = crate::main_window::terminal::Terminal::from_handle(ctx, handle);

        let terminal = ctx.with_update(|s| {
            let terminal = s.terminals.insert(handle, terminal);
            let mut opts = s.display_options.0.write();
            opts.active_terminal = Some(handle);
            opts.panes_focused = false;
            opts.terminal_panel_visible = true;
            Ok(terminal)
        })?;
        terminal.spawn_reader(ctx.clone(), command.keep_terminal_open);
    } else {
        let id = ctx.next_operation_id()?;

        ctx.operations().insert(
            id,
            "command".to_string(),
            command.name().to_string(),
            command.silent,
        );
        ctx.publish()?;

        // A command may change anything; what shows is the panes' folders.
        let shown = ctx.panes().all().iter().map(|pane| pane.path()).collect();
        crate::cmd::operations::refresh_when_finished(ctx, id, shown);
        let req = StartOperationRequest {
            id,
            request: OperationRequest::RunCommand {
                command: rendered,
                working_dir: Some(pane_path),
            },
        };
        if let Err(e) = ctx.operations_client()?.start_operation(req).await {
            ctx.operations().failed_to_start(id, e.to_string());
        }
        ctx.publish()?;
    }

    Ok(())
}

/// A shortcut may have run it: the error says which command it was.
fn failed(command: &UserCommandEntry, problem: TemplateProblem) -> Error {
    Error::Custom(format!("Can't run {}: {}", command.name(), problem.message))
}

// --- Preview ---

/// A stretch of a rendered command.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct PreviewPart {
    pub text: String,
    /// It stands for a `{{ … }}`.
    pub inserted: bool,
}

/// A command as it would run.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct CommandPreview {
    pub parts: Vec<PreviewPart>,
    /// The command goes on after `parts`.
    pub truncated: bool,
    pub problem: Option<TemplateProblem>,
    pub prompts: Vec<crate::main_window::UserCommandPrompt>,
    pub confirms: Vec<String>,
}

/// What the commands in a preview would run on.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct PreviewTarget {
    pub count: usize,
    /// The first one's.
    pub name: Option<String>,
    pub is_dir: bool,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct CommandPreviews {
    pub target: PreviewTarget,
    pub commands: Vec<CommandPreview>,
}

/// As much of a command as anyone reads: a selection can hold any number of
/// files.
const PREVIEW_CHARS: usize = 2000;

/// `marked`, a command with its inserted values between `MARKS`, in parts.
fn preview_parts(marked: &str) -> Vec<PreviewPart> {
    let mut parts = vec![PreviewPart::default()];
    // A value may hold others: a `{% set %}` block's.
    let mut depth = 0;
    for c in marked.chars() {
        let turns = match c {
            c if c == MARKS[0] => {
                depth += 1;
                depth == 1
            }
            c if c == MARKS[1] => {
                depth -= 1;
                depth == 0
            }
            c => {
                parts.last_mut().unwrap().text.push(c);
                false
            }
        };
        if turns {
            parts.push(PreviewPart {
                text: String::new(),
                inserted: depth == 1,
            });
        }
    }
    parts.retain(|part| !part.text.is_empty());
    parts
}

fn preview(target: &Target, run: &str, format: &dyn Fn(&VfsPath) -> String) -> CommandPreview {
    let render = |marked| render_template(target, run, format, Answers::Sample { marked });
    let (command, inputs) = match render(false) {
        Ok(rendered) => rendered,
        Err(problem) => {
            return CommandPreview {
                problem: Some(problem),
                ..Default::default()
            };
        }
    };
    // The marks are part of the text a filter sees, so they can change what
    // it makes of a `{% set %}` block; such a command is shown without them.
    let mut parts = render(true)
        .map(|(marked, _)| preview_parts(&marked))
        .unwrap_or_default();
    if parts
        .iter()
        .map(|part| part.text.as_str())
        .collect::<String>()
        != command
    {
        parts = vec![PreviewPart {
            text: command,
            inserted: false,
        }];
    }

    let mut left = PREVIEW_CHARS;
    let mut truncated = false;
    parts.retain_mut(|part| {
        if left == 0 {
            truncated = true;
            return false;
        }
        match part.text.char_indices().nth(left) {
            Some((end, _)) => {
                part.text.truncate(end);
                truncated = true;
                left = 0;
            }
            None => left -= part.text.chars().count(),
        }
        true
    });
    CommandPreview {
        parts,
        truncated,
        problem: None,
        prompts: inputs.prompts,
        confirms: inputs.confirms,
    }
}

// --- Tauri commands ---

/// What each of the command lines in `runs` would run as, on what is
/// selected in the pane now.
#[tauri::command]
#[specta::specta]
pub async fn preview_user_commands(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
    runs: Vec<String>,
) -> Result<CommandPreviews, Error> {
    let target = target(&ctx, pane_handle)?;
    let first = target.files.first();
    Ok(CommandPreviews {
        target: PreviewTarget {
            count: target.files.len(),
            name: first.map(|f| f.name.clone()),
            is_dir: first.is_some_and(|f| f.is_dir),
        },
        commands: runs
            .iter()
            .map(|run| preview(&target, run, &|p| ctx.format_vfs_path(p)))
            .collect(),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn run_user_command(
    ctx: MainWindowContext,
    global_ctx: tauri::State<'_, GlobalContext>,
    pane_handle: PaneHandle,
    index: usize,
) -> Result<(), Error> {
    let command = global_ctx
        .preferences()
        .resolved()
        .user_commands
        .get(index)
        .ok_or_else(|| Error::Custom(format!("user command index {} out of range", index)))?
        .clone();
    run_command_entry(ctx, pane_handle, command).await
}

/// Run `command`, which needn't be in the settings, after asking for what it
/// asks for.
#[tauri::command]
#[specta::specta]
pub async fn run_command_entry(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
    command: UserCommandEntry,
) -> Result<(), Error> {
    let target = target(&ctx, pane_handle)?;
    let (rendered, inputs) = render_template(
        &target,
        &command.run,
        &|p| ctx.format_vfs_path(p),
        Answers::Ask,
    )
    .map_err(|problem| failed(&command, problem))?;

    if !inputs.prompts.is_empty() || !inputs.confirms.is_empty() {
        ctx.with_update(|gs| {
            let mut modal = gs.modal.0.write();
            *modal = Some(crate::main_window::ModalData {
                kind: crate::main_window::ModalDataKind::UserCommandInput {
                    command,
                    prompts: inputs.prompts,
                    confirms: inputs.confirms,
                },
                context: crate::main_window::ModalContext {
                    pane_handle: Some(pane_handle),
                },
            });
            Ok(())
        })?;
        return Ok(());
    }

    ctx.with_update(|gs| {
        gs.close_modal();
        Ok(())
    })?;
    execute_rendered(&ctx, &command, rendered, target.pane_path.path).await
}

/// Open the command editor on `command`: the user command at `index`, or
/// the beginnings of a new one.
#[tauri::command]
#[specta::specta]
pub fn open_command_editor(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
    index: Option<usize>,
    command: UserCommandEntry,
) -> Result<(), Error> {
    ctx.with_update(|gs| {
        *gs.modal.0.write() = Some(crate::main_window::ModalData {
            kind: crate::main_window::ModalDataKind::CommandEditor { index, command },
            context: crate::main_window::ModalContext {
                pane_handle: Some(pane_handle),
            },
        });
        Ok(())
    })
}

/// Run `command` with the answers to what it asked for.
#[tauri::command]
#[specta::specta]
pub async fn execute_user_command(
    ctx: MainWindowContext,
    pane_handle: PaneHandle,
    command: UserCommandEntry,
    prompt_responses: Vec<String>,
    confirm_responses: Vec<bool>,
) -> Result<(), Error> {
    if confirm_responses.iter().any(|&c| !c) {
        ctx.with_update(|gs| {
            gs.close_modal();
            Ok(())
        })?;
        return Ok(());
    }

    let target = target(&ctx, pane_handle)?;
    let (rendered, _) = render_template(
        &target,
        &command.run,
        &|p| ctx.format_vfs_path(p),
        Answers::Given {
            prompts: &prompt_responses,
            confirms: &confirm_responses,
        },
    )
    .map_err(|problem| failed(&command, problem))?;

    ctx.with_update(|gs| {
        gs.close_modal();
        Ok(())
    })?;

    execute_rendered(&ctx, &command, rendered, target.pane_path.path).await
}

#[tauri::command]
#[specta::specta]
pub fn add_user_command_entry(
    global_ctx: tauri::State<'_, GlobalContext>,
    entry: UserCommandEntry,
    at: Option<usize>,
) -> Result<(), Error> {
    global_ctx
        .preferences()
        .add_user_command(&entry, at)
        .map_err(Error::Custom)
}

#[tauri::command]
#[specta::specta]
pub fn remove_user_command_entry(
    global_ctx: tauri::State<'_, GlobalContext>,
    index: usize,
) -> Result<(), Error> {
    global_ctx
        .preferences()
        .remove_user_command(index)
        .map_err(Error::Custom)
}

#[tauri::command]
#[specta::specta]
pub fn update_user_command_entry(
    global_ctx: tauri::State<'_, GlobalContext>,
    index: usize,
    entry: UserCommandEntry,
) -> Result<(), Error> {
    global_ctx
        .preferences()
        .update_user_command(index, &entry)
        .map_err(Error::Custom)
}

#[tauri::command]
#[specta::specta]
pub fn move_user_command_entry(
    global_ctx: tauri::State<'_, GlobalContext>,
    from: usize,
    to: usize,
) -> Result<(), Error> {
    global_ctx
        .preferences()
        .move_user_command(from, to)
        .map_err(Error::Custom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use newt_engine::vfs::File;

    fn file_with(name: &str, key: Option<&str>, source: Option<VfsPath>) -> File {
        File {
            name: name.to_string(),
            key: key.map(|s| s.to_string()),
            source,
            ..Default::default()
        }
    }

    fn wire(path: &VfsPath) -> String {
        path.path.as_wire_str().to_string()
    }

    #[test]
    fn template_path_uses_key_for_nested_synthetic_entries() {
        // Two search hits that share a basename but live in different
        // subdirectories: their keys disambiguate, names do not.
        let pane = VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/");
        let a = file_with(
            "foo.txt",
            Some("a/foo.txt"),
            Some(VfsPath::from_wire_str(
                newt_common::path::VfsId::ROOT,
                "/src/a/foo.txt",
            )),
        );
        let b = file_with(
            "foo.txt",
            Some("b/foo.txt"),
            Some(VfsPath::from_wire_str(
                newt_common::path::VfsId::ROOT,
                "/src/b/foo.txt",
            )),
        );
        let files = [&a, &b];

        let (_, file_objects, _, _, _) = build_template_context(&pane, &files, &wire);
        let paths: Vec<String> = file_objects
            .iter()
            .map(|v| v.get_attr("path").unwrap().as_str().unwrap().to_string())
            .collect();
        assert_eq!(paths, vec!["/a/foo.txt", "/b/foo.txt"]);
    }

    #[test]
    fn template_source_exposed_when_set() {
        let pane = VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/");
        let f = file_with(
            "foo.txt",
            Some("a/foo.txt"),
            Some(VfsPath::from_wire_str(
                newt_common::path::VfsId::ROOT,
                "/src/a/foo.txt",
            )),
        );
        let files = [&f];

        let (_, file_objects, _, _, _) = build_template_context(&pane, &files, &wire);
        let source = file_objects[0].get_attr("source").unwrap();
        assert_eq!(source.as_str(), Some("/src/a/foo.txt"));
    }

    #[test]
    fn template_source_undefined_for_ordinary_entries() {
        let pane = VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/home/user");
        let f = file_with("foo.txt", None, None);
        let files = [&f];

        let (_, file_objects, _, _, _) = build_template_context(&pane, &files, &wire);
        let source = file_objects[0].get_attr("source").unwrap();
        assert!(source.is_none(), "expected None, got {:?}", source);
    }

    fn render(flavor: ShellFlavor, template: &str, names: &[&str]) -> Result<String, Error> {
        let answers = Answers::Given {
            prompts: &[],
            confirms: &[],
        };
        let (rendered, _) = render_template(&on(flavor, names), template, &wire, answers)?;
        Ok(rendered)
    }

    fn on(flavor: ShellFlavor, names: &[&str]) -> Target {
        Target {
            flavor,
            pane_path: VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/home/user"),
            other_dir: "/other".into(),
            files: names.iter().map(|n| file_with(n, None, None)).collect(),
        }
    }

    fn previewed(template: &str, names: &[&str]) -> CommandPreview {
        preview(&on(ShellFlavor::Posix, names), template, &wire)
    }

    #[test]
    fn a_preview_tells_inserted_values_apart() {
        let parts = |template: &str| {
            let preview = previewed(template, &["a b", "c"]);
            assert!(preview.problem.is_none(), "{template}: {preview:?}");
            let marked = preview.parts.into_iter().map(|part| match part.inserted {
                true => format!("[{}]", part.text),
                false => part.text,
            });
            marked.collect::<String>()
        };
        assert_eq!(parts("ls -l"), "ls -l");
        assert_eq!(
            parts("tar czf {{ file.stem }}.tgz {{ files | map(attribute='name') }}"),
            "tar czf ['a b'].tgz ['a b' c]"
        );
        assert_eq!(parts("{{ file.name }}{{ dir }}"), "['a b'][/home/user]");
        assert_eq!(
            parts("{% set x %}-n {{ dir }} -m{% endset %}ls {{ x }}"),
            "ls [-n /home/user -m]"
        );
        // The marks would be in the way of this one.
        assert_eq!(
            parts("{% set x %}{{ dir }}{% endset %}{{ x | length }}"),
            "10"
        );
        assert_eq!(
            parts("{{ prompt('A', 'x y') }} {{ prompt('B') }}"),
            "['x y'] […]"
        );
    }

    #[test]
    fn a_preview_collects_what_a_command_asks() {
        let preview = previewed(
            "{% do confirm('Sure?') %}mv {{ file.name }} {{ prompt('To', file.stem) }}",
            &["a.txt"],
        );
        assert_eq!(preview.confirms, ["Sure?"]);
        assert_eq!(preview.prompts.len(), 1);
        assert_eq!(preview.prompts[0].label, "To");
        assert_eq!(preview.prompts[0].default, "a");
    }

    #[test]
    fn a_long_preview_is_cut_short() {
        let name = "ž".repeat(900);
        let preview = previewed(
            "ls {{ files | map(attribute='name') }} -l",
            &[name.as_str(); 3],
        );
        assert!(preview.truncated);
        let chars: usize = preview.parts.iter().map(|p| p.text.chars().count()).sum();
        assert_eq!(chars, PREVIEW_CHARS);
        assert!(!previewed("ls", &[]).truncated);
    }

    #[test]
    fn a_problem_says_whether_the_command_is_at_fault() {
        let mistake = |template: &str, names: &[&str]| {
            let preview = previewed(template, names);
            preview
                .problem
                .unwrap_or_else(|| panic!("{template}"))
                .mistake
        };
        for template in [
            "{{ file.pth }}",
            "{{ dri }}",
            "{{ file.name",
            "{{ file.name | bsaename }}",
            "{{ pormpt('x') }}",
        ] {
            assert!(mistake(template, &["a"]), "{template}");
        }
        assert!(!mistake("{{ file.name }}", &[]));
        assert!(!mistake(
            "diff {{ files[0].name }} {{ files[1].name }}",
            &["a"]
        ));
    }

    #[test]
    fn interpolations_are_quoted_for_sh() {
        let posix = |t, n| render(ShellFlavor::Posix, t, n).unwrap();
        assert_eq!(
            posix("cat {{ file.name }}", &["x'; echo INJECTED #"]),
            r"cat 'x'\''; echo INJECTED #'"
        );
        assert_eq!(
            posix("cat {{ file.stem }}.bak", &["my file.txt"]),
            "cat 'my file'.bak"
        );
        // A list is one word per item; joined plain, it's one string.
        let names = &["a b", "c"];
        let expected = "tar czf out.tgz 'a b' c";
        assert_eq!(
            posix("tar czf out.tgz {{ files | map(attribute='name') }}", names),
            expected
        );
        assert_eq!(
            posix(
                "echo {{ files | map(attribute='name') | join(', ') }}",
                names
            ),
            "echo 'a b, c'"
        );
        assert_eq!(
            posix(
                "{% set s = files | map(attribute='name') | join(', ') %}{{ s | raw }}",
                names
            ),
            "a b, c"
        );
        // Quoting explicitly doesn't quote twice; `safe` opts out.
        assert_eq!(
            posix(
                "tar czf out.tgz {{ files | map(attribute='name') | map('shell_quote') | join(' ') }}",
                names
            ),
            expected
        );
        assert_eq!(posix("ls {{ '-la *.txt' | raw }}", &[]), "ls -la *.txt");
        assert_eq!(posix("ls {{ ['-l', '-a'] | raw }}", &[]), "ls -l -a");
        // Known to be nothing.
        assert_eq!(posix("echo [{{ file.source }}]", &["a"]), "echo []");
    }

    #[test]
    fn a_mistyped_value_is_an_error() {
        let error = |t| {
            let rendered = render(ShellFlavor::Posix, t, &["a b", "c"]);
            rendered.unwrap_err().to_string()
        };
        for template in [
            "rm -r {{ file.pth }}/",
            "rm -r {{ dir ~ '/' ~ file.pth }}",
            "rm -r {{ file.pth | raw }}/",
            "rm -r {{ files | map(attribute='pth') }}",
            "rm -r {{ files | map(attribute='pth') | join(' ') }}",
            "rm -r {{ files | map(attribute='pth') | raw }}",
            "rm -r {{ files | map(attribute='pth') | first }}",
            "{% if file.pth %}rm{% endif %}",
        ] {
            let error = error(template);
            assert!(
                error.contains("unknown attribute “pth”. Available: name, path,")
                    && !error.contains('<'),
                "{template}: {error}"
            );
        }
        for template in [
            "rm -r {{ dri }}/",
            "rm -r {{ dir ~ dri }}",
            "{{ dri | raw }}",
        ] {
            let error = error(template);
            assert!(
                error.contains("unknown variable “dri”"),
                "{template}: {error}"
            );
        }
        assert!(error("{{ files[7] }}").contains("undefined"));
    }

    #[test]
    fn a_command_can_do_without_a_file() {
        let posix = |t| render(ShellFlavor::Posix, t, &[]);
        assert_eq!(
            posix("ls {% if file %}{{ file.name }}{% endif %}").unwrap(),
            "ls "
        );
        let error = posix("cat {{ file.name }}").unwrap_err().to_string();
        assert!(error.contains("no file selected"), "{error}");
    }

    #[test]
    fn what_a_template_defines_itself_is_known() {
        let posix = |t| {
            let rendered = render(ShellFlavor::Posix, t, &["a", "b"]);
            rendered.unwrap_or_else(|e| panic!("{t}: {e}"))
        };
        for (template, expected) in [
            ("{% if file %}{% set x = 'y' %}{% endif %}{{ x }}", "y"),
            ("{% set x %}y{% endset %}{{ x | raw }}", "y"),
            (
                "{% for f in files %}{{ f.name }}{{ ',' if not loop.last }}{% endfor %}",
                "a,b",
            ),
            (
                "{% set ns = namespace(n=0) %}{% for i in range(3) %}{% set ns.n = i %}{% endfor %}{{ ns.n }}",
                "2",
            ),
            ("{% macro q(v) %}[{{ v }}]{% endmacro %}{{ q('x') }}", "[x]"),
            ("{% with x = 1 %}{{ x }}{% endwith %}", "1"),
            ("{{ prompt('Name') }}{% do confirm('Sure?') %}", "''"),
        ] {
            assert_eq!(posix(template), expected, "{template}");
        }
    }

    #[test]
    fn interpolations_are_quoted_for_cmd() {
        let cmd = |t, n| render(ShellFlavor::Cmd, t, n);
        assert_eq!(
            cmd("type {{ file.name }}", &["a&calc&.txt"]).unwrap(),
            r#"type "a&calc&.txt""#
        );
        assert_eq!(
            cmd("type {{ file.name }}", &["100%.txt"]).unwrap(),
            r#"type "100"^%".txt""#
        );
        assert!(cmd("echo {{ file.name }}", &["a\nb"]).is_err());
    }

    #[test]
    fn selection_keys_strips_pane_prefix_preserving_subdirs() {
        // Search-VFS pane at root: selection paths are `/key` and the
        // key may itself contain subdirectory separators.
        let pane = VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/");
        let selection = vec![
            VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/a/foo.txt"),
            VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/b/foo.txt"),
        ];
        let keys = selection_keys(&pane, &selection);
        assert_eq!(keys.len(), 2);
        assert!(keys.contains("a/foo.txt"));
        assert!(keys.contains("b/foo.txt"));
    }

    #[test]
    fn selection_keys_real_filesystem_pane() {
        let pane = VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/home/user");
        let selection = vec![
            VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/home/user/foo.txt"),
            VfsPath::from_wire_str(newt_common::path::VfsId::ROOT, "/home/user/bar.txt"),
        ];
        let keys = selection_keys(&pane, &selection);
        assert_eq!(keys.len(), 2);
        assert!(keys.contains("foo.txt"));
        assert!(keys.contains("bar.txt"));
    }
}
