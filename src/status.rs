//! Status snapshot collection — mirrors the PS console's Update-Status.

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::api::RouterApi;
use crate::config::AppConfig;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct GpuInfo {
    pub name: Option<String>,
    pub used_mib: Option<f64>,
    pub total_mib: Option<f64>,
    pub util_pct: Option<f64>,
    #[allow(dead_code)]
    pub temp_c: Option<f64>,
}

#[derive(Clone)]
pub struct Versions {
    pub desktop_app: Option<String>,
    pub control: Option<String>,
    pub current_engine: Option<String>,
    pub engine_components: BTreeMap<String, String>,
    pub shape_engines: BTreeMap<String, String>,
}

pub struct StatusSnapshot {
    pub up: bool,
    pub loaded: bool,
    pub running_ctx: i64,
    pub max_context: i64,
    pub model: String,
    pub family: String,
    pub requests: i64,
    pub in_flight: i64,
    pub uptime_s: i64,
    pub aliases: Vec<String>,
    pub engine_procs: usize,
    pub gpu_line: String,
    /// The "实际加载参数" content (KV … · …), empty when unavailable.
    pub actual_params: String,
    pub versions: Option<Versions>,
    pub gpu: Option<GpuInfo>,
    pub metrics: Option<Value>,
    /// Raw /v1/models payload (for the monitor model table).
    pub models: Option<Value>,
    /// Last decoded tokens/s (from /v1/status last_timings).
    pub decode_tps: Option<f64>,
    /// Last prefill tokens/s (from /v1/status last_timings).
    pub prefill_tps: Option<f64>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn i64_field(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

fn f64_field(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64())
}

fn str_field(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(x) => x.to_string(),
    }
}

/// Collect the full status snapshot. Never fails; DOWN is reported via `up`.
pub fn collect_status(api: &RouterApi, _cfg: &AppConfig) -> StatusSnapshot {
    let mut snap = StatusSnapshot {
        up: false,
        loaded: false,
        running_ctx: 0,
        max_context: 0,
        model: String::new(),
        family: String::new(),
        requests: 0,
        in_flight: 0,
        uptime_s: 0,
        aliases: Vec::new(),
        engine_procs: 0,
        gpu_line: "n/a".to_string(),
        actual_params: String::new(),
        versions: None,
        gpu: None,
        metrics: None,
        models: None,
        decode_tps: None,
        prefill_tps: None,
    };

    let health = match api.health() {
        Ok(h) => h,
        Err(_) => {
            snap.engine_procs = count_engine_procs();
            snap.gpu_line = gpu_line();
            return snap;
        }
    };
    snap.up = true;
    snap.loaded = health.get("loaded").and_then(|x| x.as_bool()).unwrap_or(false);
    snap.max_context = i64_field(&health, "max_context");
    snap.model = str_field(&health, "model");
    snap.family = str_field(&health, "family");
    snap.engine_procs = count_engine_procs();
    snap.gpu_line = gpu_line();

    let models = api.get("/v1/models").ok();
    let status = api.get("/v1/status").ok();

    snap.models = models.clone();

    if let Some(m) = &models {
        if let Some(data) = m.get("data").and_then(|d| d.as_array()) {
            for item in data {
                let id = str_field(item, "id");
                if !id.is_empty() && id != snap.model {
                    snap.aliases.push(id);
                }
            }
        }
    }

    if let Some(s) = &status {
        let activity = s.get("activity").cloned().unwrap_or(Value::Null);
        snap.requests = i64_field(&activity, "requests");
        snap.in_flight = i64_field(&activity, "in_flight");
        snap.uptime_s = i64_field(s, "uptime_s");
        if let Some(t) = s.get("last_timings") {
            snap.decode_tps = t.get("predicted_per_second").and_then(|x| x.as_f64());
            snap.prefill_tps = t.get("prompt_per_second").and_then(|x| x.as_f64());
        }
        if let Some(machine) = s.get("machine") {
            if let Some(gpu) = machine.get("gpu") {
                snap.gpu = Some(GpuInfo {
                    name: Some(str_field(gpu, "name")).filter(|n| !n.is_empty()),
                    used_mib: f64_field(gpu, "used_mib"),
                    total_mib: f64_field(gpu, "total_mib"),
                    util_pct: f64_field(gpu, "util_pct"),
                    temp_c: f64_field(gpu, "temp_c"),
                });
            }
        }
    }

    // Actual engine parameters come from the loaded engine's /metrics.
    if snap.loaded {
        if let Ok(metrics) = api.get("/metrics") {
            snap.metrics = Some(metrics.clone());
            let engine = metrics.get("engine").cloned().unwrap_or(Value::Null);
            let mut parts: Vec<String> = Vec::new();
            let kv = str_field(&engine, "kv");
            if !kv.is_empty() {
                parts.push(format!("KV {kv}"));
            }
            let ctx = i64_field(&engine, "context");
            if ctx > 0 {
                parts.push(format!("上下文 {ctx}"));
                snap.running_ctx = ctx;
            }
            let prefill = i64_field(&engine, "prefill_cap");
            if prefill > 0 {
                parts.push(format!("预填 {prefill}"));
            }
            let mtp_max = i64_field(&engine, "mtp_max");
            if mtp_max > 0 {
                parts.push(format!("MTP spec {mtp_max}"));
            } else {
                parts.push("MTP 关".to_string());
            }
            let kv_resident = i64_field(&engine, "kv_resident");
            if kv_resident > 0 {
                parts.push(format!("KV 常驻 {kv_resident}"));
            }
            let vision_on = status
                .as_ref()
                .and_then(|s| s.get("vision"))
                .and_then(|v| v.get("enabled"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            parts.push(if vision_on { "视觉 开" } else { "视觉 关" }.to_string());
            let expert_slots = i64_field(&engine, "expert_slots");
            if expert_slots > 0 {
                parts.push(format!("专家槽 {expert_slots}"));
            }
            if let Some(vram_free) = engine.get("vram_free_mib").and_then(|x| x.as_i64()) {
                parts.push(format!("显存空闲 {vram_free} MiB"));
            }
            snap.actual_params = parts.join(" · ");
        }
    }

    if snap.loaded && snap.running_ctx == 0 {
        snap.running_ctx = snap.max_context;
    }
    snap
}

/// Engine process count (strata / strata-vision), like Get-Process.
/// Refresh processes only (new_all() can fail on odd hardware and would
/// silently report 0).
pub fn count_engine_procs() -> usize {
    let sys = match sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing()
            .with_processes(sysinfo::ProcessRefreshKind::everything()),
    ) {
        Ok(s) => s,
        Err(_) => return 0,
    };
    sys.processes()
        .values()
        .filter(|p| {
            let mut n = p.name().to_string_lossy().to_lowercase();
            if let Some(stripped) = n.strip_suffix(".exe") {
                n = stripped.to_string();
            }
            n == "strata" || n == "strata-vision"
        })
        .count()
}

/// nvidia-smi memory.used,memory.free first line, like the PS console.
fn gpu_line() -> String {
    match std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used,memory.free", "--format=csv,noheader"])
        .creation_flags(0x08000000)
        .output()
    {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            text.lines()
                .next()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| "n/a".to_string())
        }
        _ => "n/a".to_string(),
    }
}

fn local_app_data() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("LOCALAPPDATA") {
        return Some(PathBuf::from(v));
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        return Some(PathBuf::from(home).join("AppData").join("Local"));
    }
    if let Ok(home) = std::env::var("HOME") {
        return Some(PathBuf::from(home).join(".local").join("share"));
    }
    None
}

fn read_version_file(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// BUILD.json carries version/source/commit/archs/… — show only the version
/// (like dashboard_server.py), not the whole JSON.
fn read_build_version(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("version")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn scan_build_json_dirs(dir: &Path) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(v) = read_build_version(&path.join("BUILD.json")) {
            out.insert(name, v);
        }
    }
    out
}

fn desktop_app_version(exe: &Path) -> Option<String> {
    if !exe.is_file() {
        return None;
    }
    #[cfg(windows)]
    {
        let script = format!("(Get-Item '{}').VersionInfo.ProductVersion", exe.display());
        if let Ok(o) = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", &script])
            .creation_flags(0x08000000)
            .output()
        {
            if o.status.success() {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Local Strata component versions (like dashboard_server.py /api/versions).
/// `current_engine` is taken from the metrics engine block when available.
pub fn collect_versions(cfg: &AppConfig, metrics: Option<&Value>) -> Versions {
    let strata_dir = PathBuf::from(&cfg.strata_dir);
    let mut versions = Versions {
        desktop_app: desktop_app_version(&strata_dir.join("strata-desktop.exe")),
        control: read_version_file(&strata_dir.join("control").join("VERSION")),
        current_engine: None,
        engine_components: BTreeMap::new(),
        shape_engines: BTreeMap::new(),
    };

    if let Some(lad) = local_app_data() {
        let strata_app = lad.join("Strata");
        versions.engine_components = scan_build_json_dirs(&strata_app.join("components").join("engine"));
        // shapes/<name>/engine/<version>/BUILD.json
        let shapes = strata_app.join("components").join("shapes");
        if shapes.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&shapes) {
                for entry in entries.flatten() {
                    let shape_dir = entry.path();
                    if !shape_dir.is_dir() {
                        continue;
                    }
                    let shape_name = shape_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let engine_dir = shape_dir.join("engine");
                    if let Ok(ver_entries) = std::fs::read_dir(&engine_dir) {
                        for ver in ver_entries.flatten() {
                            let vpath = ver.path();
                            if let Some(v) = read_build_version(&vpath.join("BUILD.json")) {
                                versions.shape_engines.insert(shape_name, v);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(m) = metrics {
        let engine = m.get("engine").cloned().unwrap_or(Value::Null);
        let v = str_field(&engine, "version");
        if v.is_empty() {
            let v2 = str_field(&engine, "engine");
            if !v2.is_empty() {
                versions.current_engine = Some(v2);
            }
        } else {
            versions.current_engine = Some(v);
        }
    }
    versions
}

pub fn now_secs_pub() -> u64 {
    now_secs()
}
