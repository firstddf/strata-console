//! Preset scanning + visibility (mirrors Load-Presets / preset-visibility.json).

use crate::draft;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct PresetInfo {
    pub path: PathBuf,
    pub name: String,
    /// Path relative to the presets dir with '/' separators (visibility key).
    pub rel: String,
    #[allow(dead_code)]
    pub archived: bool,
    pub show: bool,
    pub tokens: i64,
    #[allow(dead_code)]
    pub label: String,
    pub model_key: String,
    pub model_display: String,
    /// Dropdown text: "name | label | compact summary".
    pub text: String,
    #[allow(dead_code)]
    pub summary: String,
    pub fingerprint: String,
}

fn rel_path(path: &Path, root: &Path) -> String {
    let root_str = root.to_string_lossy();
    let full = path.to_string_lossy();
    let rel = full
        .strip_prefix(root_str.as_ref())
        .unwrap_or(&full)
        .trim_start_matches(['\\', '/'])
        .replace('\\', "/");
    rel
}

/// Scan `<presets_dir>/*.json` and `<presets_dir>/archive/*.json`.
/// Default visibility: hide `archive/*` and leading `_` files; the
/// visibility map overrides per file. Sorted by (tokens, name).
pub fn load_presets(preset_dir: &Path, visibility: &BTreeMap<String, bool>) -> Vec<PresetInfo> {
    let mut list: Vec<PresetInfo> = Vec::new();
    let mut dirs = vec![preset_dir.to_path_buf()];
    let archive = preset_dir.join("archive");
    if archive.is_dir() {
        dirs.push(archive);
    }
    for dir in &dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if path
                .extension()
                .map(|e| !e.eq_ignore_ascii_case("json"))
                .unwrap_or(true)
            {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(_) => continue,
            };
            let j: serde_json::Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let n = draft::config_tokens(&j);
            if n <= 0 {
                continue;
            }
            let label = draft::fmt_context_label(n);
            let summary = draft::preset_summary(&j);
            let fp = draft::fingerprint(&j);
            let (model_key, model_display) = draft::preset_model(&j);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let rel = rel_path(&path, preset_dir);
            let archived = rel.starts_with("archive/");
            let mut show = !archived && !name.starts_with('_');
            if let Some(&v) = visibility.get(&rel) {
                show = v;
            }
            let key_summary = summary
                .strip_prefix("预设参数：")
                .unwrap_or(&summary)
                .to_string();
            let compact = key_summary
                .replace("MTP spec ", "MTP ")
                .replace("KV 常驻 ", "常驻 ")
                .replace("视觉 开", "视觉开")
                .replace("视觉 关", "视觉关")
                .replace("思考 开", "思考开")
                .replace("思考 关", "思考关");
            let text = format!("{} | {} | {}", name, label, compact);
            list.push(PresetInfo {
                path,
                name,
                rel,
                archived,
                show,
                tokens: n,
                label,
                model_key,
                model_display,
                text,
                summary,
                fingerprint: fp,
            });
        }
    }
    list.sort_by(|a, b| a.tokens.cmp(&b.tokens).then_with(|| a.name.cmp(&b.name)));
    list
}

/// Read preset-visibility.json (rel path -> bool). Missing/corrupt => empty.
pub fn load_visibility(path: &Path) -> BTreeMap<String, bool> {
    let mut map: BTreeMap<String, bool> = BTreeMap::new();
    if !path.is_file() {
        return map;
    }
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(&text) {
            for (k, v) in obj {
                if let Some(b) = v.as_bool() {
                    map.insert(k, b);
                }
            }
        }
    }
    map
}

/// Write the visibility map back (UTF-8, no BOM).
pub fn save_visibility(path: &Path, map: &BTreeMap<String, bool>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let obj: serde_json::Map<String, serde_json::Value> = map
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::json!(v)))
        .collect();
    std::fs::write(path, serde_json::to_string_pretty(&obj).unwrap_or_default())
}