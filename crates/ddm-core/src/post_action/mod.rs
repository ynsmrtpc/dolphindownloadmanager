//! Cross-platform post-download and post-queue actions, including command execution,
//! OS power management, and antivirus CLI scanning.

use crate::error::{DdmError, DdmResult};
use crate::models::PostAction;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Represents an external OS command and its argument list prior to or during execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedCommand {
    pub program: String,
    pub args: Vec<String>,
}

impl PlannedCommand {
    /// Creates a new planned command.
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
        }
    }

    /// Formats the command and arguments as a human-readable display string.
    pub fn to_display_string(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

/// Outcome of evaluating or running a [`PostAction`] or [`PowerAction`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostActionResult {
    pub action_name: String,
    pub executed: bool,
    pub dry_run: bool,
    pub should_exit_app: bool,
    pub planned_command: Option<PlannedCommand>,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub message: String,
}

/// Cross-platform OS power state actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Shutdown,
    Sleep,
    Hibernate,
}

impl PowerAction {
    /// Returns the canonical name of the power action.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Shutdown => "shutdown",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
        }
    }
}

/// Configuration for running an external antivirus CLI scanner on completed downloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntivirusConfig {
    pub scanner_path: PathBuf,
    /// CLI arguments passed to the scanner. `{file}`, `{dir}`, and `{filename}` placeholders
    /// are expanded safely; if `{file}` is not present in `args`, the file path is appended.
    pub args: Vec<String>,
    /// Process exit codes indicating the file is clean (defaults to `[0]`).
    pub clean_exit_codes: Vec<i32>,
    /// Process exit codes indicating malware/infection was found (defaults to `[1]`).
    pub infected_exit_codes: Vec<i32>,
}

impl AntivirusConfig {
    /// Creates a scanner config with standard exit codes (`0` = clean, `1` = infected).
    pub fn new(scanner_path: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            scanner_path: scanner_path.into(),
            args,
            clean_exit_codes: vec![0],
            infected_exit_codes: vec![1],
        }
    }
}

/// Result status produced by [`AntivirusScanner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ScanStatus {
    Clean,
    Infected { details: String },
    Error { message: String },
}

/// Full outcome of an antivirus scan invocation (or dry-run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    pub status: ScanStatus,
    pub executed: bool,
    pub dry_run: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub planned_command: PlannedCommand,
}

/// Wrapper around a user-configured antivirus CLI binary.
#[derive(Debug, Clone)]
pub struct AntivirusScanner {
    config: AntivirusConfig,
}

impl AntivirusScanner {
    /// Constructs a new [`AntivirusScanner`] from the given configuration.
    pub fn new(config: AntivirusConfig) -> Self {
        Self { config }
    }

    /// Returns the underlying scanner configuration.
    pub fn config(&self) -> &AntivirusConfig {
        &self.config
    }

    /// Builds the planned command for scanning `file_path`.
    pub fn build_command(&self, file_path: &Path) -> DdmResult<PlannedCommand> {
        let program = self.config.scanner_path.to_string_lossy().trim().to_string();
        if program.is_empty() {
            return Err(DdmError::InvalidInput(
                "antivirus scanner_path must not be empty".to_string(),
            ));
        }

        let mut has_file_placeholder = false;
        let mut expanded_args = Vec::with_capacity(self.config.args.len() + 1);
        for arg in &self.config.args {
            if arg.contains("{file}") {
                has_file_placeholder = true;
            }
            expanded_args.push(expand_placeholders(arg, Some(file_path))?);
        }

        if !has_file_placeholder {
            expanded_args.push(file_path.to_string_lossy().to_string());
        }

        Ok(PlannedCommand::new(program, expanded_args))
    }

    /// Scans `file_path` synchronously, or returns the planned command when `dry_run` is `true`.
    pub fn scan_file(&self, file_path: &Path, dry_run: bool) -> DdmResult<ScanResult> {
        let planned = self.build_command(file_path)?;

        if dry_run {
            return Ok(ScanResult {
                status: ScanStatus::Clean,
                executed: false,
                dry_run: true,
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                planned_command: planned,
            });
        }

        if !file_path.exists() {
            return Err(DdmError::NotFound {
                entity: "file",
                id: file_path.to_string_lossy().to_string(),
            });
        }

        let output = Command::new(&planned.program)
            .args(&planned.args)
            .output()?;

        let exit_code = output.status.code();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

        let status = match exit_code {
            Some(code) if self.config.clean_exit_codes.contains(&code) => ScanStatus::Clean,
            Some(code) if self.config.infected_exit_codes.contains(&code) => ScanStatus::Infected {
                details: if !stdout.is_empty() {
                    stdout.clone()
                } else if !stderr.is_empty() {
                    stderr.clone()
                } else {
                    format!("scanner exited with infected code {code}")
                },
            },
            Some(code) => ScanStatus::Error {
                message: if stderr.is_empty() {
                    format!("scanner exited with unexpected code {code}")
                } else {
                    format!("scanner exited with code {code}: {stderr}")
                },
            },
            None => ScanStatus::Error {
                message: "scanner process terminated by signal".to_string(),
            },
        };

        Ok(ScanResult {
            status,
            executed: true,
            dry_run: false,
            exit_code,
            stdout,
            stderr,
            planned_command: planned,
        })
    }

    /// Asynchronous wrapper around [`AntivirusScanner::scan_file`].
    pub async fn scan_file_async(&self, file_path: &Path, dry_run: bool) -> DdmResult<ScanResult> {
        let scanner = self.clone();
        let path = file_path.to_path_buf();
        tokio::task::spawn_blocking(move || scanner.scan_file(&path, dry_run))
            .await
            .map_err(|e| DdmError::Internal(format!("antivirus scan task panicked: {e}")))?
    }
}

/// Executes (or dry-runs) a [`PostAction`] for a completed download or queue.
pub fn execute_post_action(
    action: &PostAction,
    file_path: Option<&Path>,
    dry_run: bool,
) -> DdmResult<PostActionResult> {
    match action {
        PostAction::None => Ok(PostActionResult {
            action_name: "none".to_string(),
            executed: false,
            dry_run,
            should_exit_app: false,
            planned_command: None,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            message: "no post-action configured".to_string(),
        }),
        PostAction::OpenFile => {
            let path = file_path.ok_or_else(|| {
                DdmError::InvalidInput("PostAction::OpenFile requires a file_path".to_string())
            })?;
            let planned = planned_open_file_command(path);
            run_planned_command("open_file", planned, dry_run)
        }
        PostAction::OpenFolder => {
            let path = file_path.ok_or_else(|| {
                DdmError::InvalidInput("PostAction::OpenFolder requires a file_path".to_string())
            })?;
            let folder = resolve_folder_path(path);
            let planned = planned_open_folder_command(&folder);
            run_planned_command("open_folder", planned, dry_run)
        }
        PostAction::RunCommand { command, args } => {
            let expanded_cmd = expand_placeholders(command, file_path)?;
            if expanded_cmd.trim().is_empty() {
                return Err(DdmError::InvalidInput(
                    "PostAction::RunCommand command must not be empty".to_string(),
                ));
            }
            let mut expanded_args = Vec::with_capacity(args.len());
            for arg in args {
                expanded_args.push(expand_placeholders(arg, file_path)?);
            }
            let planned = PlannedCommand::new(expanded_cmd, expanded_args);
            run_planned_command("run_command", planned, dry_run)
        }
        PostAction::ShutdownSystem => execute_power_action(PowerAction::Shutdown, dry_run),
        PostAction::SleepSystem => execute_power_action(PowerAction::Sleep, dry_run),
        PostAction::ExitApp => Ok(PostActionResult {
            action_name: "exit_app".to_string(),
            executed: !dry_run,
            dry_run,
            should_exit_app: true,
            planned_command: None,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            message: if dry_run {
                "dry-run: application exit requested".to_string()
            } else {
                "application exit requested".to_string()
            },
        }),
    }
}

/// Asynchronous wrapper around [`execute_post_action`] offloaded to a blocking thread.
pub async fn execute_post_action_async(
    action: &PostAction,
    file_path: Option<&Path>,
    dry_run: bool,
) -> DdmResult<PostActionResult> {
    let action = action.clone();
    let path = file_path.map(Path::to_path_buf);
    tokio::task::spawn_blocking(move || execute_post_action(&action, path.as_deref(), dry_run))
        .await
        .map_err(|e| DdmError::Internal(format!("post-action task panicked: {e}")))?
}

/// Executes (or dry-runs) an OS [`PowerAction`] (`Shutdown`, `Sleep`, `Hibernate`).
pub fn execute_power_action(power: PowerAction, dry_run: bool) -> DdmResult<PostActionResult> {
    let planned = planned_power_command(power)?;
    run_planned_command(power.as_str(), planned, dry_run)
}

/// Builds the OS-specific [`PlannedCommand`] for a [`PowerAction`].
pub fn planned_power_command(power: PowerAction) -> DdmResult<PlannedCommand> {
    #[cfg(target_os = "macos")]
    {
        let cmd = match power {
            PowerAction::Shutdown => PlannedCommand::new(
                "osascript",
                vec![
                    "-e".to_string(),
                    "tell app \"System Events\" to shut down".to_string(),
                ],
            ),
            PowerAction::Sleep => PlannedCommand::new("pmset", vec!["sleepnow".to_string()]),
            PowerAction::Hibernate => PlannedCommand::new("pmset", vec!["sleepnow".to_string()]),
        };
        Ok(cmd)
    }

    #[cfg(target_os = "windows")]
    {
        let cmd = match power {
            PowerAction::Shutdown => PlannedCommand::new(
                "shutdown",
                vec!["/s".to_string(), "/t".to_string(), "0".to_string()],
            ),
            PowerAction::Sleep => PlannedCommand::new(
                "rundll32.exe",
                vec![
                    "powrprof.dll,SetSuspendState".to_string(),
                    "0,1,0".to_string(),
                ],
            ),
            PowerAction::Hibernate => {
                PlannedCommand::new("shutdown", vec!["/h".to_string()])
            }
        };
        Ok(cmd)
    }

    #[cfg(target_os = "linux")]
    {
        let arg = match power {
            PowerAction::Shutdown => "poweroff",
            PowerAction::Sleep => "suspend",
            PowerAction::Hibernate => "hibernate",
        };
        Ok(PlannedCommand::new("systemctl", vec![arg.to_string()]))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(DdmError::ProtocolUnsupported(format!(
            "power action '{}' is unsupported on this OS",
            power.as_str()
        )))
    }
}

/// Safely substitutes `{file}`, `{dir}`, and `{filename}` placeholders in a single pass.
///
/// Using single-pass scanning avoids double-substitution if a filename happens to contain
/// literal `{dir}` or `{filename}` substrings, and arguments are never passed through a shell.
pub fn expand_placeholders(template: &str, file_path: Option<&Path>) -> DdmResult<String> {
    const TOKENS: [&str; 3] = ["{file}", "{dir}", "{filename}"];
    let needs_path = TOKENS.iter().any(|tok| template.contains(tok));
    if !needs_path {
        return Ok(template.to_string());
    }

    let path = file_path.ok_or_else(|| {
        DdmError::InvalidInput(format!(
            "template '{template}' contains file placeholders, but no file_path was provided"
        ))
    })?;

    let file_val = path.to_string_lossy();
    let dir_val = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy())
        .unwrap_or_else(|| std::borrow::Cow::Borrowed("."));
    let filename_val = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();

    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{file}") {
            out.push_str(&file_val);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{dir}") {
            out.push_str(&dir_val);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{filename}") {
            out.push_str(&filename_val);
            rest = after;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }

    Ok(out)
}

fn resolve_folder_path(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

fn planned_open_file_command(path: &Path) -> PlannedCommand {
    let target = path.to_string_lossy().to_string();

    #[cfg(target_os = "macos")]
    {
        PlannedCommand::new("open", vec![target])
    }

    #[cfg(target_os = "windows")]
    {
        PlannedCommand::new(
            "cmd",
            vec!["/C".to_string(), "start".to_string(), String::new(), target],
        )
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PlannedCommand::new("xdg-open", vec![target])
    }
}

fn planned_open_folder_command(folder: &Path) -> PlannedCommand {
    let target = folder.to_string_lossy().to_string();

    #[cfg(target_os = "macos")]
    {
        PlannedCommand::new("open", vec![target])
    }

    #[cfg(target_os = "windows")]
    {
        PlannedCommand::new("explorer", vec![target])
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PlannedCommand::new("xdg-open", vec![target])
    }
}

fn run_planned_command(
    action_name: &str,
    planned: PlannedCommand,
    dry_run: bool,
) -> DdmResult<PostActionResult> {
    if dry_run {
        let display = planned.to_display_string();
        return Ok(PostActionResult {
            action_name: action_name.to_string(),
            executed: false,
            dry_run: true,
            should_exit_app: false,
            planned_command: Some(planned),
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            message: format!("dry-run: would run `{display}`"),
        });
    }

    let output = Command::new(&planned.program)
        .args(&planned.args)
        .output()?;

    let exit_code = output.status.code();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        return Err(DdmError::Internal(format!(
            "post-action '{action_name}' command `{}` failed with exit code {:?}: {}",
            planned.to_display_string(),
            exit_code,
            stderr
        )));
    }

    Ok(PostActionResult {
        action_name: action_name.to_string(),
        executed: true,
        dry_run: false,
        should_exit_app: false,
        planned_command: Some(planned),
        exit_code,
        stdout,
        stderr,
        message: format!("post-action '{action_name}' completed successfully"),
    })
}
