//! Service control.
//!
//! Two modes (decided 2026-12-25):
//! - `task`  — Windows: control the `\StrataRouter` scheduled task through
//!   an elevated PowerShell (UAC), exactly like strata-router.ps1.
//! - `spawn` — cross-platform: spawn/manage the router process directly via
//!   the configured `process` command. No scheduled task required; this is
//!   the default on non-Windows and the "pure spawn on a fresh machine" path.

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::api::RouterApi;
use crate::config::{AppConfig, ProcessSpec};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub enum ActionOutcome {
    /// The action succeeded.
    Ok(String),
    /// The service was already up (start) — not an error.
    AlreadyUp,
}

fn port_listening_simple(port: u16) -> bool {
    match format!("127.0.0.1:{port}").parse::<std::net::SocketAddr>() {
        Ok(addr) => TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok(),
        Err(_) => false,
    }
}

/// Run an elevated PowerShell snippet (UAC) and return the exit code.
/// Mirrors Invoke-Elevated in strata-router.ps1.
#[cfg(windows)]
fn run_elevated(inner: &str) -> Result<i32, String> {
    // inner is embedded as a single-quoted PS string literal (inner ' doubled)
    let quoted = format!("'{}'", inner.replace('\'', "''"));
    let script = format!(
        "$p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -PassThru -Wait -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-Command',{}); if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode",
        quoted
    );
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| format!("UAC cancelled or failed: {e}"))?;
    let code = out.status.code().unwrap_or(1);
    Ok(code)
}

#[cfg(not(windows))]
fn run_elevated(_inner: &str) -> Result<i32, String> {
    Err("elevated actions require Windows (scheduled task mode)".to_string())
}

fn poll_health(api: &RouterApi, attempts: u32) -> bool {
    for _ in 0..attempts {
        if api.is_up() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

fn substitute(template: &str, cfg: &AppConfig) -> String {
    template
        .replace("{config}", &cfg.router_config_path().to_string_lossy())
        .replace("{host}", &cfg.host)
        .replace("{port}", &cfg.port.to_string())
}

fn build_spawn_command(spec: &ProcessSpec, cfg: &AppConfig) -> Command {
    let mut cmd = Command::new(&spec.exe);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    for a in &spec.args {
        cmd.arg(substitute(a, cfg));
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// Start the service. `child` receives the spawned process in spawn mode.
pub fn service_start(
    api: &RouterApi,
    cfg: &AppConfig,
    child: &mut Option<Child>,
) -> Result<ActionOutcome, String> {
    if api.is_up() {
        return Ok(ActionOutcome::AlreadyUp);
    }
    match cfg.manage_mode_resolved() {
        "task" => {
            let inner = format!("Start-ScheduledTask -TaskName '{}'", cfg.task_name);
            let code = run_elevated(&inner)?;
            if code != 0 {
                return Err(format!("elevated start failed (exit {code})"));
            }
            if poll_health(api, 40) {
                Ok(ActionOutcome::Ok("StrataRouter: started".to_string()))
            } else {
                Err("StrataRouter: did not answer after start".to_string())
            }
        }
        _ => {
            let spec = cfg
                .process
                .as_ref()
                .ok_or_else(|| "spawn 模式需要配置 process 命令（见 README）".to_string())?;
            let mut cmd = build_spawn_command(spec, cfg);
            let kid = cmd
                .spawn()
                .map_err(|e| format!("spawn failed: {e}"))?;
            *child = Some(kid);
            if poll_health(api, 40) {
                Ok(ActionOutcome::Ok("StrataRouter: started (spawned)".to_string()))
            } else {
                Err("StrataRouter: did not answer after start".to_string())
            }
        }
    }
}

/// Stop the service: unload best-effort, then stop the task / kill the child.
pub fn service_stop(
    api: &RouterApi,
    cfg: &AppConfig,
    child: &mut Option<Child>,
) -> Result<ActionOutcome, String> {
    // release the engine first (best effort, no admin needed)
    let _ = api.unload();
    match cfg.manage_mode_resolved() {
        "task" => {
            let inner = format!(
                "Stop-ScheduledTask -TaskName '{}' -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1; Get-NetTCPConnection -State Listen -LocalPort {} -ErrorAction SilentlyContinue | ForEach-Object {{ Stop-Process -Id $_.OwningProcess -Force -ErrorAction SilentlyContinue }}",
                cfg.task_name, cfg.port
            );
            let code = run_elevated(&inner)?;
            if code != 0 {
                return Err(format!("elevated stop failed (exit {code})"));
            }
            std::thread::sleep(Duration::from_secs(1));
            if port_listening_simple(cfg.port) {
                return Err("WARNING: port still listening".to_string());
            }
            Ok(ActionOutcome::Ok("StrataRouter: stopped".to_string()))
        }
        _ => {
            if let Some(mut c) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            std::thread::sleep(Duration::from_millis(800));
            if port_listening_simple(cfg.port) {
                // Whatever still owns the port (e.g. an orphaned child from a
                // previous run of this exe): kill it by port owner.
                kill_port_owner(cfg.port);
                std::thread::sleep(Duration::from_millis(500));
                if port_listening_simple(cfg.port) {
                    return Err("WARNING: port still listening".to_string());
                }
            }
            Ok(ActionOutcome::Ok("StrataRouter: stopped".to_string()))
        }
    }
}

/// Kill whatever process listens on the port (spawn mode, cross-process stop).
fn kill_port_owner(port: u16) {
    #[cfg(windows)]
    {
        if let Ok(o) = Command::new("netstat")
            .args(["-ano", "-p", "TCP"])
            .creation_flags(0x08000000)
            .output()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() >= 4
                    && f[0].starts_with("TCP")
                    && f[1].ends_with(&format!(":{port}"))
                    && f[2].to_uppercase().contains("LISTEN")
                {
                    if let Some(pid) = f.last().and_then(|p| p.parse::<u32>().ok()) {
                        let _ = Command::new("taskkill")
                            .args(["/PID", &pid.to_string(), "/F"])
                            .creation_flags(0x08000000)
                            .output();
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(o) = Command::new("lsof")
            .args(["-t", &format!("-iTCP:{port}"), "-sTCP:LISTEN"])
            .output()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            for pid in text.lines() {
                if let Ok(pid) = pid.trim().parse::<u32>() {
                    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
                }
            }
        }
    }
}

/// Restart: unload, stop, start.
pub fn service_restart(
    api: &RouterApi,
    cfg: &AppConfig,
    child: &mut Option<Child>,
) -> Result<ActionOutcome, String> {
    service_stop(api, cfg, child)?;
    match service_start(api, cfg, child)? {
        ActionOutcome::AlreadyUp => Ok(ActionOutcome::Ok("StrataRouter: restarted".to_string())),
        ActionOutcome::Ok(msg) => Ok(ActionOutcome::Ok(format!("StrataRouter: restarted ({msg})"))),
    }
}

/// Boot autostart of the scheduled task (Windows). Running instance untouched.
pub fn service_autostart_set(cfg: &AppConfig, on: bool) -> Result<(), String> {
    if cfg.manage_mode_resolved() != "task" {
        return Ok(()); // non-task modes: nothing to toggle (README note)
    }
    let verb = if on { "Enable" } else { "Disable" };
    let inner = format!("{verb}-ScheduledTask -TaskName '{}'", cfg.task_name);
    let code = run_elevated(&inner)?;
    if code != 0 {
        return Err(format!("elevated {verb} failed (exit {code})"));
    }
    Ok(())
}

/// Single-instance handshake: returns true when this process is the second
/// instance (a "show"/"tray" signal was delivered to the first one).
pub fn signal_existing_instance(port: u16, tray_mode: bool) -> bool {
    if let Ok(mut s) = TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_millis(400),
    ) {
        let _ = s.write_all(if tray_mode { b"tray\n" } else { b"show\n" });
        let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = [0u8; 8];
        let _ = s.read(&mut buf);
        return true;
    }
    false
}

/// Bind the single-instance port. On success this is the first instance;
/// the returned listener delivers show signals to the GUI thread.
pub fn bind_single_instance(port: u16) -> Option<TcpListener> {
    TcpListener::bind(("127.0.0.1", port)).ok()
}

/// Read one handshake line from an accepted connection ("show" / "tray").
pub fn read_signal(conn: &TcpStream) -> Option<String> {
    let mut s = conn;
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 32];
    match s.read(&mut buf) {
        Ok(n) if n > 0 => Some(String::from_utf8_lossy(&buf[..n]).trim().to_string()),
        _ => None,
    }
}
