# Changelog

## 0.0.2 (2026-12-25)

- Added `router/` service-side template (sanitized): service scripts
  (`run-strata-router.bat`, `strata-router.ps1/.cmd`, `install-strata-router.ps1`,
  `sync-dsh-context.ps1`, `restart-once.ps1`), monitor page (`monitor.html` +
  `dashboard_server.py`), example router configs (`strata-router.example.json`,
  `strata-router-ctx1m.example.json`), standard presets (`presets/*.json`),
  `preset-visibility.json`, and `api-key.example.txt`. Machine paths replaced with
  placeholders; `.gitignore` covers runtime artifacts; README documents the pairing.
- Old PowerShell console (`strata-router-gui.ps1`) intentionally not included.
- Screenshots refreshed to the current build: console screenshot now shows the masked
  API key and the Shape Engine-only version line; monitor screenshot replaced with the
  current dark dashboard (hardware line, KPI cards, charts); README embeds the monitor shot.
- Version 0.0.2: GitHub Release `v0.0.2` attaches the exe and `strata-router-template.zip` (router/ template).

## 0.01 (2026-12-25)

Initial GitHub release: Rust re-implementation of the Strata router console
(replaces the PowerShell WinForms console).

- Single portable exe (egui/eframe + tray-icon); single-instance via TCP handshake.
- Minimize / close hide to tray (taskbar button disappears, tray icon is the entry);
  global hotkey Ctrl+Alt+S and relaunch also restore.
- Service control: start / stop / restart (draft backup written on apply), load / unload model.
- Qwen4 parameter editing with draft model (thinking / context / prefill / MTP / vram reserve);
  read arbitrary router JSON; save-as preset into the dropdown.
- Model + preset dropdowns filtered by arch (qwen4 / nemochonk); preset visibility management.
- API key display/copy, Base URL copy.
- Monitor opens the web page at `http://<host>:9933/`.
- Two independent autostart toggles: service boot autostart (scheduled task) and console
  login autostart to tray (HKCU Run).
- First-run setup with directory browse buttons + permission hint; responsive layout.
- Tray icon renders only when the exe runs at Medium integrity (deploy to a normal directory;
  see README "目录权限").