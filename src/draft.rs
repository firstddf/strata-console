//! Router-config JSON manipulation on `serde_json::Value`.
//!
//! The draft is kept as a raw JSON value so unknown fields survive
//! read/write round-trips (like the PowerShell console's PSObject draft).
//! All helpers mirror `strata-router-gui.ps1` semantics.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Stringify a config field the way PowerShell `"$($cfg.x)"` does.
pub fn str_field(cfg: &Value, key: &str) -> String {
    match cfg.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// Value of an argv flag (`--flag value`), like Get-ArgValue.
pub fn arg_value(args: &Value, flag: &str) -> Option<String> {
    let arr = args.get("args")?.as_array()?;
    for (i, v) in arr.iter().enumerate() {
        if v.as_str() == Some(flag) {
            if let Some(next) = arr.get(i + 1) {
                return next.as_str().map(|s| s.to_string());
            }
            return None;
        }
    }
    None
}

/// Context window in tokens: `--max-context` (qwen4), then `--ctx` (nemochonk).
/// Like Get-ConfigTokens.
pub fn config_tokens(cfg: &Value) -> i64 {
    for flag in ["--max-context", "--ctx"] {
        if let Some(v) = arg_value(cfg, flag) {
            if let Ok(n) = v.trim().parse::<i64>() {
                if n > 0 {
                    return n;
                }
            }
        }
    }
    0
}

/// Set (or replace) an argv flag value. Like Set-ArgValue.
pub fn set_arg_value(cfg: &mut Value, flag: &str, value: &str) {
    let mut list: Vec<String> = cfg
        .get("args")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    if let Some(idx) = list.iter().position(|x| x == flag) {
        if idx + 1 < list.len() {
            list[idx + 1] = value.to_string();
        } else {
            list.push(value.to_string());
        }
    } else {
        list.push(flag.to_string());
        list.push(value.to_string());
    }
    cfg["args"] = Value::Array(list.into_iter().map(Value::String).collect());
}

/// Remove a flag and its following non-`--` value tokens. Like Remove-ArgFlag.
pub fn remove_arg_flag(cfg: &mut Value, flag: &str) {
    let arr = cfg
        .get("args")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < arr.len() {
        if arr[i].as_str() == Some(flag) {
            i += 1;
            while i < arr.len() && !arr[i].as_str().is_some_and(|s| s.starts_with("--")) {
                i += 1;
            }
            continue;
        }
        out.push(arr[i].clone());
        i += 1;
    }
    cfg["args"] = Value::Array(out);
}

/// Which model family a config belongs to: arch first, model_name fallback.
/// Like Get-PresetModel. Returns (key, display).
pub fn preset_model(cfg: &Value) -> (String, String) {
    let arch = str_field(cfg, "arch");
    if arch.starts_with("qwen4") {
        return ("qwen4".to_string(), "Qwen4-35B-A3B".to_string());
    }
    if arch == "nemochonk" {
        return ("nemochonk".to_string(), "NemoChonk-Compact".to_string());
    }
    let mut name = str_field(cfg, "model_name");
    if name.is_empty() {
        name = arch;
    }
    if name.is_empty() {
        return ("unknown".to_string(), "unknown".to_string());
    }
    (name.clone(), name)
}

pub fn is_qwen4(cfg: &Value) -> bool {
    str_field(cfg, "arch").starts_with("qwen4")
}

pub fn is_nemochonk(cfg: &Value) -> bool {
    str_field(cfg, "arch") == "nemochonk"
}

/// Normalize a thinking/effort word. Like ConvertTo-Qwen4EffortLevel.
pub fn to_effort_level(word: &str) -> Option<String> {
    let w: String = word
        .trim()
        .to_lowercase()
        .replace('_', "-")
        .replace(' ', "-");
    match w.as_str() {
        "x-high" | "extra-high" | "extrahigh" => Some("xhigh".to_string()),
        "none" | "false" => Some("off".to_string()),
        "true" | "on" => Some("high".to_string()),
        "off" | "low" | "high" | "xhigh" => Some(w),
        _ => None,
    }
}

/// Resolve the Qwen4 thinking level. Like Get-Qwen4ThinkingLevel:
/// reasoning_effort wins; then effort; thinking off can win when it is the
/// person's own switch.
pub fn qwen4_thinking_level(cfg: &Value) -> String {
    let re = str_field(cfg, "reasoning_effort");
    if !re.trim().is_empty() {
        if let Some(lvl) = to_effort_level(&re) {
            return lvl;
        }
    }
    let effort = str_field(cfg, "effort").parse_ok_level();
    let switch = str_field(cfg, "thinking").parse_ok_level();
    if switch.as_deref() == Some("off") {
        if let Some(e) = &effort {
            if e != "off" {
                let written = str_field(cfg, "ui_thinking_written").parse_ok_level();
                if let Some(w) = written {
                    if w != "off" {
                        return "off".to_string();
                    }
                }
            }
        }
    }
    if let Some(e) = effort {
        return e;
    }
    if let Some(s) = switch {
        return s;
    }
    "off".to_string()
}

trait ParseLevel {
    fn parse_ok_level(&self) -> Option<String>;
}

impl ParseLevel for String {
    fn parse_ok_level(&self) -> Option<String> {
        if self.trim().is_empty() {
            None
        } else {
            to_effort_level(self)
        }
    }
}

/// Whether MTP is on for a Qwen4 config. Like Test-Qwen4MtpOn.
pub fn qwen4_mtp_on(cfg: &Value) -> bool {
    if str_field(cfg, "qwen4_mtp_mode").trim().to_lowercase() == "off" {
        return false;
    }
    if let Some(mtp) = cfg.get("mtp") {
        if !mtp.is_null() && mtp.as_bool() == Some(false) {
            return false;
        }
    }
    !str_field(cfg, "qwen4_mtp").trim().is_empty()
}

/// One-line preset summary. Like Get-PresetSummary.
pub fn preset_summary(cfg: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(kv) = arg_value(cfg, "--kv") {
        parts.push(format!("KV {kv}"));
    }
    if let Some(pf) = arg_value(cfg, "--prefill") {
        parts.push(format!("预填 {pf}"));
    }
    if let Some(vr) = arg_value(cfg, "--vram-reserve-mib") {
        parts.push(format!("显存预留 {vr}"));
    }
    let arch = str_field(cfg, "arch");
    if arch.starts_with("qwen4") {
        if qwen4_mtp_on(cfg) {
            let mut spec = str_field(cfg, "qwen4_mtp_spec");
            if spec.trim().is_empty() {
                spec = "3".to_string();
            }
            parts.push(format!("MTP 开 {spec}"));
        } else {
            parts.push("MTP 关".to_string());
        }
    } else if let Some(spec) = arg_value(cfg, "--spec") {
        parts.push(format!("MTP spec {spec}"));
    }
    if let Some(res) = arg_value(cfg, "--kv-resident") {
        parts.push(format!("KV 常驻 {res}"));
    }
    let has_vision = cfg
        .get("args")
        .and_then(|a| a.as_array())
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("--vision")));
    if has_vision {
        parts.push("视觉 开".to_string());
    } else {
        parts.push("视觉 关".to_string());
    }
    if arch.starts_with("qwen4") {
        let lvl = qwen4_thinking_level(cfg);
        if lvl == "off" {
            parts.push("思考 关".to_string());
        } else {
            parts.push(format!("思考 {lvl}"));
        }
    } else {
        let thinking = str_field(cfg, "thinking");
        let re = str_field(cfg, "reasoning_effort");
        if thinking == "off" {
            parts.push("思考 关".to_string());
        } else if re == "none" {
            parts.push("思考 关".to_string());
        } else if !re.is_empty() {
            parts.push(format!("思考 {re}"));
        }
    }
    format!("预设参数：{}", parts.join(" · "))
}

/// 128K / 1M style label. Like Format-ContextLabel.
pub fn fmt_context_label(n: i64) -> String {
    if n >= 1048576 && n % 1048576 == 0 {
        format!("{}M", n / 1048576)
    } else {
        format!("{}K", n / 1024)
    }
}

/// SHA-256 of the canonically sorted compact JSON. Like Get-ConfigFingerprint.
pub fn fingerprint(cfg: &Value) -> String {
    let canonical = canonical_compact(cfg);
    let mut h = Sha256::new();
    h.update(canonical.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02X}")).collect()
}

fn canonical_compact(v: &Value) -> String {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let parts: Vec<String> = entries
                .iter()
                .map(|(k, val)| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonical_compact(val)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(canonical_compact).collect();
            format!("[{}]", parts.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Write the Qwen4 control choices into the draft. Like
/// Apply-Qwen4ControlsToDraft.
pub fn apply_qwen4_controls(
    cfg: &mut Value,
    level: &str,
    ctx: i64,
    prefill: i64,
    vram: i64,
    mtp_on: bool,
) -> Result<(), String> {
    let switch = if level == "off" { "off" } else { "on" };
    cfg["effort"] = json!(level);
    cfg["thinking"] = json!(switch);
    cfg["ui_thinking_written"] = json!(switch);
    if cfg.get("reasoning_effort").is_some() {
        if let Some(obj) = cfg.as_object_mut() {
            obj.remove("reasoning_effort");
        }
    }

    set_arg_value(cfg, "--max-context", &ctx.to_string());
    set_arg_value(cfg, "--prefill", &prefill.to_string());
    set_arg_value(cfg, "--vram-reserve-mib", &vram.to_string());

    if mtp_on {
        if str_field(cfg, "qwen4_mtp").trim().is_empty() {
            return Err("该配置没有 qwen4_mtp 路径，不能开启 MTP。".to_string());
        }
        cfg["qwen4_mtp_mode"] = json!("auto");
        let spec = str_field(cfg, "qwen4_mtp_spec").trim().parse::<i64>().unwrap_or(0);
        if spec <= 0 {
            cfg["qwen4_mtp_spec"] = json!(3);
        }
        // 开启时由 serve 按 qwen4_mtp_spec 生成 --mtp ... --spec <K>
        remove_arg_flag(cfg, "--spec");
    } else {
        cfg["qwen4_mtp_mode"] = json!("off");
        // 关 MTP 时保留纯推理的 --spec 2（qwen4_kind 的 GGUF_PLAIN_SPEC 默认）
        set_arg_value(cfg, "--spec", "2");
    }
    // args_written 同步，避免 serve 的 user_args.capture 把改动误当成手工 user_args
    let args = cfg.get("args").cloned().unwrap_or_else(|| json!([]));
    cfg["args_written"] = args;
    Ok(())
}

/// Write the NemoChonk control choices into the draft: `--ctx` +
/// `reasoning_effort` (the nemochonk thinking field). MTP/prefill/vram do
/// not apply to this family.
pub fn apply_nemochonk_controls(cfg: &mut Value, level: &str, ctx: i64) -> Result<(), String> {
    set_arg_value(cfg, "--ctx", &ctx.to_string());
    let re = if level == "off" { "none" } else { level };
    cfg["reasoning_effort"] = json!(re);
    let args = cfg.get("args").cloned().unwrap_or_else(|| json!([]));
    cfg["args_written"] = args;
    Ok(())
}