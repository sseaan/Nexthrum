#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Nexthrum — Gotify desktop client built with Rust + GPUI.

mod app;
mod forms;
mod i18n;
mod model;
mod theme;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::*;
use nexthrum_client::Client;
use nexthrum_core::AppSettings;
use nexthrum_platform::{Platform, Preferences};

use crate::app::{AppInit, DesktopApp};

#[derive(Default)]
struct Cli {
    smoke_test: bool,
    smoke_demo: bool,
    start_settings: bool,
    smoke_timeout_ms: u64,
}

fn parse_cli() -> Cli {
    let mut cli = Cli {
        smoke_timeout_ms: 1500,
        ..Cli::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke-test" => cli.smoke_test = true,
            "--smoke-demo" | "--demo" => {
                cli.smoke_demo = true;
                cli.smoke_test = true;
            }
            "--settings" | "--view=settings" => cli.start_settings = true,
            "--smoke-timeout-ms" => {
                if let Some(value) = args.next()
                    && let Ok(ms) = value.parse::<u64>()
                {
                    cli.smoke_timeout_ms = ms.max(100);
                }
            }
            _ => {}
        }
    }
    cli
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = parse_cli();
    let smoke_test = cli.smoke_test;
    let smoke_ok = Arc::new(AtomicBool::new(false));
    let smoke_ok_bg = smoke_ok.clone();
    let startup_failed = Arc::new(AtomicBool::new(false));
    let startup_failed_bg = startup_failed.clone();

    let app_slot: Rc<RefCell<Option<Entity<DesktopApp>>>> = Rc::new(RefCell::new(None));
    let app_slot_reopen = app_slot.clone();
    let application = gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::Explicit);
    application.on_reopen(move |cx| {
        if let Some(app) = app_slot_reopen.borrow().clone() {
            app.update(cx, |app, cx| app.reopen_from_dock(cx));
            let _ = app::ensure_window_open(cx, app.clone());
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);

        let mut initial_error: Option<String> = None;
        let mut smoke_root = None;
        let preferences = if smoke_test {
            Preferences::default()
        } else {
            Preferences::load()
        };
        let dark = theme::resolve_dark(preferences.theme, cx.window_appearance());
        theme::apply_component_theme(cx, dark);

        let (client, client_rx) = if smoke_test {
            match tempfile::tempdir() {
                Ok(dir) => {
                    let root = dir.path().to_path_buf();
                    let started = Client::start_isolated(root);
                    smoke_root = Some(dir);
                    match started {
                        Ok((client, rx)) => (Some(client), Some(rx)),
                        Err(error) => {
                            initial_error =
                                Some(format!("Failed to start isolated client: {error}"));
                            (None, None)
                        }
                    }
                }
                Err(error) => {
                    initial_error = Some(format!("Failed to create temp root: {error}"));
                    (None, None)
                }
            }
        } else {
            match Client::start() {
                Ok((client, rx)) => (Some(client), Some(rx)),
                Err(error) => {
                    initial_error = Some(format!("Failed to start client: {error}"));
                    (None, None)
                }
            }
        };

        let (platform, action_rx) = if smoke_test {
            (None, None)
        } else {
            match Platform::new() {
                Ok((mut platform, rx)) => {
                    platform.updater.set_automatic(preferences.auto_update);
                    if preferences.auto_update {
                        platform.updater.check(false);
                    }
                    (Some(platform), Some(rx))
                }
                Err(error) => {
                    let existing = initial_error
                        .take()
                        .map(|e| format!("{e}; {error}"))
                        .unwrap_or(error);
                    initial_error = Some(format!("Failed to start platform layer: {existing}"));
                    (None, None)
                }
            }
        };

        let client_unavailable = client.is_none() && !smoke_test;
        let settings_loaded = smoke_test || client_unavailable;
        let settings = AppSettings::default();
        let init = AppInit {
            client,
            platform,
            preferences,
            settings,
            settings_loaded,
            isolated_smoke: smoke_test,
            demo_messages: cli.smoke_demo,
            initial_error,
            start_settings: cli.start_settings,
            smoke_root,
        };
        let app = match app::open_main_window(cx, init) {
            Ok(app) => app,
            Err(error) => {
                eprintln!("Failed to open Nexthrum window: {error}");
                startup_failed_bg.store(true, Ordering::SeqCst);
                std::process::exit(1);
            }
        };
        *app_slot.borrow_mut() = Some(app.clone());
        app::spawn_runtime_tasks(cx, app.clone(), client_rx, action_rx);

        if smoke_test {
            let entity = app.clone();
            let report = smoke_ok_bg.clone();
            let timeout = Duration::from_millis(cli.smoke_timeout_ms);
            cx.spawn(async move |cx| {
                let started = Instant::now();
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                    let (rendered, presented, viewport_ok) = cx.update(|cx| {
                        let state = entity.read(cx);
                        (
                            state.rendered_frames > 0,
                            state.first_frame_presented,
                            state
                                .last_viewport
                                .map(|size| size.width > px(0.) && size.height > px(0.))
                                .unwrap_or(false),
                        )
                    });
                    if rendered && presented && viewport_ok {
                        report.store(true, Ordering::SeqCst);
                        use std::io::Write as _;
                        println!("smoke-test: first frame rendered");
                        let _ = std::io::stdout().flush();
                        cx.update(|cx| {
                            entity.update(cx, |app, cx| app.quit(cx));
                        });
                        break;
                    }
                    if started.elapsed() >= timeout {
                        use std::io::Write as _;
                        eprintln!("smoke-test: timed out waiting for the first GPUI frame");
                        let _ = std::io::stderr().flush();
                        report.store(false, Ordering::SeqCst);
                        std::process::exit(1);
                    }
                }
            })
            .detach();
        }
    });

    if startup_failed.load(Ordering::SeqCst) {
        std::process::exit(1);
    }
    if smoke_test {
        if smoke_ok.load(Ordering::SeqCst) {
            println!("smoke-test: first frame rendered");
        } else {
            eprintln!("smoke-test: failed to render the first GPUI frame");
            std::process::exit(1);
        }
    }
}
