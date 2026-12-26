//! egui GUI.
//!
//! Layout mirrors strata-router-gui.ps1 (760x744): status box on top,
//! ten action buttons in a right-hand column, model/preset/draft controls
//! and the two autostart toggles on the left, embedded monitor view,
//! first-run setup view, and the preset visibility dialog.
//!
//! Window behaviour mirrors the PS console: minimize or the X button hides
//! the window to the tray; the tray menu (打开控制台 / 退出) and left/double
//! click restore it; real exit only via the tray "退出" or the in-window
//! "退出" button.

use crate::config;
use crate::state::{CoreState, View, THINKING_LABELS};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

static ICON_SET: AtomicBool = AtomicBool::new(false);

pub struct StrataApp {
    pub state: Arc<Mutex<CoreState>>,
    pub start: std::time::Instant,
    pub shot_requested: bool,
    pub shot_done: Arc<std::sync::atomic::AtomicBool>,
    /// Tray mode: eframe may ignore the initial builder visibility, so hide
    /// the window once on the first visible frame.
    pub startup_hide_done: bool,
    /// Tray icon kept alive for the app lifetime (built on the first frame).
    pub tray: Option<crate::tray::Tray>,
    pub tray_built: bool,
}

/// Write an egui ColorImage as a top-down 32bpp BMP (no image crate needed).
fn write_bmp(path: &str, img: &egui::ColorImage) -> std::io::Result<()> {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let mut buf: Vec<u8> = Vec::with_capacity(54 + (w as usize) * (h as usize) * 4);
    buf.extend_from_slice(b"BM");
    buf.extend_from_slice(&(54u32 + (w as u32) * (h as u32) * 4).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&54u32.to_le_bytes());
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&w.to_le_bytes());
    buf.extend_from_slice(&(-h).to_le_bytes()); // top-down
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&((w as u32) * (h as u32) * 4).to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    for c in img.pixels.iter() {
        buf.push(c.b());
        buf.push(c.g());
        buf.push(c.r());
        buf.push(c.a());
    }
    std::fs::write(path, buf)
}

// ---------------------------------------------------------------------------
// window events (close / minimize / show) — run from both logic() and ui()
// because eframe only calls logic() while the window is hidden/minimized.
// ---------------------------------------------------------------------------

fn handle_window_events(state: &Arc<Mutex<CoreState>>, ctx: &egui::Context) {
    let (do_show, do_exit, close_requested, minimized, really_exit) = {
        let mut st = state.lock().unwrap();
        let (close_requested, minimized) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.close_requested(), vp.minimized == Some(true))
        });
        let do_show = st.show_request;
        let do_exit = st.exit_request;
        if do_show {
            st.show_request = false;
            st.hidden = false;
        }
        (do_show, do_exit, close_requested, minimized, st.really_exit)
    };

    if do_show {
        // Restore order (PS: Show() -> Normal -> Activate): visible, then
        // un-minimize, then focus. Return early so a stale minimized state
        // read this frame cannot immediately re-hide the window.
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        return;
    }

    if do_exit {
        let mut st = state.lock().unwrap();
        st.exit_request = false;
        st.really_exit = true;
        drop(st);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return;
    }

    if close_requested {
        if !really_exit {
            // X: hide to tray — taskbar button disappears, tray icon is the entry.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            state.lock().unwrap().hidden = true;
        }
    } else if minimized {
        // Minimize: hide to tray as well (taskbar button disappears).
        let mut st = state.lock().unwrap();
        if !st.really_exit && !st.hidden {
            st.hidden = true;
            drop(st);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }
}

// ---------------------------------------------------------------------------
// service worker: runs a verb on a background thread (like the PS console's
// blocking Invoke-Helper, but without freezing message pumping forever).
// ---------------------------------------------------------------------------

fn spawn_service_worker(state: Arc<Mutex<CoreState>>, verb: &'static str) {
    // Mark busy immediately so the next frame shows "正在执行 …" and the
    // action buttons grey out (further clicks ineffective until done).
    {
        state.lock().unwrap().busy = Some(verb.to_string());
    }
    std::thread::spawn(move || {
        // Clone the verb's inputs and take the child under a brief lock, then
        // run the (potentially long) operation WITHOUT the state lock so the
        // UI thread stays responsive. Re-lock only to record the result.
        let (api, cfg, mut child) = {
            let mut st = state.lock().unwrap();
            (st.api.clone(), st.config.clone(), st.child.take())
        };
        let (ok, msg) = crate::state::run_service_verb(&api, &cfg, &mut child, verb);
        // Refresh the snapshot lock-free too, so neither the verb nor the
        // post-action status call holds the lock during slow I/O.
        let snap = crate::status::collect_status(&api, &cfg);
        let mut st = state.lock().unwrap();
        st.child = child;
        st.busy = None;
        st.set_message(ok, &msg);
        st.apply_status(snap);
        if let Some(ctx) = &st.ctx {
            ctx.request_repaint();
        }
    });
}

fn open_with_default_app(target: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd").args(["/C", "start", "", target]).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

impl eframe::App for StrataApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !ICON_SET.load(Ordering::Relaxed) {
            // Retry every frame until the main window is visible and the icon
            // is forced (first frame may precede window visibility).
            if crate::tray::force_main_window_icon() {
                ICON_SET.store(true, Ordering::Relaxed);
            }
        }
        // Poll tray events HERE (logic() runs while hidden/minimized) so a tray
        // click sets show_request even when the window is hidden; ui() does not
        // run for hidden windows.
        if let Some(a) = crate::tray::poll_tray_events() {
            let mut st = self.state.lock().unwrap();
            match a {
                crate::tray::MENU_EXIT => {
                    st.really_exit = true;
                    st.exit_request = true;
                }
                _ => st.show_request = true,
            }
        }
        handle_window_events(&self.state, ctx);
        // Keep low-frequency frames flowing while hidden so the poll above
        // keeps running.
        if self.state.lock().unwrap().hidden {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        handle_window_events(&self.state, &ctx);
        // Tray events are polled in logic() (runs while hidden); keep frames
        // flowing here too so a visible window stays responsive.
        ctx.request_repaint_after(std::time::Duration::from_millis(500));

        // Tray mode: force the window hidden once (eframe may ignore the
        // initial builder visibility). Only when the state still says hidden,
        // so a pending show request is not overridden.
        if !self.startup_hide_done && self.state.lock().unwrap().start_tray {
            self.startup_hide_done = true;
            if self.state.lock().unwrap().hidden {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }

        // Self-screenshot for headless verification (egui paints its own
        // pixels; no reliance on screen capture or swap-chain grabs).
        if !self.shot_requested {
            let path = { self.state.lock().unwrap().screenshot_path.clone() };
            if path.is_some() && self.start.elapsed() > std::time::Duration::from_millis(2500) {
                self.shot_requested = true;
                let path = path.unwrap();
                let done = self.shot_done.clone();
                ctx.request_screenshot(move |img| {
                    let _ = write_bmp(&path, &img);
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                });
            }
        }
        if self.shot_requested
            && self.shot_done.load(std::sync::atomic::Ordering::SeqCst)
        {
            let mut st = self.state.lock().unwrap();
            st.really_exit = true;
            st.exit_request = true;
        }

        let view = { self.state.lock().unwrap().view };
        match view {
            View::Console => render_console(ui, &self.state, &ctx),
            View::Monitor => render_monitor(ui, &self.state),
            View::Setup => render_setup(ui, &self.state, &ctx),
        }

        // Visibility dialog overlay (modal-like).
        let show_dialog = { self.state.lock().unwrap().show_visibility_dialog };
        if show_dialog {
            render_visibility_dialog(&self.state, &ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// console view
// ---------------------------------------------------------------------------

struct ConsoleSnap {
    title: String,
    status_text: String,
    model_keys: Vec<String>,
    model_display: Vec<String>,
    model_sel: usize,
    preset_texts: Vec<String>,
    preset_sel: i32,
    ctx_note: String,
    ctx_note_green: bool,
    preset_info: String,
    draft_state: String,
    thinking_idx: usize,
    ctx_labels: Vec<String>,
    ctx_idx: usize,
    prefill_labels: Vec<String>,
    prefill_idx: usize,
    vram_labels: Vec<String>,
    vram_idx: usize,
    mtp_on: bool,
    mtp_enabled: bool,
    controls_qwen4: bool,
    api_key: String,
    message: Option<(bool, String)>,
    startup_note: String,
    service_auto: bool,
    console_auto: bool,
    busy: Option<String>,
    #[allow(dead_code)]
    has_draft: bool,
    #[allow(dead_code)]
    service_up: bool,
    base_url_v1: String,
}

fn build_console_snap(st: &CoreState) -> ConsoleSnap {
    use crate::draft;
    let model_sel = st
        .model_keys
        .iter()
        .position(|k| *k == st.model_key)
        .unwrap_or(0);
    let model_display: Vec<String> = st
        .model_keys
        .iter()
        .map(|k| st.model_names.get(k).cloned().unwrap_or_else(|| k.clone()))
        .collect();
    let preset_texts: Vec<String> = st.presets.iter().map(|p| p.text.clone()).collect();
    let ctx_labels: Vec<String> = st
        .ctx_values
        .iter()
        .map(|v| format!("{}  ({})", draft::fmt_context_label(*v), v))
        .collect();
    let prefill_labels: Vec<String> = st.prefill_values.iter().map(|v| v.to_string()).collect();
    let vram_labels: Vec<String> = st.vram_values.iter().map(|v| v.to_string()).collect();
    let (ctx_note, ctx_note_green) = st.ctx_note();
    ConsoleSnap {
        title: format!(
            "Strata 本地路由控制台  ({}:{})",
            st.config.host, st.config.port
        ),
        status_text: st.status_text(),
        model_keys: st.model_keys.clone(),
        model_display,
        model_sel,
        preset_texts,
        preset_sel: st.preset_sel,
        ctx_note,
        ctx_note_green,
        preset_info: st.preset_info_text(),
        draft_state: st.draft_state_text(),
        thinking_idx: st.thinking_idx,
        ctx_labels,
        ctx_idx: st.ctx_idx,
        prefill_labels,
        prefill_idx: st.prefill_idx,
        vram_labels,
        vram_idx: st.vram_idx,
        mtp_on: st.mtp_on,
        mtp_enabled: st.mtp_enabled,
        controls_qwen4: st.controls_qwen4,
        api_key: st.config.resolve_api_key(),
        message: st.message.clone(),
        startup_note: st.startup_note(),
        service_auto: st.settings.service_auto_start,
        console_auto: st.settings.console_auto_start,
        busy: st.busy.clone(),
        has_draft: st.draft.is_some(),
        service_up: st.status.up,
        base_url_v1: st.base_url_v1(),
    }
}

fn render_console(ui: &mut egui::Ui, state: &Arc<Mutex<CoreState>>, ctx: &egui::Context) {
    let snap = {
        let st = state.lock().unwrap();
        build_console_snap(&st)
    };

    // ---- (info block moved into the left column; see center layout) ----

    // ---- (startup block moved into the left column; see center layout) ----

    // ---- right: action buttons column (top to bottom) ----
    let busy = snap.busy.is_some();
    egui::Panel::right("actions")
        .resizable(false)
        .default_size(150.0)
        .show(ui, |ui| {
            ui.add_space(10.0);
            ui.add_enabled_ui(!busy, |ui| {
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("启动服务")).clicked() { on_start_clicked(state); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("停止服务")).clicked() { spawn_service_worker(state.clone(), "stop"); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("重启服务")).clicked() { on_restart_clicked(state); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("查看日志")).clicked() { on_view_logs(state); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("加载模型")).clicked() { spawn_service_worker(state.clone(), "load"); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("卸载模型")).clicked() { spawn_service_worker(state.clone(), "unload"); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("打开网页")).clicked() { let url = { state.lock().unwrap().config.base_url() }; let _ = open_with_default_app(&url); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("刷新状态")).clicked() { let mut st = state.lock().unwrap(); st.update_status(); }
                if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("监控面板")).clicked() {
                    // Like the PS-era launcher: start the 9933 proxy when
                    // dead, then open the monitor web page.
                    let mut st = state.lock().unwrap();
                    match st.ensure_monitor_server() {
                        Ok(()) => {
                            let url = format!("http://{}:9933/", st.config.host);
                            drop(st);
                            let _ = open_with_default_app(&url);
                        }
                        Err(e) => st.set_message(false, &e),
                    }
                }
            });
            if ui.add_sized(egui::vec2(136.0, 40.0), egui::Button::new("退出")).clicked() { let mut st = state.lock().unwrap(); st.really_exit = true; st.exit_request = true; }
            if let Some(b) = &snap.busy { ui.add_space(8.0); ui.label(egui::RichText::new(format!("正在执行：{b} …")).weak()); }
        });

    // ---- center: model/presets, edit group, key, toggles ----
    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(6.0);

            // ---- block 1: info (title + status) ----
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(&snap.title).strong().size(15.0));
            });
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.add_space(6.0);
                ui.add_space(8.0);
                ui.allocate_ui(egui::vec2(520.0, 252.0), |ui| {
                    for line in snap.status_text.split('\n') {
                        ui.label(line);
                    }
                });
                ui.add_space(6.0);
            });
            ui.add_space(4.0);
            // ---- block 2: params ----
            // model + preset file rows
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label("模型：");
                let model_sel_idx = snap.model_sel;
                egui::ComboBox::from_id_salt("model_combo")
                    .width(200.0)
                    .selected_text(
                        snap.model_display
                            .get(model_sel_idx)
                            .cloned()
                            .unwrap_or_default(),
                    )
                    .show_ui(ui, |ui| {
                        for (i, key) in snap.model_keys.iter().enumerate() {
                            let display = snap.model_display.get(i).cloned().unwrap_or_default();
                            if ui.selectable_label(i == model_sel_idx, display).clicked() {
                                let mut st = state.lock().unwrap();
                                st.on_model_changed(key);
                            }
                        }
                    });
                ui.add_space(10.0);
                ui.label("参数文件：");
                let preset_sel = snap.preset_sel;
                let selected_text = if preset_sel >= 0 {
                    snap.preset_texts.get(preset_sel as usize).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                egui::ComboBox::from_id_salt("preset_combo")
                    .width(330.0)
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        for (i, text) in snap.preset_texts.iter().enumerate() {
                            if ui.selectable_label(i as i32 == preset_sel, text).clicked() {
                                let mut st = state.lock().unwrap();
                                st.preset_sel = i as i32;
                                let p = st.presets[i].clone();
                                if let Err(e) = st.load_draft_from_preset(&p) {
                                    st.set_message(false, &format!("读取参数文件失败：{e}"));
                                }
                            }
                        }
                    });
            });

            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let note_color = if snap.ctx_note_green {
                    egui::Color32::from_rgb(0, 110, 0)
                } else {
                    egui::Color32::GRAY
                };
                ui.label(egui::RichText::new(&snap.ctx_note).color(note_color));
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(&snap.preset_info)
                        .weak()
                        .size(12.0),
                );
            });

            // ---- Qwen4 / NemoChonk edit group ----
            let group_title = if snap.controls_qwen4 {
                "Qwen4 启动参数"
            } else {
                "启动参数（NemoChonk：仅上下文/思考档适用）"
            };
            ui.label(egui::RichText::new(group_title).strong().size(13.0));
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label("思考档：");
                    let tidx = snap.thinking_idx;
                    egui::ComboBox::from_id_salt("thinking_combo")
                        .width(100.0)
                        .selected_text(THINKING_LABELS[tidx.min(THINKING_LABELS.len() - 1)])
                        .show_ui(ui, |ui| {
                            for (i, label) in THINKING_LABELS.iter().enumerate() {
                                if ui.selectable_label(i == tidx, *label).clicked() {
                                    let mut st = state.lock().unwrap();
                                    st.thinking_idx = i;
                                    st.on_controls_changed();
                                }
                            }
                        });
                    ui.add_space(14.0);
                    ui.label("上下文：");
                    let cidx = snap.ctx_idx;
                    let ctx_sel = snap.ctx_labels.get(cidx).cloned().unwrap_or_default();
                    egui::ComboBox::from_id_salt("context_combo")
                        .width(150.0)
                        .selected_text(ctx_sel)
                        .show_ui(ui, |ui| {
                            for (i, label) in snap.ctx_labels.iter().enumerate() {
                                if ui.selectable_label(i == cidx, label).clicked() {
                                    let mut st = state.lock().unwrap();
                                    st.ctx_idx = i;
                                    st.on_controls_changed();
                                }
                            }
                        });
                    ui.add_space(14.0);
                    ui.label("预填：");
                    let pidx = snap.prefill_idx;
                    let pf_sel = snap.prefill_labels.get(pidx).cloned().unwrap_or_default();
                    egui::ComboBox::from_id_salt("prefill_combo")
                        .width(84.0)
                        .selected_text(pf_sel)
                        .show_ui(ui, |ui| {
                            ui.add_enabled_ui(snap.controls_qwen4, |ui| {
                                for (i, label) in snap.prefill_labels.iter().enumerate() {
                                    if ui.selectable_label(i == pidx, label).clicked() {
                                        let mut st = state.lock().unwrap();
                                        st.prefill_idx = i;
                                        st.on_controls_changed();
                                    }
                                }
                            });
                        });
                });
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label("预留显存：");
                    let vidx = snap.vram_idx;
                    let vr_sel = snap.vram_labels.get(vidx).cloned().unwrap_or_default();
                    egui::ComboBox::from_id_salt("vram_combo")
                        .width(100.0)
                        .selected_text(vr_sel)
                        .show_ui(ui, |ui| {
                            ui.add_enabled_ui(snap.controls_qwen4, |ui| {
                                for (i, label) in snap.vram_labels.iter().enumerate() {
                                    if ui.selectable_label(i == vidx, label).clicked() {
                                        let mut st = state.lock().unwrap();
                                        st.vram_idx = i;
                                        st.on_controls_changed();
                                    }
                                }
                            });
                        });
                    ui.add_space(14.0);
                    let mut mtp = snap.mtp_on;
                    let resp = ui.add_enabled(
                        snap.mtp_enabled && snap.controls_qwen4,
                        egui::Checkbox::new(&mut mtp, "MTP 开启"),
                    );
                    if resp.changed() {
                        let mut st = state.lock().unwrap();
                        st.mtp_on = mtp;
                        st.on_controls_changed();
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "MTP 开=auto（spec 3）；关=off。改动只进待应用副本，【启动/重启】才写回生效。",
                        )
                        .weak()
                        .size(11.0),
                    );
                });
                ui.add_space(2.0);
            });

            // ---- save as + draft state ----
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui
                    .add_sized(egui::vec2(150.0, 30.0), egui::Button::new("另存为参数文件…"))
                    .clicked()
                {
                    on_save_as_clicked(state);
                }
                ui.add_space(10.0);
                if ui
                    .add_sized(egui::vec2(110.0, 30.0), egui::Button::new("显示管理…"))
                    .clicked()
                {
                    state.lock().unwrap().open_visibility_dialog();
                }
                ui.add_space(6.0);
                if ui
                    .add_sized(egui::vec2(120.0, 30.0), egui::Button::new("读取配置 JSON…"))
                    .clicked()
                {
                    on_read_json_clicked(state);
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(&snap.draft_state).weak().size(12.0));
            });

            // ---- API key row ----
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label("API key:");
                ui.add_space(4.0);
                let _ = ui.selectable_label(false, &snap.api_key);
                ui.add_space(8.0);
                if ui
                    .add_sized(egui::vec2(100.0, 26.0), egui::Button::new("复制 Key"))
                    .clicked()
                {
                    ctx.copy_text(snap.api_key.clone());
                    let mut st = state.lock().unwrap();
                    st.set_message(true, "已复制 API key 到剪贴板。");
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui
                    .add_sized(egui::vec2(120.0, 26.0), egui::Button::new("复制服务地址"))
                    .clicked()
                {
                    ctx.copy_text(snap.base_url_v1.clone());
                    let mut st = state.lock().unwrap();
                    st.set_message(true, &format!("已复制 Base URL: {}", snap.base_url_v1));
                }
                ui.add_space(10.0);
                if let Some((ok, msg)) = &snap.message {
                    let color = if *ok {
                        egui::Color32::from_rgb(0, 110, 0)
                    } else {
                        egui::Color32::from_rgb(178, 34, 34)
                    };
                    ui.label(egui::RichText::new(msg).color(color).size(12.0));
                }
            });

            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "启动/停止/重启 会弹 UAC；加载模型约 20–60 秒；空闲 600 秒会自动卸载。",
                    )
                    .weak()
                    .size(11.0),
                );
            });
            // ---- block 3: startup (autostart note + toggles) ----
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(&snap.startup_note).weak().size(12.0));
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let mut svc = snap.service_auto;
                if ui.checkbox(&mut svc, "开启服务").changed() {
                    let mut st = state.lock().unwrap();
                    if let Err(e) = st.toggle_service_autostart(svc) {
                        st.settings.service_auto_start = !svc;
                        let _ = config::save_settings(&st.settings_path, &st.settings);
                        st.set_message(false, &format!("服务自启切换失败：{e}"));
                    }
                }
                ui.add_space(20.0);
                let mut con = snap.console_auto;
                if ui.checkbox(&mut con, "自动启动程序").changed() {
                    let mut st = state.lock().unwrap();
                    if let Err(e) = st.toggle_console_autostart(con) {
                        st.settings.console_auto_start = !con;
                        let _ = config::save_settings(&st.settings_path, &st.settings);
                        st.set_message(false, &format!("设置自动启动失败：{e}"));
                    }
                }
            });
            ui.add_space(4.0);
        });
    });
}

// ---------------------------------------------------------------------------
// console button handlers
// ---------------------------------------------------------------------------

fn on_start_clicked(state: &Arc<Mutex<CoreState>>) {
    let need_worker = {
        let mut st = state.lock().unwrap();
        if st.draft.is_none() {
            st.set_message(false, "当前没有可用的配置（presets 目录）。");
            false
        } else if st.api.is_up() {
            st.set_message(
                true,
                "服务已在运行。要应用当前参数或切换上下文档位请点【重启服务】。",
            );
            st.update_status();
            false
        } else {
            match st.apply_draft_config() {
                Err(e) => {
                    st.set_message(false, &format!("应用配置失败：{e}"));
                    false
                }
                Ok(_) => true,
            }
        }
    };
    if need_worker {
        spawn_service_worker(state.clone(), "start");
    }
}

fn on_restart_clicked(state: &Arc<Mutex<CoreState>>) {
    let need_worker = {
        let mut st = state.lock().unwrap();
        if st.draft.is_none() {
            st.set_message(false, "当前没有可用的配置（presets 目录）。");
            false
        } else {
            match st.apply_draft_config() {
                Err(e) => {
                    st.set_message(false, &format!("应用配置失败：{e}"));
                    false
                }
                Ok(_) => true,
            }
        }
    };
    if need_worker {
        spawn_service_worker(state.clone(), "restart");
    }
}

fn on_view_logs(state: &Arc<Mutex<CoreState>>) {
    let log = { state.lock().unwrap().config.service_log() };
    if log.is_file() {
        let _ = open_with_default_app(&log.to_string_lossy());
    } else {
        let mut st = state.lock().unwrap();
        st.set_message(false, &format!("没有日志：{}", log.display()));
    }
}

fn on_read_json_clicked(state: &Arc<Mutex<CoreState>>) {
    let dir = { state.lock().unwrap().config.router_dir_path() };
    let picked = rfd::FileDialog::new()
        .set_title("读取定稿配置 JSON（路由器配置）")
        .set_directory(&dir)
        .add_filter("路由器配置 (*.json)", &["json"])
        .add_filter("所有文件 (*.*)", &["*"])
        .pick_file();
    if let Some(path) = picked {
        let mut st = state.lock().unwrap();
        match st.load_draft_from_json_file(&path) {
            Ok(()) => st.set_message(true, &format!("已读入：{}", path.display())),
            Err(e) => st.set_message(false, &format!("读取配置失败：{e}")),
        }
    }
}

fn on_save_as_clicked(state: &Arc<Mutex<CoreState>>) {
    let (dir, default_name) = {
        let mut st = state.lock().unwrap();
        if st.draft.is_none() {
            st.set_message(false, "没有可保存的配置。");
            return;
        }
        (st.config.presets_dir(), st.save_as_default_file_name())
    };
    let picked = rfd::FileDialog::new()
        .set_title("另存为参数文件（保存到 presets 后出现在参数文件下拉）")
        .set_directory(&dir)
        .set_file_name(&default_name)
        .add_filter("路由器参数文件 (*.json)", &["json"])
        .add_filter("所有文件 (*.*)", &["*"])
        .save_file();
    if let Some(path) = picked {
        let mut st = state.lock().unwrap();
        match st.save_draft_as_preset_file(&path) {
            Ok(saved) => st.set_message(
                true,
                &format!(
                    "已另存为参数文件：{}",
                    saved.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                ),
            ),
            Err(e) => st.set_message(false, &format!("另存为参数文件失败：{e}")),
        }
    }
}

// ---------------------------------------------------------------------------
// visibility dialog
// ---------------------------------------------------------------------------

fn render_visibility_dialog(state: &Arc<Mutex<CoreState>>, ctx: &egui::Context) {
    let mut checked_changes: Vec<(usize, bool)> = Vec::new();
    let mut do_save = false;
    let mut do_cancel = false;
    let items: Vec<(String, bool)> = {
        let st = state.lock().unwrap();
        st.vis_checks
            .iter()
            .map(|(_, text, checked)| (format!("{text}"), *checked))
            .collect()
    };
    let has_items = !items.is_empty();

    egui::Window::new("预设显示设置")
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label("勾选：显示在“参数文件”下拉中；取消勾选：只存档，不显示。");
            ui.add_space(6.0);
            if !has_items {
                ui.label("没有找到可用的预设 JSON。");
            } else {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (i, (text, checked)) in items.iter().enumerate() {
                            let mut c = *checked;
                            if ui.checkbox(&mut c, text).changed() {
                                checked_changes.push((i, c));
                            }
                        }
                    });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("保存").clicked() {
                    do_save = true;
                }
                ui.add_space(8.0);
                if ui.button("取消").clicked() {
                    do_cancel = true;
                }
            });
        });

    let mut st = state.lock().unwrap();
    for (i, c) in checked_changes {
        if i < st.vis_checks.len() {
            st.vis_checks[i].2 = c;
        }
    }
    if do_save {
        st.save_visibility_dialog();
    } else if do_cancel {
        st.show_visibility_dialog = false;
    }
}

// ---------------------------------------------------------------------------
// monitor view (embedded metrics — aligned with monitor.html content)
// ---------------------------------------------------------------------------

fn render_monitor(ui: &mut egui::Ui, state: &Arc<Mutex<CoreState>>) {
    let snap = {
        let st = state.lock().unwrap();
        MonitorSnap::from(&st)
    };

    egui::Panel::top("monitor_header")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Strata 路由监控").strong().size(16.0));
                ui.add_space(14.0);
                let pill_color = if snap.up {
                    egui::Color32::from_rgb(55, 214, 160)
                } else {
                    egui::Color32::from_rgb(255, 107, 125)
                };
                ui.colored_label(pill_color, if snap.up { "UP" } else { "DOWN" });
                ui.add_space(8.0);
                ui.colored_label(
                    if snap.loaded {
                        egui::Color32::from_rgb(55, 214, 160)
                    } else {
                        egui::Color32::GRAY
                    },
                    if snap.loaded { "loaded" } else { "unloaded" },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("返回控制台").clicked() {
                        state.lock().unwrap().view = View::Console;
                    }
                    if ui
                        .add_enabled(snap.up && snap.loaded, egui::Button::new("卸载模型"))
                        .clicked()
                    {
                        spawn_service_worker(state.clone(), "unload");
                    }
                    if ui
                        .add_enabled(snap.up && !snap.loaded, egui::Button::new("加载模型"))
                        .clicked()
                    {
                        spawn_service_worker(state.clone(), "load");
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 上下文 {}",
                        snap.model, snap.ctx_label
                    ))
                    .size(13.0),
                );
            });
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(egui::RichText::new(&snap.hardware).weak().size(12.0));
            });
            ui.add_space(4.0);
        });

    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(6.0);
            // KPI cards
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                kpi_card(ui, "GPU 利用率", &snap.gpu_util);
                ui.add_space(10.0);
                kpi_card(ui, "显存使用", &snap.vram_used);
                ui.add_space(10.0);
                kpi_card(ui, "输出吞吐", &snap.decode_tps);
                ui.add_space(10.0);
                kpi_card(ui, "预填吞吐", &snap.prefill_tps);
            });
            ui.add_space(10.0);

            // details grid
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.add_space(4.0);
                ui.add_space(8.0);
                egui::Grid::new("monitor_details").spacing([24.0, 4.0]).show(ui, |ui| {
                    for (k, v) in &snap.details {
                        ui.strong(k);
                        ui.label(v);
                        ui.end_row();
                    }
                });
                ui.add_space(4.0);
            });
            ui.add_space(10.0);

            // model table
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.add_space(4.0);
                ui.add_space(8.0);
                ui.strong("模型（/v1/models）");
                ui.add_space(4.0);
                egui::Grid::new("model_table").spacing([16.0, 4.0]).show(ui, |ui| {
                    ui.strong("id");
                    ui.strong("状态");
                    ui.strong("max_model_len");
                    ui.strong("别名");
                    ui.end_row();
                    for row in &snap.model_rows {
                        ui.label(&row.0);
                        ui.label(&row.1);
                        ui.label(&row.2);
                        ui.label(&row.3);
                        ui.end_row();
                    }
                });
                ui.add_space(4.0);
            });
            ui.add_space(10.0);

            // versions
            if !snap.versions.is_empty() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.add_space(8.0);
                    ui.strong("版本信息");
                    ui.add_space(4.0);
                    for (k, v) in &snap.versions {
                        ui.label(format!("{k}: {v}"));
                    }
                    ui.add_space(4.0);
                });
            }
            ui.add_space(8.0);
        });
    });
}

struct MonitorSnap {
    up: bool,
    loaded: bool,
    model: String,
    ctx_label: String,
    hardware: String,
    gpu_util: String,
    vram_used: String,
    decode_tps: String,
    prefill_tps: String,
    details: Vec<(String, String)>,
    model_rows: Vec<(String, String, String, String)>,
    versions: Vec<(String, String)>,
}

impl MonitorSnap {
    fn from(st: &CoreState) -> Self {
        use crate::draft;
        let s = &st.status;
        let ctx_label = if s.loaded {
            draft::fmt_context_label(s.running_ctx)
        } else {
            draft::fmt_context_label(s.max_context)
        };
        let hardware = if !st.config.hardware_info.trim().is_empty() {
            st.config.hardware_info.clone()
        } else if let Some(gpu) = &s.gpu {
            gpu.name.clone().unwrap_or_else(|| "GPU".to_string())
        } else {
            "硬件规格未配置（config.hardware_info）".to_string()
        };

        let gpu_util = s
            .gpu
            .as_ref()
            .and_then(|g| g.util_pct)
            .map(|v| format!("{v:.0} %"))
            .unwrap_or_else(|| "—".to_string());
        let vram_used = match (s.gpu.as_ref().and_then(|g| g.used_mib), s.gpu.as_ref().and_then(|g| g.total_mib)) {
            (Some(u), Some(t)) if t > 0.0 => format!("{:.0} %", u / t * 100.0),
            _ => "—".to_string(),
        };
        let decode_tps = s
            .decode_tps
            .map(|v| format!("{v:.1} t/s"))
            .unwrap_or_else(|| "—".to_string());
        let prefill_tps = s
            .prefill_tps
            .map(|v| format!("{v:.0} t/s"))
            .unwrap_or_else(|| "—".to_string());

        let mut details: Vec<(String, String)> = Vec::new();
        details.push(("模型".into(), s.model.clone()));
        details.push(("engine 进程".into(), format!("{}", s.engine_procs)));
        details.push(("uptime".into(), format!("{} s", s.uptime_s)));
        details.push(("请求数".into(), format!("{}", s.requests)));
        details.push(("进行中".into(), format!("{}", s.in_flight)));
        details.push(("显存（已用, 空闲）".into(), s.gpu_line.clone()));
        if !s.actual_params.is_empty() {
            details.push(("实际加载参数".into(), s.actual_params.clone()));
        }
        if !s.aliases.is_empty() {
            details.push(("别名".into(), s.aliases.join(" / ")));
        }

        let mut model_rows: Vec<(String, String, String, String)> = Vec::new();
        if let Some(m) = &s.models {
            if let Some(data) = m.get("data").and_then(|d| d.as_array()) {
                for item in data {
                    let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let status = item
                        .get("status")
                        .and_then(|x| x.get("value"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let len = item
                        .get("max_model_len")
                        .and_then(|x| x.as_i64())
                        .map(|v| v.to_string())
                        .unwrap_or_default();
                    let aliases = item
                        .get("aliases")
                        .and_then(|x| x.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    model_rows.push((id, status, len, aliases));
                }
            }
        }

        let mut versions: Vec<(String, String)> = Vec::new();
        if let Some(v) = &s.versions {
            if let Some(da) = &v.desktop_app {
                versions.push(("Desktop App".into(), da.clone()));
            }
            if let Some(c) = &v.control {
                versions.push(("Control".into(), c.clone()));
            }
            if let Some(ce) = &v.current_engine {
                versions.push(("Engine (当前)".into(), ce.clone()));
            }
            for (name, ver) in &v.engine_components {
                versions.push((format!("Engine [{name}]"), ver.clone()));
            }
            for (name, ver) in &v.shape_engines {
                versions.push((format!("Shape [{name}]"), ver.clone()));
            }
        }

        Self {
            up: s.up,
            loaded: s.loaded,
            model: s.model.clone(),
            ctx_label,
            hardware,
            gpu_util,
            vram_used,
            decode_tps,
            prefill_tps,
            details,
            model_rows,
            versions,
        }
    }
}

fn kpi_card(ui: &mut egui::Ui, title: &str, value: &str) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.add_space(4.0);
        ui.add_space(10.0);
        ui.label(egui::RichText::new(title).weak().size(11.0));
        ui.label(egui::RichText::new(value).strong().size(20.0));
        ui.add_space(4.0);
    });
}

// ---------------------------------------------------------------------------
// first-run setup view
// ---------------------------------------------------------------------------

fn render_setup(ui: &mut egui::Ui, state: &Arc<Mutex<CoreState>>, _ctx: &egui::Context) {
    let (strata, router, models, host, port) = {
        let st = state.lock().unwrap();
        (
            st.setup_strata.clone(),
            st.setup_router.clone(),
            st.setup_models.clone(),
            st.setup_host.clone(),
            st.setup_port.clone(),
        )
    };

    egui::CentralPanel::default().show(ui, |ui| {
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(egui::RichText::new("Strata 路由控制台 — 首次运行设置").strong().size(16.0));
        });
        ui.add_space(10.0);
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new("配置保存在 exe 旁的 strata-console.json（portable）。换机器只改这里的目录。")
                    .weak()
                    .size(12.0),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "目录权限提示：exe 若在带 Low 完整性标签的目录（如 D:\\mt-tool），托盘图标被 UIPI 拦（NIM_ADD err=5）；建议部署到普通目录运行（%LOCALAPPDATA\\StrataConsole），见 README。",
                )
                .weak()
                .size(11.0),
            )
            .wrap(),
        );
        ui.add_space(12.0);

        let mut strata = strata;
        let mut router = router;
        let mut models = models;
        let mut host = host;
        let mut port = port;

        ui.label(egui::RichText::new("Strata 程序目录：").strong());
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.add(
                egui::TextEdit::singleline(&mut strata)
                    .desired_width((ui.available_width() - 80.0).max(200.0)),
            );
            if ui.button("浏览…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    strata = p.to_string_lossy().to_string();
                    // Persist to state so the next frame's re-read shows it.
                    state.lock().unwrap().setup_strata = strata.clone();
                }
            }
        });
        ui.add_space(6.0);
        ui.label(egui::RichText::new("路由目录（含 strata-router.json / presets / api-key.txt）：").strong());
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.add(
                egui::TextEdit::singleline(&mut router)
                    .desired_width((ui.available_width() - 80.0).max(200.0)),
            );
            if ui.button("浏览…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    router = p.to_string_lossy().to_string();
                    state.lock().unwrap().setup_router = router.clone();
                }
            }
        });
        ui.add_space(6.0);
        ui.label(egui::RichText::new("模型目录：").strong());
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.add(
                egui::TextEdit::singleline(&mut models)
                    .desired_width((ui.available_width() - 80.0).max(200.0)),
            );
            if ui.button("浏览…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    models = p.to_string_lossy().to_string();
                    state.lock().unwrap().setup_models = models.clone();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label("host：");
            ui.add(egui::TextEdit::singleline(&mut host).desired_width(140.0));
            ui.add_space(12.0);
            ui.label("port：");
            ui.add(egui::TextEdit::singleline(&mut port).desired_width(80.0));
        });
        ui.add_space(16.0);

        let mut do_save = false;
        let mut do_skip = false;
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            if ui.button("保存并继续").clicked() {
                do_save = true;
            }
            ui.add_space(12.0);
            if ui.button("跳过（使用默认）").clicked() {
                do_skip = true;
            }
        });

        if do_save || do_skip {
            let mut st = state.lock().unwrap();
            st.setup_strata = strata.clone();
            st.setup_router = router.clone();
            st.setup_models = models.clone();
            st.setup_host = host.clone();
            st.setup_port = port.clone();
            st.config.strata_dir = strata.trim().to_string();
            st.config.router_dir = router.trim().to_string();
            st.config.models_dir = models.trim().to_string();
            st.config.host = if host.trim().is_empty() {
                "127.0.0.1".to_string()
            } else {
                host.trim().to_string()
            };
            st.config.port = port.trim().parse().unwrap_or(9931);
            let api_key = st.config.resolve_api_key();
            st.api = crate::api::RouterApi::new(&st.config.base_url(), &api_key);
            st.first_run = false;
            st.refresh_preset_list();
            st.update_status();
            if do_save {
                let path = config::default_save_path();
                let _ = config::save_config(&path, &st.config);
                st.settings_path = path
                    .parent()
                    .map(|p| p.join("gui-settings.json"))
                    .unwrap_or_else(|| std::path::PathBuf::from("gui-settings.json"));
                let _ = config::save_settings(&st.settings_path, &st.settings);
            }
            st.view = View::Console;
        }
    });
}
