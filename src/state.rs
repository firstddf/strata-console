//! Shared application state + all business logic (draft model, presets,
//! service actions, status text). Mirrors strata-router-gui.ps1 semantics.

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::api::RouterApi;
use crate::config::{AppConfig, GuiSettings, LoadedConfig};
use crate::draft;
use crate::presets::{self, PresetInfo};
use crate::service;
use crate::status::{self, StatusSnapshot, Versions};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const THINKING_LEVELS: [&str; 4] = ["off", "low", "high", "xhigh"];
pub const THINKING_LABELS: [&str; 4] = ["关 (off)", "low", "high", "xhigh"];
pub const BASE_CTX: [i64; 5] = [131072, 262144, 524288, 819200, 1048576];
pub const BASE_PREFILL: [i64; 3] = [4096, 8192, 16384];
pub const BASE_VRAM: [i64; 6] = [512, 1280, 2048, 4096, 8192, 16384];

#[derive(PartialEq, Clone, Copy)]
pub enum View {
    Console,
    Monitor,
    Setup,
}

pub struct CoreState {
    pub config: AppConfig,
    pub settings: GuiSettings,
    pub settings_path: PathBuf,
    pub first_run: bool,
    pub api: RouterApi,

    // ---- draft model (待应用底稿) ----
    pub draft: Option<Value>,
    pub draft_source_name: String,
    pub draft_source_path: PathBuf,
    pub draft_dirty: bool,
    pub suppress_events: bool,
    /// True when the draft is a Qwen4 config (controls apply); false for
    /// nemochonk (only --ctx + reasoning_effort apply).
    pub controls_qwen4: bool,

    // ---- control selections ----
    pub thinking_idx: usize,
    pub ctx_values: Vec<i64>,
    pub ctx_idx: usize,
    pub prefill_values: Vec<i64>,
    pub prefill_idx: usize,
    pub vram_values: Vec<i64>,
    pub vram_idx: usize,
    pub mtp_on: bool,
    pub mtp_enabled: bool,

    // ---- presets ----
    pub all_presets: Vec<PresetInfo>,
    pub presets: Vec<PresetInfo>,
    pub visibility: BTreeMap<String, bool>,
    pub model_key: String,
    pub model_keys: Vec<String>,
    pub model_names: BTreeMap<String, String>,
    pub preset_sel: i32,

    // ---- status ----
    pub status: StatusSnapshot,
    versions_cached: Option<(u64, Versions)>,

    // ---- service ----
    pub child: Option<Child>,
    pub busy: Option<String>,

    // ---- ui ----
    pub view: View,
    pub show_visibility_dialog: bool,
    /// (rel path, display text, checked) for the visibility dialog.
    pub vis_checks: Vec<(String, String, bool)>,
    pub message: Option<(bool, String)>,
    pub really_exit: bool,
    pub hidden: bool,
    #[allow(dead_code)]
    pub start_tray: bool,
    pub show_request: bool,
    pub exit_request: bool,
    /// Whether the tray icon was created. When false, hiding falls back to a
    /// minimized taskbar entry so there is always a way back to the window.
    pub tray_ok: bool,
    /// egui context, set from the CreationContext so background threads can
    /// wake the GUI (request_repaint).
    pub ctx: Option<egui::Context>,

    // ---- setup form (first run) ----
    pub setup_strata: String,
    pub setup_router: String,
    pub setup_models: String,
    pub setup_host: String,
    pub setup_port: String,

    // ---- self-screenshot target (--screenshot PATH) ----
    pub screenshot_path: Option<String>,
}

fn build_number_options(base: &[i64], current: i64) -> Vec<i64> {
    let mut vals: Vec<i64> = base.to_vec();
    if current > 0 && !vals.contains(&current) {
        vals.push(current);
        vals.sort();
    }
    vals
}

fn parse_i64(s: &str) -> i64 {
    s.trim().parse::<i64>().unwrap_or(0)
}

/// Save-as containment: the target's parent must canonicalize to the presets
/// dir or to a directory under it. Canonicalizing both sides keeps the
/// comparison free of Windows `\\?\` verbatim prefixes and case differences
/// (a plain string prefix test never matched, 2026-12-25 fix).
fn path_under(root: &Path, full: &Path) -> bool {
    full.parent()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .is_some_and(|p| p.starts_with(root))
}

/// Local timestamp yyyyMMdd-HHmmssfff (PowerShell Get-Date on Windows,
/// UTC fallback elsewhere). Used for backup file names.
fn timestamp_now() -> String {
    #[cfg(windows)]
    {
        if let Ok(o) = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", "Get-Date -Format yyyyMMdd-HHmmssfff"])
            .creation_flags(0x08000000)
            .output()
        {
            if o.status.success() {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    // days-since-epoch → civil date (Howard Hinnant's algorithm)
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}{:03}",
        y,
        m,
        d,
        rem / 3600,
        (rem / 60) % 60,
        rem % 60,
        millis
    )
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Run a service verb WITHOUT borrowing `CoreState`, so the caller can do it
/// while NOT holding the state lock. The GUI worker clones api/config and
/// takes the child, runs the verb here lock-free (the long steps — unload /
/// UAC / health poll / engine load — happen inside), then re-locks to record
/// the result. Returns (ok, message).
pub fn run_service_verb(
    api: &RouterApi,
    cfg: &AppConfig,
    child: &mut Option<Child>,
    verb: &str,
) -> (bool, String) {
    let res = match verb {
        "start" => service::service_start(api, cfg, child),
        "stop" => service::service_stop(api, cfg, child),
        "restart" => service::service_restart(api, cfg, child),
        "load" => api.load().map(|_| service::ActionOutcome::Ok("load 完成".to_string())),
        "unload" => api
            .unload()
            .map(|_| service::ActionOutcome::Ok("unload 完成".to_string())),
        _ => Ok(service::ActionOutcome::Ok(String::new())),
    };
    match res {
        Ok(service::ActionOutcome::AlreadyUp) => (
            true,
            "服务已在运行。要应用当前参数或切换上下文档位请点【重启服务】。".to_string(),
        ),
        Ok(service::ActionOutcome::Ok(msg)) => (true, msg),
        Err(e) => (false, format!("操作 {verb} 失败或 UAC 被取消（{e}）。")),
    }
}

impl CoreState {
    pub fn new(loaded: LoadedConfig, start_tray: bool) -> Self {
        let api_key = loaded.config.resolve_api_key();
        let api = RouterApi::new(&loaded.config.base_url(), &api_key);
        let mut st = Self {
            config: loaded.config,
            settings: loaded.settings,
            settings_path: loaded.settings_path,
            first_run: loaded.first_run,
            api,
            draft: None,
            draft_source_name: String::new(),
            draft_source_path: PathBuf::new(),
            draft_dirty: false,
            suppress_events: false,
            controls_qwen4: false,
            thinking_idx: 0,
            ctx_values: BASE_CTX.to_vec(),
            ctx_idx: 0,
            prefill_values: BASE_PREFILL.to_vec(),
            prefill_idx: 0,
            vram_values: BASE_VRAM.to_vec(),
            vram_idx: 0,
            mtp_on: false,
            mtp_enabled: false,
            all_presets: Vec::new(),
            presets: Vec::new(),
            visibility: BTreeMap::new(),
            model_key: String::new(),
            model_keys: Vec::new(),
            model_names: BTreeMap::new(),
            preset_sel: -1,
            status: StatusSnapshot {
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
            },
            versions_cached: None,
            child: None,
            busy: None,
            view: View::Console,
            show_visibility_dialog: false,
            vis_checks: Vec::new(),
            message: None,
            really_exit: false,
            hidden: start_tray,
            start_tray,
            show_request: false,
            exit_request: false,
            tray_ok: true,
            ctx: None,
            setup_strata: String::new(),
            setup_router: String::new(),
            setup_models: String::new(),
            setup_host: "127.0.0.1".to_string(),
            setup_port: "9931".to_string(),
            screenshot_path: None,
        };
        // Pre-fill the first-run setup form from the loaded config.
        st.setup_strata = st.config.strata_dir.clone();
        st.setup_router = st.config.router_dir.clone();
        st.setup_models = st.config.models_dir.clone();
        st.setup_host = st.config.host.clone();
        st.setup_port = st.config.port.to_string();
        if loaded.first_run {
            st.view = View::Setup;
        }
        st.refresh_preset_list();
        st
    }

    pub fn set_message(&mut self, ok: bool, text: &str) {
        self.message = Some((ok, text.to_string()));
    }

    // ------------------------------------------------------------------
    // Presets / model selection
    // ------------------------------------------------------------------

    pub fn refresh_preset_list(&mut self) {
        self.visibility = presets::load_visibility(&self.config.visibility_file());
        self.all_presets = presets::load_presets(&self.config.presets_dir(), &self.visibility);
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        for p in &self.all_presets {
            names.entry(p.model_key.clone()).or_insert_with(|| p.model_display.clone());
        }
        self.model_keys = names.keys().cloned().collect();
        self.model_names = names;
        if self.model_key.is_empty() || !self.model_keys.contains(&self.model_key) {
            // Default: prefer qwen4 (like the PS console), else the first family.
            self.model_key = if self.model_keys.iter().any(|k| k == "qwen4") {
                "qwen4".to_string()
            } else {
                self.model_keys.first().cloned().unwrap_or_default()
            };
        }
        self.fill_preset_combo();
        if self.draft.is_none() {
            self.initialize_draft_from_active();
        } else {
            self.sync_preset_selection();
        }
    }

    /// Visible presets of the selected model family (like Fill-PresetCombo).
    pub fn fill_preset_combo(&mut self) {
        let key = self.model_key.clone();
        self.presets = self
            .all_presets
            .iter()
            .filter(|p| p.show && p.model_key == key)
            .cloned()
            .collect();
        self.preset_sel = -1;
    }

    /// Select the visible preset whose fingerprint equals the draft.
    pub fn sync_preset_selection(&mut self) {
        let mut idx: i32 = -1;
        if let Some(d) = &self.draft {
            let fp = draft::fingerprint(d);
            for (i, p) in self.presets.iter().enumerate() {
                if p.fingerprint == fp {
                    idx = i as i32;
                    break;
                }
            }
        }
        self.preset_sel = idx;
    }

    /// Model dropdown change: filter presets, load the first one.
    pub fn on_model_changed(&mut self, key: &str) {
        self.model_key = key.to_string();
        self.fill_preset_combo();
        if !self.presets.is_empty() {
            let p = self.presets[0].clone();
            if let Err(e) = self.load_draft_from_preset(&p) {
                self.set_message(false, &format!("读取参数文件失败：{e}"));
            }
        }
    }

    // ------------------------------------------------------------------
    // Draft model
    // ------------------------------------------------------------------

    pub fn set_controls_from_draft(&mut self) {
        let Some(draft_cfg) = self.draft.clone() else { return };
        self.controls_qwen4 = draft::is_qwen4(&draft_cfg);

        let lvl = draft::qwen4_thinking_level(&draft_cfg);
        self.thinking_idx = THINKING_LEVELS
            .iter()
            .position(|&l| l == lvl)
            .unwrap_or(0);

        let ctx = draft::config_tokens(&draft_cfg);
        self.ctx_values = build_number_options(&BASE_CTX, ctx);
        self.ctx_idx = self
            .ctx_values
            .iter()
            .position(|&v| v == ctx)
            .unwrap_or(0);

        let pf = parse_i64(&draft::arg_value(&draft_cfg, "--prefill").unwrap_or_default());
        self.prefill_values = build_number_options(&BASE_PREFILL, pf);
        self.prefill_idx = self
            .prefill_values
            .iter()
            .position(|&v| v == pf)
            .unwrap_or(0);

        let vr = parse_i64(&draft::arg_value(&draft_cfg, "--vram-reserve-mib").unwrap_or_default());
        self.vram_values = build_number_options(&BASE_VRAM, vr);
        self.vram_idx = self
            .vram_values
            .iter()
            .position(|&v| v == vr)
            .unwrap_or(0);

        self.mtp_on = draft::qwen4_mtp_on(&draft_cfg);
        self.mtp_enabled = !draft::str_field(&draft_cfg, "qwen4_mtp").trim().is_empty();
    }

    /// Write control choices into the draft (like Invoke-DraftControlsChanged).
    pub fn on_controls_changed(&mut self) {
        if self.suppress_events || self.draft.is_none() {
            return;
        }
        if let Err(e) = self.apply_controls_to_draft() {
            self.set_message(false, &format!("参数修改失败：{e}"));
            self.set_controls_from_draft();
        } else {
            self.draft_dirty = true;
        }
    }

    pub fn apply_controls_to_draft(&mut self) -> Result<(), String> {
        let Some(mut d) = self.draft.clone() else {
            return Ok(());
        };
        let level = THINKING_LEVELS
            .get(self.thinking_idx)
            .copied()
            .ok_or_else(|| "思考档下拉没有选中值。".to_string())?;
        let ctx = *self
            .ctx_values
            .get(self.ctx_idx)
            .ok_or_else(|| "上下文下拉没有选中值。".to_string())?;
        if draft::is_qwen4(&d) {
            let pf = *self
                .prefill_values
                .get(self.prefill_idx)
                .ok_or_else(|| "预填下拉没有选中值。".to_string())?;
            let vr = *self
                .vram_values
                .get(self.vram_idx)
                .ok_or_else(|| "预留显存下拉没有选中值。".to_string())?;
            draft::apply_qwen4_controls(&mut d, level, ctx, pf, vr, self.mtp_on)?;
        } else {
            draft::apply_nemochonk_controls(&mut d, level, ctx)?;
        }
        self.draft = Some(d);
        Ok(())
    }

    pub fn load_draft_from_preset(&mut self, p: &PresetInfo) -> Result<(), String> {
        let text = std::fs::read_to_string(&p.path).map_err(|e| e.to_string())?;
        let j: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let (key, _) = draft::preset_model(&j);
        if key != p.model_key {
            return Err(format!("不是 {} 配置：{}", p.model_key, p.name));
        }
        self.draft = Some(j);
        self.draft_source_name = p.name.clone();
        self.draft_source_path = p.path.clone();
        self.draft_dirty = false;
        self.set_controls_from_draft();
        self.sync_preset_selection();
        Ok(())
    }

    /// Read any complete router config JSON into the draft (task book:
    /// 「读取配置 JSON…」读入任意完整路由器配置回填).
    pub fn load_draft_from_json_file(&mut self, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if text.trim().is_empty() {
            return Err(format!("配置文件为空：{}", path.display()));
        }
        let j: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let args_empty = j
            .get("args")
            .and_then(|a| a.as_array())
            .map(|a| a.is_empty())
            .unwrap_or(true);
        if args_empty {
            return Err("配置缺少 args。".to_string());
        }
        self.draft = Some(j);
        self.draft_source_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.draft_source_path = path.to_path_buf();
        self.draft_dirty = false;
        self.set_controls_from_draft();
        self.sync_preset_selection();
        Ok(())
    }

    /// Initialize the draft from strata-router.json, else the first preset.
    pub fn initialize_draft_from_active(&mut self) {
        let cfg_path = self.config.router_config_path();
        if cfg_path.is_file() {
            if let Ok(text) = std::fs::read_to_string(&cfg_path) {
                if let Ok(j) = serde_json::from_str::<Value>(&text) {
                    let args_ok = j
                        .get("args")
                        .and_then(|a| a.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false);
                    if (draft::is_qwen4(&j) || draft::is_nemochonk(&j)) && args_ok {
                        // Follow the active config's family in the model dropdown.
                        let (fam, _) = draft::preset_model(&j);
                        if self.model_keys.iter().any(|k| *k == fam) && fam != self.model_key {
                            self.model_key = fam;
                            self.fill_preset_combo();
                        }
                        self.draft = Some(j);
                        self.draft_source_name = "strata-router.json（当前生效）".to_string();
                        self.draft_source_path = cfg_path.clone();
                        self.draft_dirty = false;
                        self.set_controls_from_draft();
                        let fp = draft::fingerprint(&self.draft.clone().unwrap());
                        for p in &self.presets {
                            if p.fingerprint == fp {
                                self.draft_source_name = p.name.clone();
                                self.draft_source_path = p.path.clone();
                                break;
                            }
                        }
                        self.sync_preset_selection();
                        return;
                    }
                }
            }
        }
        if !self.presets.is_empty() {
            let p = self.presets[0].clone();
            let _ = self.load_draft_from_preset(&p);
            return;
        }
        self.draft = None;
        self.draft_source_name = String::new();
        self.draft_source_path = PathBuf::new();
        self.draft_dirty = false;
    }

    /// Pick up an outside edit of strata-router.json while the draft is
    /// clean and still came from that file (like Sync-DraftFromActiveIfClean).
    pub fn sync_draft_from_active_if_clean(&mut self) {
        if self.draft.is_none() || self.draft_dirty {
            return;
        }
        let cfg_path = self.config.router_config_path();
        if self.draft_source_path != cfg_path || !cfg_path.is_file() {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&cfg_path) else { return };
        let Ok(active) = serde_json::from_str::<Value>(&text) else { return };
        if !(draft::is_qwen4(&active) || draft::is_nemochonk(&active)) {
            return;
        }
        if active
            .get("args")
            .and_then(|a| a.as_array())
            .map(|a| a.is_empty())
            .unwrap_or(true)
        {
            return;
        }
        if draft::fingerprint(&active) == draft::fingerprint(self.draft.as_ref().unwrap()) {
            return;
        }
        self.draft = Some(active);
        self.draft_source_name = "strata-router.json（当前生效）".to_string();
        self.draft_source_path = cfg_path;
        self.draft_dirty = false;
        self.set_controls_from_draft();
        let fp = draft::fingerprint(&self.draft.clone().unwrap());
        for p in &self.presets {
            if p.fingerprint == fp {
                self.draft_source_name = p.name.clone();
                self.draft_source_path = p.path.clone();
                break;
            }
        }
        self.sync_preset_selection();
    }

    /// Write the draft back to strata-router.json (backup first) so the
    /// service reads it. Like Apply-DraftConfig.
    pub fn apply_draft_config(&mut self) -> Result<(), String> {
        let d = self
            .draft
            .clone()
            .ok_or_else(|| "没有可应用的配置。".to_string())?;
        let arch = draft::str_field(&d, "arch");
        if !(draft::is_qwen4(&d) || draft::is_nemochonk(&d)) {
            return Err(format!("当前配置不是 Qwen4/NemoChonk（arch={arch}），已拒绝写回。"));
        }
        self.apply_controls_to_draft()?;
        let d = self.draft.clone().unwrap();

        let new_fp = draft::fingerprint(&d);
        let cfg_path = self.config.router_config_path();
        let mut old_fp = String::new();
        if cfg_path.is_file() {
            if let Ok(text) = std::fs::read_to_string(&cfg_path) {
                if let Ok(active) = serde_json::from_str::<Value>(&text) {
                    old_fp = draft::fingerprint(&active);
                }
            }
        }
        if old_fp != new_fp {
            if cfg_path.is_file() {
                let _ = std::fs::create_dir_all(self.config.backup_dir());
                let bak = self
                    .config
                    .backup_dir()
                    .join(format!("strata-router.json.bak-{}", timestamp_now()));
                let _ = std::fs::copy(&cfg_path, &bak);
            }
            std::fs::write(&cfg_path, serde_json::to_string_pretty(&d).unwrap_or_default())
                .map_err(|e| e.to_string())?;
        }
        self.draft = Some(d);
        self.draft_dirty = false;
        self.draft_source_name = "strata-router.json".to_string();
        self.draft_source_path = cfg_path;
        self.sync_preset_selection();
        Ok(())
    }

/// Save the draft as a preset file inside the presets dir.
pub fn save_draft_as_preset_file(&mut self, path: &Path) -> Result<PathBuf, String> {
        if self.draft.is_none() {
            return Err("没有可保存的配置。".to_string());
        }
        if path.as_os_str().is_empty() {
            return Err("没有文件名。".to_string());
        }
        let mut full = path.to_path_buf();
        if full
            .extension()
            .map(|e| !e.eq_ignore_ascii_case("json"))
            .unwrap_or(true)
        {
            full.set_extension("json");
        }
        // absolute path
        if full.is_relative() {
            if let Ok(cwd) = std::env::current_dir() {
                full = cwd.join(full);
            }
        }
        let preset_root = std::fs::canonicalize(self.config.presets_dir())
            .unwrap_or_else(|_| self.config.presets_dir());
        if !path_under(&preset_root, &full) {
            return Err(format!(
                "只能另存到参数文件目录：{}",
                self.config.presets_dir().to_string_lossy()
            ));
        }
        let _ = std::fs::create_dir_all(&preset_root);
        self.apply_controls_to_draft()?;
        let d = self.draft.clone().unwrap();
        std::fs::write(&full, serde_json::to_string_pretty(&d).unwrap_or_default())
            .map_err(|e| e.to_string())?;
        self.draft = Some(d);
        self.draft_dirty = false;
        self.draft_source_name = full
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.draft_source_path = full.clone();
        self.refresh_preset_list();
        Ok(full)
    }

    pub fn save_as_default_file_name(&self) -> String {
        let Some(d) = &self.draft else {
            return "qwen4-custom.json".to_string();
        };
        let ctx = draft::config_tokens(d);
        let prefix = if draft::is_nemochonk(d) { "nemochonk" } else { "qwen4" };
        let level = if draft::is_qwen4(d) {
            draft::qwen4_thinking_level(d)
        } else {
            draft::str_field(d, "reasoning_effort")
        };
        if draft::is_nemochonk(d) {
            format!(
                "{}-custom-{}-think-{}.json",
                prefix,
                draft::fmt_context_label(ctx),
                level
            )
        } else {
            let mtp = if draft::qwen4_mtp_on(d) { "mtpon" } else { "mtpoff" };
            format!(
                "{}-custom-{}-think-{}-{}.json",
                prefix,
                draft::fmt_context_label(ctx),
                level,
                mtp
            )
        }
    }

    /// Probe the local monitor proxy (dashboard_server.py on 9933) and start
    /// it when dead; blocks up to ~10 s waiting for it to answer. The Rust
    /// console replaces the PS-era on-demand launcher (strata-router-monitor*.ps1).
    pub fn ensure_monitor_server(&self) -> Result<(), String> {
        let url = format!("http://{}:9933/api/ping", self.config.host);
        if crate::api::monitor_probe_ok(&url) {
            return Ok(());
        }
        let py = self.config.control_python();
        let srv = self.config.router_dir_path().join("dashboard_server.py");
        let mut cmd = std::process::Command::new(&py);
        cmd.arg("-u")
            .arg(&srv)
            .current_dir(self.config.router_dir_path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        cmd.spawn()
            .map_err(|e| format!("监控服务启动失败：{e}"))?;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if crate::api::monitor_probe_ok(&url) {
                return Ok(());
            }
        }
        Err("监控服务启动超时：9933 无响应。".to_string())
    }

    // ------------------------------------------------------------------
    // Visibility dialog
    // ------------------------------------------------------------------

    pub fn open_visibility_dialog(&mut self) {
        self.visibility = presets::load_visibility(&self.config.visibility_file());
        self.all_presets = presets::load_presets(&self.config.presets_dir(), &self.visibility);
        self.vis_checks = self
            .all_presets
            .iter()
            .map(|p| (p.rel.clone(), p.text.clone(), p.show))
            .collect();
        self.show_visibility_dialog = true;
    }

    pub fn save_visibility_dialog(&mut self) {
        let mut map: BTreeMap<String, bool> = BTreeMap::new();
        for (rel, _, checked) in &self.vis_checks {
            map.insert(rel.clone(), *checked);
        }
        self.visibility = map.clone();
        if let Err(e) = presets::save_visibility(&self.config.visibility_file(), &map) {
            self.set_message(false, &format!("保存失败：{e}"));
        }
        self.show_visibility_dialog = false;
        self.refresh_preset_list();
    }

    // ------------------------------------------------------------------
    // Service actions
    // ------------------------------------------------------------------

    /// Run a service verb while holding the lock (headless / CLI path). The
    /// GUI worker calls `run_service_verb` directly instead, so it can drop
    /// the lock for the duration of a long operation and keep the UI alive.
    pub fn run_service_action(&mut self, verb: &str) -> (bool, String) {
        self.busy = Some(verb.to_string());
        let res = run_service_verb(&self.api, &self.config, &mut self.child, verb);
        self.busy = None;
        res
    }

    /// Toggle boot autostart of the scheduled task (like the svcCheck handler).
    pub fn toggle_service_autostart(&mut self, on: bool) -> Result<(), String> {
        self.settings.service_auto_start = on;
        let _ = crate::config::save_settings(&self.settings_path, &self.settings);
        service::service_autostart_set(&self.config, on)?;
        Ok(())
    }

    /// Toggle console autostart (registry Run key / XDG).
    pub fn toggle_console_autostart(&mut self, on: bool) -> Result<(), String> {
        self.settings.console_auto_start = on;
        let _ = crate::config::save_settings(&self.settings_path, &self.settings);
        crate::autostart::set_console_autostart(on)?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Status refresh
    // ------------------------------------------------------------------

    /// Apply a freshly collected status snapshot (caller holds the lock). The
    /// slow collection is done OUTSIDE the lock by the GUI status thread (it
    /// clones api/config and calls `status::collect_status`); this only does
    /// the cheap state mutation.
    pub fn apply_status(&mut self, snap: StatusSnapshot) {
        self.sync_draft_from_active_if_clean();
        self.status = snap;
        let now = status::now_secs_pub();
        let stale = match &self.versions_cached {
            Some((t, _)) => now.saturating_sub(*t) > 60,
            None => true,
        };
        if stale {
            let v = status::collect_versions(&self.config, self.status.metrics.as_ref());
            self.versions_cached = Some((now, v));
        }
        if let Some((_, v)) = &self.versions_cached {
            self.status.versions = Some(v.clone());
        }
    }

    /// Collect + apply while holding the lock (headless, startup, manual
    /// refresh). The GUI status thread uses `apply_status` with a lock-free
    /// collection instead, so a slow /health or nvidia-smi call never stalls
    /// the UI thread.
    pub fn update_status(&mut self) {
        let snap = status::collect_status(&self.api, &self.config);
        self.apply_status(snap);
    }

    // ------------------------------------------------------------------
    // Display text (mirrors the PS console strings)
    // ------------------------------------------------------------------

    pub fn status_text(&self) -> String {
        if !self.status.up {
            return format!(
                "路由服务：DOWN（{} 无响应）\r\n\r\n点击【启动服务】启动计划任务（会弹 UAC）。\r\n若只是模型未加载（显示 unloaded）则服务是正常的，发请求或点【加载模型】即可。",
                self.config.base_url()
            );
        }
        let ctx_text = if self.status.loaded {
            format!(
                "{}（{}）",
                draft::fmt_context_label(self.status.running_ctx),
                self.status.running_ctx
            )
        } else {
            format!("未加载（预设 {}）", draft::fmt_context_label(self.status.max_context))
        };
        let state = if self.status.loaded {
            "loaded（已加载）"
        } else {
            "unloaded（空闲，首个请求会加载）"
        };
        let actual_line = if self.status.loaded {
            if self.status.actual_params.is_empty() {
                "实际加载参数：（/metrics 未返回引擎参数）".to_string()
            } else {
                format!("实际加载参数：{}", self.status.actual_params)
            }
        } else {
            "实际加载参数：模型未加载（下方“待应用参数”不是运行参数，加载后这里显示实际值）"
                .to_string()
        };
        let mut lines = vec![
            format!(
                "路由服务：UP    上下文={ctx_text}    请求数={}    进行中={}",
                self.status.requests, self.status.in_flight
            ),
            format!("模型：{}", self.status.model),
            format!(
                "模型状态：{}    engine 进程：{} 个    uptime={}s",
                state, self.status.engine_procs, self.status.uptime_s
            ),
            actual_line,
            format!("别名：{}", self.status.aliases.join(" / ")),
            format!("显存（已用, 空闲）：{}", self.status.gpu_line),
        ];
        if let Some(v) = &self.status.versions {
            let mut vlines: Vec<String> = Vec::new();
            if let Some(da) = &v.desktop_app {
                vlines.push(format!("Desktop App: {da}"));
            }
            if let Some(c) = &v.control {
                vlines.push(format!("Control: {c}"));
            }
            if let Some(ce) = &v.current_engine {
                vlines.push(format!("Engine (当前): {ce}"));
            }
            if self.status.family == "qwen4" {
                if let Some(q4) = v.shape_engines.get("q4_lite") {
                    vlines.push(format!("Shape Engine (q4_lite): {q4}"));
                }
            }
            if !vlines.is_empty() {
                lines.push(String::new());
                lines.push(String::new());
                lines.push("版本信息：".to_string());
                lines.extend(vlines);
            }
        }
        lines.join("\r\n")
    }

    /// (ctxNote text, is-green) — mirrors Update-ContextUi.
    pub fn ctx_note(&self) -> (String, bool) {
        let Some(d) = &self.draft else {
            return ("没有可用的配置（presets 目录）。".to_string(), false);
        };
        let mut same_active = false;
        if let Ok(text) = std::fs::read_to_string(self.config.router_config_path()) {
            if let Ok(active) = serde_json::from_str::<Value>(&text) {
                same_active = draft::fingerprint(&active) == draft::fingerprint(d);
            }
        }
        let draft_ctx = draft::config_tokens(d);
        let src = if self.draft_source_name.is_empty() {
            "未命名配置"
        } else {
            self.draft_source_name.as_str()
        };
        if self.status.loaded && self.status.running_ctx > 0 {
            if same_active && self.status.running_ctx == draft_ctx {
                (format!("当前生效：{src}"), true)
            } else {
                (
                    format!(
                        "待应用（点【重启服务】生效）：{src} · {}（{draft_ctx}）",
                        draft::fmt_context_label(draft_ctx)
                    ),
                    false,
                )
            }
        } else {
            (
                format!(
                    "模型未加载；待应用 {src} · {}（{draft_ctx}）",
                    draft::fmt_context_label(draft_ctx)
                ),
                false,
            )
        }
    }

    pub fn preset_info_text(&self) -> String {
        match &self.draft {
            None => "没有可用的配置（presets 目录）。".to_string(),
            Some(d) => draft::preset_summary(d).replacen("预设参数：", "待应用参数：", 1),
        }
    }

    pub fn draft_state_text(&self) -> String {
        if self.draft.is_none() {
            return String::new();
        }
        let src = if self.draft_source_name.is_empty() {
            "未命名配置"
        } else {
            self.draft_source_name.as_str()
        };
        if self.draft_dirty {
            format!("底稿：{src} · 已修改（未另存为参数文件）")
        } else {
            format!("底稿：{src} · 未修改")
        }
    }

    pub fn startup_note(&self) -> String {
        let svc = if self.settings.service_auto_start { "开" } else { "关" };
        let con = if self.settings.console_auto_start { "开" } else { "关" };
        format!(
            "开机自启：服务 {svc}（任务 \\{}） · 控制台 {con}（登录后缩托盘）",
            self.config.task_name
        )
    }

    /// Base URL copied by the 「复制服务地址」 button.
    pub fn base_url_v1(&self) -> String {
        format!("{}/v1", self.config.base_url())
    }
}

#[cfg(test)]
mod tests {
    use super::path_under;
    use std::fs;
    use std::path::Path;

    #[test]
    fn save_as_requires_presets_dir() {
        // %TEMP% is denied for test processes under the harness (Low IL vs
        // Medium label); the crate target dir is writable (cargo writes there).
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("save-as-test");
        let presets = base.join("presets");
        fs::create_dir_all(presets.join("archive")).unwrap();
        fs::create_dir_all(base.join("presets-backup")).unwrap();
        let root = fs::canonicalize(&presets).unwrap();
        assert!(path_under(&root, &presets.join("x.json")));
        assert!(path_under(&root, &presets.join("archive").join("x.json")));
        // sibling with the same string prefix must be rejected
        assert!(!path_under(&root, &base.join("presets-backup").join("x.json")));
        fs::remove_dir_all(&base).unwrap();
    }
}
