//! Portable configuration.
//!
//! The app reads `strata-console.json` from (in order): the path given by
//! `--config`, the exe directory, or the user config directory
//! (`%APPDATA%\strata-console` / `~/.config/strata-console`). Nothing is
//! hard-coded to this machine: Strata dir, router dir, model dir, host and
//! port all come from the config file or CLI flags.
//!
//! `gui-settings.json` (next to the config) persists the two autostart
//! toggles, mirroring the PowerShell console's `gui-settings.json`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Direct-spawn command template (spawn mode).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ProcessSpec {
    /// Executable to spawn for direct router management.
    pub exe: String,
    /// Arguments. `{config}`, `{host}`, `{port}` are substituted.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment variables for the child process.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Working directory (default: inherit).
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AppConfig {
    /// Strata runtime root (e.g. `F:\Strata`). Used for version display and
    /// as the base of the default spawn command.
    pub strata_dir: String,
    /// Folder containing `strata-router.json`, `presets\`, `api-key.txt`.
    pub router_dir: String,
    /// Model library root (informational only).
    pub models_dir: String,
    /// Router HTTP host.
    pub host: String,
    /// Router HTTP port.
    pub port: u16,
    /// Inline API key. Empty => read `<router_dir>/api-key.txt`.
    pub api_key: String,
    /// Windows scheduled task name of the router service.
    pub task_name: String,
    /// Service management mode: `"auto"` | `"task"` | `"spawn"`.
    pub manage_mode: String,
    /// Direct-spawn command (required for spawn mode).
    pub process: Option<ProcessSpec>,
    /// Local TCP port used for the single-instance handshake.
    pub single_instance_port: u16,
    /// Optional static hardware line for the monitor view.
    pub hardware_info: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            strata_dir: String::new(),
            router_dir: String::new(),
            models_dir: String::new(),
            host: "127.0.0.1".to_string(),
            port: 9931,
            api_key: String::new(),
            task_name: "StrataRouter".to_string(),
            manage_mode: "auto".to_string(),
            process: None,
            single_instance_port: 49331,
            hardware_info: String::new(),
        }
    }
}

/// The two bottom toggles, persisted independently (like the PS console).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct GuiSettings {
    /// Boot autostart of the `\StrataRouter` scheduled task (Windows).
    pub service_auto_start: bool,
    /// Launch this console at login and hide it to the tray.
    pub console_auto_start: bool,
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            service_auto_start: true,
            console_auto_start: false,
        }
    }
}

#[derive(Default, Clone)]
pub struct CliArgs {
    pub config_path: Option<PathBuf>,
    pub start_tray: bool,
    pub debug_procs: bool,
    pub smoke: bool,
    pub screenshot: Option<String>,
    pub shot_monitor: bool,
    pub cli_verb: Option<String>,
    pub strata_dir: Option<String>,
    pub router_dir: Option<String>,
    pub models_dir: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub api_key: Option<String>,
}

pub fn parse_cli() -> CliArgs {
    let mut cli = CliArgs::default();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        let next = |i: usize| -> Option<String> {
            argv.get(i + 1).cloned()
        };
        let mut extra = 0;
        match a {
            "--tray" => cli.start_tray = true,
            "--debug-procs" => cli.debug_procs = true,
            "--smoke" => cli.smoke = true,
            "--shot-monitor" => cli.shot_monitor = true,
            "--screenshot" => {
                cli.screenshot = next(i);
                extra = 1;
            }
            "--cli" => {
                cli.cli_verb = next(i);
                extra = 1;
            }
            "--help" | "-h" => {
                println!(
                    "strata-console — Strata router standalone console\n\
                     usage: strata-console [--tray] [--config PATH] [--strata-dir PATH]\n\
                     \x20        [--router-dir PATH] [--models-dir PATH] [--host HOST]\n\
                     \x20        [--port PORT] [--api-key KEY]\n\
                     \x20        [--smoke | --cli VERB | --screenshot PATH] [--shot-monitor]"
                );
                std::process::exit(0);
            }
            "--config" => {
                cli.config_path = next(i).map(PathBuf::from);
                extra = 1;
            }
            "--strata-dir" => {
                cli.strata_dir = next(i);
                extra = 1;
            }
            "--router-dir" => {
                cli.router_dir = next(i);
                extra = 1;
            }
            "--models-dir" => {
                cli.models_dir = next(i);
                extra = 1;
            }
            "--host" => {
                cli.host = next(i);
                extra = 1;
            }
            "--port" => {
                cli.port = next(i).and_then(|v| v.parse().ok());
                extra = 1;
            }
            "--api-key" => {
                cli.api_key = next(i);
                extra = 1;
            }
            other => eprintln!("unknown argument: {other}"),
        }
        i += 1 + extra;
    }
    cli
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub fn user_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("strata-console");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("strata-console");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".config").join("strata-console");
        }
    }
    exe_dir().join("strata-console")
}

fn dir_writable(p: &Path) -> bool {
    let probe = p.join(".strata-console-probe");
    match std::fs::write(&probe, b"") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub struct LoadedConfig {
    pub config: AppConfig,
    #[allow(dead_code)]
    pub config_path: Option<PathBuf>,
    pub settings: GuiSettings,
    pub settings_path: PathBuf,
    pub first_run: bool,
}

/// Load config (file + CLI overrides) and gui-settings. Never fails: missing
/// files fall back to defaults and set `first_run`.
pub fn load_config(cli: &CliArgs) -> LoadedConfig {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = &cli.config_path {
        candidates.push(p.clone());
    }
    candidates.push(exe_dir().join("strata-console.json"));
    candidates.push(user_config_dir().join("config.json"));

    let mut config: Option<AppConfig> = None;
    let mut config_path: Option<PathBuf> = None;
    for p in &candidates {
        if p.is_file() {
            if let Ok(text) = std::fs::read_to_string(p) {
                if let Ok(parsed) = serde_json::from_str::<AppConfig>(&text) {
                    config = Some(parsed);
                    config_path = Some(p.clone());
                    break;
                }
            }
        }
    }
    let first_run_file = config.is_none();
    let mut config = config.unwrap_or_default();

    // CLI overrides win over the file.
    if let Some(v) = &cli.strata_dir {
        config.strata_dir = v.clone();
    }
    if let Some(v) = &cli.router_dir {
        config.router_dir = v.clone();
    }
    if let Some(v) = &cli.models_dir {
        config.models_dir = v.clone();
    }
    if let Some(v) = &cli.host {
        config.host = v.clone();
    }
    if let Some(v) = cli.port {
        config.port = v;
    }
    if let Some(v) = &cli.api_key {
        config.api_key = v.clone();
    }

    // First run = no config file AND router_dir still unset (CLI may supply
    // everything, in which case the setup dialog is skipped).
    let first_run = first_run_file && config.router_dir.trim().is_empty();

    // gui-settings.json lives next to the config file; if none exists yet,
    // prefer the exe dir when writable, else the user config dir.
    let settings_dir = config_path
        .as_ref()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| {
            let ed = exe_dir();
            if dir_writable(&ed) {
                ed
            } else {
                user_config_dir()
            }
        });
    let settings_path = settings_dir.join("gui-settings.json");
    let mut settings = GuiSettings::default();
    if settings_path.is_file() {
        if let Ok(text) = std::fs::read_to_string(&settings_path) {
            if let Ok(parsed) = serde_json::from_str::<GuiSettings>(&text) {
                settings = parsed;
            }
        }
    }

    LoadedConfig {
        config,
        config_path,
        settings,
        settings_path,
        first_run,
    }
}

/// Write the config pretty-printed (UTF-8, no BOM). Returns the path written.
pub fn save_config(path: &Path, cfg: &AppConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(cfg).unwrap_or_default();
    std::fs::write(path, text)
}

/// Pick where to save a fresh config: exe dir if writable, else user dir.
pub fn default_save_path() -> PathBuf {
    let ed = exe_dir();
    if dir_writable(&ed) {
        ed.join("strata-console.json")
    } else {
        user_config_dir().join("config.json")
    }
}

pub fn save_settings(path: &Path, s: &GuiSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(s).unwrap_or_default();
    std::fs::write(path, text)
}

impl AppConfig {
    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    pub fn router_dir_path(&self) -> PathBuf {
        PathBuf::from(&self.router_dir)
    }

    pub fn router_config_path(&self) -> PathBuf {
        self.router_dir_path().join("strata-router.json")
    }

    pub fn presets_dir(&self) -> PathBuf {
        self.router_dir_path().join("presets")
    }

    /// Python interpreter of the Strata control package (runs the monitor
    /// proxy dashboard_server.py). Falls back to PATH when absent.
    pub fn control_python(&self) -> PathBuf {
        let name = if cfg!(windows) { "python.exe" } else { "python3" };
        let p = PathBuf::from(&self.strata_dir)
            .join("control")
            .join("python")
            .join(name);
        if p.is_file() {
            return p;
        }
        PathBuf::from(name)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.router_dir_path().join("backups")
    }

    pub fn service_log(&self) -> PathBuf {
        self.router_dir_path()
            .join("logs")
            .join("strata-router-service.log")
    }

    pub fn visibility_file(&self) -> PathBuf {
        self.router_dir_path().join("preset-visibility.json")
    }

    pub fn api_key_file(&self) -> PathBuf {
        self.router_dir_path().join("api-key.txt")
    }

    /// Inline key wins; otherwise read `<router_dir>/api-key.txt`.
    pub fn resolve_api_key(&self) -> String {
        if !self.api_key.trim().is_empty() {
            return self.api_key.trim().to_string();
        }
        std::fs::read_to_string(self.api_key_file())
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    }

    /// Resolve the service management mode: explicit setting wins; "auto"
    /// means spawn when a process command is configured, else task on
    /// Windows and spawn elsewhere.
    pub fn manage_mode_resolved(&self) -> &'static str {
        match self.manage_mode.as_str() {
            "task" => "task",
            "spawn" => "spawn",
            _ => {
                if self.process.is_some() {
                    "spawn"
                } else if cfg!(windows) {
                    "task"
                } else {
                    "spawn"
                }
            }
        }
    }
}
