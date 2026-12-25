# Changelog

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