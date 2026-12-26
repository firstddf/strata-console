//! Strata router standalone console — Rust rewrite of strata-router-gui.ps1.
//!
//! Single portable exe: egui/eframe window + tray-icon tray, TCP-based
//! single instance, scheduled-task or direct-spawn service management.

#![windows_subsystem = "windows"]

mod api;
mod autostart;
mod config;
mod draft;
mod gui;
mod presets;
mod service;
mod state;
mod status;
mod tray;

use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn main() {
    let cli = config::parse_cli();

    // Diagnostic: what does sysinfo see for engine processes?
    if cli.debug_procs {
        let all = sysinfo::System::new_all();
        match &all {
            Ok(s) => println!("new_all ok, total processes: {}", s.processes().len()),
            Err(e) => println!("new_all ERR: {e}"),
        }
        if let Ok(s) = &all {
            let matched: Vec<String> = s
                .processes()
                .values()
                .map(|p| p.name().to_string_lossy().to_string())
                .filter(|n| n.to_lowercase().contains("strata"))
                .collect();
            println!("new_all strata names: {matched:?}");
            let mut names: Vec<String> = s
                .processes()
                .values()
                .map(|p| {
                    format!(
                        "{}({})",
                        p.name().to_string_lossy(),
                        p.pid().as_u32()
                    )
                })
                .collect();
            names.sort();
            println!("all processes ({}):", names.len());
            for n in names {
                println!("  {n}");
            }
        }
        let po = sysinfo::System::new_with_specifics(
            sysinfo::RefreshKind::nothing()
                .with_processes(sysinfo::ProcessRefreshKind::everything()),
        );
        match &po {
            Ok(s) => {
                let matched: Vec<String> = s
                    .processes()
                    .values()
                    .map(|p| p.name().to_string_lossy().to_string())
                    .filter(|n| n.to_lowercase().contains("strata"))
                    .collect();
                println!(
                    "processes-only ok, total: {}, strata names: {matched:?}",
                    s.processes().len()
                );
            }
            Err(e) => println!("processes-only ERR: {e}"),
        }
        // Contrast: spawn tasklist from inside this exe and count.
        if let Ok(o) = std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            let total = text.lines().count();
            let strata: Vec<&str> = text
                .lines()
                .filter(|l| l.to_lowercase().contains("strata"))
                .map(|l| l.split(',').nth(0).unwrap_or("?"))
                .collect();
            println!("tasklist from inside exe: total={total}, strata={strata:?}");
        } else {
            println!("tasklist spawn failed");
        }
        // WMI-based count via powershell (child of this exe).
        if let Ok(o) = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-Process).Count; (Get-Process | Where-Object { $_.ProcessName -like '*strata*' } | ForEach-Object { $_.ProcessName }) -join ','",
            ])
            .output()
        {
            println!(
                "powershell Get-Process from inside exe: {}",
                String::from_utf8_lossy(&o.stdout).trim()
            );
        }
        std::process::exit(0);
    }

    let loaded = config::load_config(&cli);

    // Headless service verb: run one action and print the outcome.
    if let Some(verb) = &cli.cli_verb {
        let mut st = state::CoreState::new(loaded, false);
        let (ok, msg) = st.run_service_action(verb);
        println!("{verb}: ok={ok} {msg}");
        st.update_status();
        println!(
            "status: up={} loaded={} model={} engine_procs={} gpu={}",
            st.status.up, st.status.loaded, st.status.model, st.status.engine_procs, st.status.gpu_line
        );
        std::process::exit(if ok { 0 } else { 1 });
    }

    // Smoke mode: exercise config/status/preset/draft logic headlessly.
    if cli.smoke {
        let mut st = state::CoreState::new(loaded, false);
        st.update_status();
        println!(
            "up={} loaded={} model={} family={} running_ctx={} max_context={} engine_procs={} gpu={}",
            st.status.up,
            st.status.loaded,
            st.status.model,
            st.status.family,
            st.status.running_ctx,
            st.status.max_context,
            st.status.engine_procs,
            st.status.gpu_line
        );
        if let Some(v) = &st.status.versions {
            println!(
                "versions: desktop_app={:?} control={:?} current_engine={:?} shapes={:?}",
                v.desktop_app, v.control, v.current_engine, v.shape_engines
            );
        } else {
            println!("versions: none");
        }
        println!(
            "model_key={} model_keys={:?} visible_presets={}",
            st.model_key,
            st.model_keys,
            st.presets.len()
        );
        println!("draft_source={}", st.draft_source_name);
        println!("draft_ctx_note={:?}", st.ctx_note().0);
        println!("startup_note={}", st.startup_note());
        println!("---- status text ----");
        println!("{}", st.status_text());
        std::process::exit(0);
    }

    // ---- single instance (TCP handshake, cross-platform) ----
    // A second instance signals the running one ("show", or "tray" for
    // --tray relaunches which stay silent) and exits 0.
    let si_port = loaded.config.single_instance_port;
    if service::signal_existing_instance(si_port, cli.start_tray) {
        return;
    }
    let listener = match service::bind_single_instance(si_port) {
        Some(l) => l,
        None => return, // lost the race to another instance
    };

    let state = Arc::new(Mutex::new(state::CoreState::new(loaded, cli.start_tray)));

    // Single-instance listener: deliver show signals to the GUI thread.
    {
        let st = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(mut stream) => {
                        if let Some(sig) = service::read_signal(&stream) {
                            if sig == "show" {
                                let mut s = st.lock().unwrap();
                                s.show_request = true;
                                if let Some(ctx) = &s.ctx {
                                    ctx.request_repaint();
                                }
                            }
                        }
                        let _ = stream.write_all(b"ok\n");
                    }
                    Err(_) => break,
                }
            }
        });
    }

    // ---- tray icon is built on the app's first frame (message loop already
    // running) so it actually appears; tray events arrive on the global channel.
    // state.tray_ok is set there and drives the hide-vs-minimize fallback. ----

    // Tray menu/click events are polled on the UI thread each frame
    // (gui::logic), like the reference app; no background pump thread.

    // Status refresh thread (5 s), like the PS console timer. Collects the
    // snapshot OUTSIDE the lock (clone api/config) so a slow /health or
    // nvidia-smi call does not stall the UI thread; re-locks only to apply.
    {
        let st = state.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let (api, cfg) = {
                let s = st.lock().unwrap();
                (s.api.clone(), s.config.clone())
            };
            let snap = crate::status::collect_status(&api, &cfg);
            let mut s = st.lock().unwrap();
            s.apply_status(snap);
            if let Some(ctx) = &s.ctx {
                ctx.request_repaint();
            }
        });
    }

    // Initial status so the first frame already has data.
    {
        let mut s = state.lock().unwrap();
        s.update_status();
    }

    // Keep the monitor proxy (9933) alive: probe at startup and start it
    // when dead (replaces the PS-era on-demand launcher).
    {
        let st = state.clone();
        std::thread::spawn(move || {
            let mut s = st.lock().unwrap();
            if let Err(e) = s.ensure_monitor_server() {
                s.set_message(false, &e);
            }
        });
    }

    // ---- GUI ----
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Strata 路由控制台")
            .with_inner_size([760.0_f32, 744.0_f32])
            .with_resizable(true)
            .with_icon(std::sync::Arc::new(tray::egui_icon_data()))
            .with_visible(!cli.start_tray),
        ..Default::default()
    };

    let st_for_app = state.clone();
    let st_for_ctx = state.clone();
    {
        let mut s = state.lock().unwrap();
        s.screenshot_path = cli.screenshot.clone();
        if cli.shot_monitor {
            s.view = state::View::Monitor;
        }
    }
    let res = eframe::run_native(
        "Strata 路由控制台",
        native_options,
        Box::new(move |cc| {
            {
                let mut s = st_for_ctx.lock().unwrap();
                s.ctx = Some(cc.egui_ctx.clone());
            }
            // Build the tray icon here (before the message loop), like the
            // reference app's App::new; tray_ok drives hide-vs-minimize.
            let tray = tray::build_tray("Strata 路由控制台").ok();
            {
                let mut s = st_for_ctx.lock().unwrap();
                s.tray_ok = tray.is_some();
            }
            Ok(Box::new(gui::StrataApp {
                state: st_for_app,
                start: std::time::Instant::now(),
                shot_requested: false,
                shot_done: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                startup_hide_done: false,
                tray: tray,
                tray_built: true,
            }))
        }),
    );
    if let Err(e) = res {
        eprintln!("run_native error: {e}");
    }

    // Persist settings on exit.
    {
        let s = state.lock().unwrap();
        let _ = config::save_settings(&s.settings_path, &s.settings);
    }
}
