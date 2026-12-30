//! Dual-window lifecycle management, system tray integration, and OS helpers.
//!
//! Lifecycle guarantees:
//! - The `main` desktop window is the primary interface.
//! - The optional floating HUD orb (`companion` window) only appears on wake if
//!   the user explicitly turns `floating_orb_enabled` ON in Settings.
//! - When `run_in_background` is enabled, closing `main` hides it to the system tray.
//! - When `run_in_background` is disabled, or when the user invokes Turn Off / Quit,
//!   all audio and worker threads stop cleanly before process exit.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tracing::{debug, info, warn};

use crate::config::{ConfigPatch, ORB_SIZE_DEFAULT, ORB_SIZE_MAX, ORB_SIZE_MIN};
use crate::state::{ActivationSource, FsmEvent};
use crate::AppRuntime;

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const COMPANION_WINDOW_LABEL: &str = "companion";

const TRAY_ID: &str = "jarvis-tray";
const MENU_OPEN_MAIN: &str = "tray_open_main";
const MENU_PUSH_TO_TALK: &str = "tray_push_to_talk";
const MENU_STOP: &str = "tray_stop";
const MENU_QUIT: &str = "tray_quit";

const COMPANION_MARGIN_PX: i32 = 24;

/// Live geometry snapshot of the floating HUD orb window (in logical pixels).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct OrbGeometry {
    pub x: i32,
    pub y: i32,
    pub size: u32,
    pub layer_shell: bool,
}

static ORB_GEOMETRY: OnceLock<Mutex<OrbGeometry>> = OnceLock::new();

fn orb_state() -> &'static Mutex<OrbGeometry> {
    ORB_GEOMETRY.get_or_init(|| {
        Mutex::new(OrbGeometry {
            x: 100,
            y: 100,
            size: ORB_SIZE_DEFAULT,
            layer_shell: false,
        })
    })
}

fn logical_monitor_bounds(win: &tauri::WebviewWindow) -> (i32, i32) {
    if let Ok(Some(mon)) = win.current_monitor() {
        let scale = mon.scale_factor().max(1.0);
        let w = (mon.size().width as f64 / scale).round() as i32;
        let h = (mon.size().height as f64 / scale).round() as i32;
        return (w.max(640), h.max(480));
    }
    (1920, 1080)
}

/// Initializes saved floating orb geometry from `config.json` on startup WITHOUT
/// spawning a second WebView process (the `companion` window is lazily created only
/// when actually shown, saving ~250 MB RAM while idle).
pub fn configure_floating_orb_window(app: &AppHandle) {
    let cfg = app.state::<AppRuntime>().config_snapshot();
    let size = cfg.orb_size.clamp(ORB_SIZE_MIN, ORB_SIZE_MAX);
    let (mon_w, mon_h) = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .map(|w| logical_monitor_bounds(&w))
        .unwrap_or((1920, 1080));

    let default_x = (mon_w - size as i32 - COMPANION_MARGIN_PX).max(0);
    let default_y = (mon_h - size as i32 - COMPANION_MARGIN_PX - 36).max(0);
    let init_x = cfg
        .orb_x
        .unwrap_or(default_x)
        .clamp(0, (mon_w - size as i32).max(0));
    let init_y = cfg
        .orb_y
        .unwrap_or(default_y)
        .clamp(0, (mon_h - size as i32).max(0));

    if let Ok(mut g) = orb_state().lock() {
        *g = OrbGeometry {
            x: init_x,
            y: init_y,
            size,
            layer_shell: false,
        };
    }
}

/// Applies Linux GTK3 transparent CSS and Wayland `gtk-layer-shell` overlay binding
/// to a newly created `companion` WebviewWindow before showing it.
fn configure_companion_instance(companion: &tauri::WebviewWindow, x: i32, y: i32, size: u32) -> bool {
    #[allow(unused_mut)]
    let mut layer_shell_active = false;

    #[cfg(target_os = "linux")]
    {
        if let Ok(gtk_win) = companion.gtk_window() {
            use gtk::glib::object::ObjectType;
            use gtk::prelude::*;

            gtk_win.set_app_paintable(true);
            gtk_win.set_decorated(false);
            gtk_win.set_accept_focus(false);
            gtk_win.style_context().add_class("jarvis-orb-window");
            gtk_win.set_size_request(size as i32, size as i32);
            gtk_win.resize(size as i32, size as i32);

            if let Some(screen) = gtk::prelude::WidgetExt::screen(&gtk_win) {
                if let Some(visual) = screen.rgba_visual() {
                    gtk_win.set_visual(Some(&visual));
                }
                let css = gtk::CssProvider::new();
                let _ = css.load_from_data(
                    b"window.jarvis-orb-window, \
                      window.jarvis-orb-window.background, \
                      window.jarvis-orb-window > *, \
                      window.jarvis-orb-window decoration { \
                        background-color: transparent; \
                        background-image: none; \
                        border: none; \
                        box-shadow: none; \
                        outline: none; \
                      }",
                );
                gtk::StyleContext::add_provider_for_screen(
                    &screen,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }

            if !gtk_win.is_mapped() {
                if gtk_win.is_realized() {
                    gtk_win.unrealize();
                }
                let win_ptr = gtk_win.as_ptr() as *mut std::ffi::c_void;
                if linux_layer_shell::init_overlay(win_ptr, x, y) {
                    layer_shell_active = true;
                    info!(
                        target: "jarvis::window",
                        x,
                        y,
                        size,
                        "lazy floating orb attached to Wayland layer-shell overlay"
                    );
                }
            }
        }
    }

    if !layer_shell_active {
        let _ = companion.set_size(LogicalSize::new(size as f64, size as f64));
        let _ = companion.set_position(LogicalPosition::new(x as f64, y as f64));
    }

    layer_shell_active
}

/// Returns the current floating orb geometry & whether Wayland layer-shell is active.
pub fn get_orb_geometry() -> OrbGeometry {
    orb_state()
        .lock()
        .map(|g| *g)
        .unwrap_or(OrbGeometry {
            x: 100,
            y: 100,
            size: ORB_SIZE_DEFAULT,
            layer_shell: false,
        })
}

/// Moves the floating orb by `(dx, dy)` logical pixels (used for live drag on Wayland layer-shell).
pub fn move_floating_orb_by(app: &AppHandle, dx: i32, dy: i32) -> OrbGeometry {
    let Some(companion) = app.get_webview_window(COMPANION_WINDOW_LABEL) else {
        return get_orb_geometry();
    };
    let (mon_w, mon_h) = logical_monitor_bounds(&companion);

    let updated = {
        let Ok(mut g) = orb_state().lock() else {
            return get_orb_geometry();
        };
        let max_x = (mon_w - g.size as i32).max(0);
        let max_y = (mon_h - g.size as i32).max(0);
        g.x = (g.x + dx).clamp(0, max_x);
        g.y = (g.y + dy).clamp(0, max_y);
        *g
    };

    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = app_main.get_webview_window(COMPANION_WINDOW_LABEL) {
            #[cfg(target_os = "linux")]
            if updated.layer_shell {
                if let Ok(gtk_win) = win.gtk_window() {
                    use gtk::glib::object::ObjectType;
                    linux_layer_shell::set_position(
                        gtk_win.as_ptr() as *mut std::ffi::c_void,
                        updated.x,
                        updated.y,
                    );
                }
                return;
            }
            let _ = win.set_position(LogicalPosition::new(updated.x as f64, updated.y as f64));
        }
    });

    updated
}

/// Resizes the floating orb to `size × size` logical pixels (`120..=420`), clamping position in-bounds.
pub fn set_floating_orb_size(app: &AppHandle, size: u32) -> OrbGeometry {
    let Some(companion) = app.get_webview_window(COMPANION_WINDOW_LABEL) else {
        return get_orb_geometry();
    };
    let clamped = size.clamp(ORB_SIZE_MIN, ORB_SIZE_MAX);
    let (mon_w, mon_h) = logical_monitor_bounds(&companion);

    let updated = {
        let Ok(mut g) = orb_state().lock() else {
            return get_orb_geometry();
        };
        g.size = clamped;
        let max_x = (mon_w - clamped as i32).max(0);
        let max_y = (mon_h - clamped as i32).max(0);
        g.x = g.x.clamp(0, max_x);
        g.y = g.y.clamp(0, max_y);
        *g
    };

    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = app_main.get_webview_window(COMPANION_WINDOW_LABEL) {
            #[cfg(target_os = "linux")]
            if updated.layer_shell {
                if let Ok(gtk_win) = win.gtk_window() {
                    use gtk::glib::object::ObjectType;
                    use gtk::prelude::*;
                    gtk_win.set_size_request(updated.size as i32, updated.size as i32);
                    gtk_win.resize(updated.size as i32, updated.size as i32);
                    linux_layer_shell::set_position(
                        gtk_win.as_ptr() as *mut std::ffi::c_void,
                        updated.x,
                        updated.y,
                    );
                }
                return;
            }
            let _ = win.set_size(LogicalSize::new(updated.size as f64, updated.size as f64));
        }
    });

    updated
}

/// Persists the current floating orb position and size to `config.json`.
pub fn save_orb_geometry(app: &AppHandle) -> Result<OrbGeometry, String> {
    let mut geom = get_orb_geometry();

    // On non-layer-shell (Windows / X11), sync actual window position after native startDragging().
    if !geom.layer_shell {
        if let Some(win) = app.get_webview_window(COMPANION_WINDOW_LABEL) {
            if let (Ok(pos), Ok(scale)) = (win.outer_position(), win.scale_factor()) {
                let scale = scale.max(1.0);
                geom.x = (pos.x as f64 / scale).round() as i32;
                geom.y = (pos.y as f64 / scale).round() as i32;
                if let Ok(mut g) = orb_state().lock() {
                    g.x = geom.x;
                    g.y = geom.y;
                }
            }
        }
    }

    let runtime = app.state::<AppRuntime>();
    let _ = runtime.update_config(
        app,
        ConfigPatch {
            orb_size: Some(geom.size),
            orb_x: Some(geom.x),
            orb_y: Some(geom.y),
            ..Default::default()
        },
    )?;

    debug!(
        target: "jarvis::window",
        x = geom.x,
        y = geom.y,
        size = geom.size,
        "saved floating orb geometry"
    );
    Ok(geom)
}

#[cfg(target_os = "linux")]
mod linux_layer_shell {
    use super::OnceLock;
    use libloading::{Library, Symbol};
    use std::ffi::{c_char, c_int, c_void, CString};

    // Exact enum values from gtk-layer-shell.h (v0.10)
    const LAYER_OVERLAY: c_int = 3;
    const EDGE_LEFT: c_int = 0;
    const EDGE_TOP: c_int = 2;
    const KEYBOARD_MODE_NONE: c_int = 0;

    static LAYER_SHELL_LIB: OnceLock<Option<Library>> = OnceLock::new();

    fn load_lib() -> Option<&'static Library> {
        LAYER_SHELL_LIB
            .get_or_init(|| {
                for name in [
                    "libgtk-layer-shell.so.0",
                    "libgtk-layer-shell.so",
                    "/usr/lib/x86_64-linux-gnu/libgtk-layer-shell.so.0",
                    "/usr/lib/aarch64-linux-gnu/libgtk-layer-shell.so.0",
                ] {
                    if let Ok(lib) = unsafe { Library::new(name) } {
                        return Some(lib);
                    }
                }
                None
            })
            .as_ref()
    }

    pub fn init_overlay(gtk_window_ptr: *mut c_void, x: i32, y: i32) -> bool {
        let Some(lib) = load_lib() else {
            return false;
        };

        unsafe {
            let Ok(is_supported): Result<Symbol<unsafe extern "C" fn() -> c_int>, _> =
                lib.get(b"gtk_layer_is_supported\0")
            else {
                return false;
            };
            if is_supported() == 0 {
                return false;
            }

            let Ok(init_for_window): Result<Symbol<unsafe extern "C" fn(*mut c_void)>, _> =
                lib.get(b"gtk_layer_init_for_window\0")
            else {
                return false;
            };
            let Ok(set_layer): Result<Symbol<unsafe extern "C" fn(*mut c_void, c_int)>, _> =
                lib.get(b"gtk_layer_set_layer\0")
            else {
                return false;
            };
            let Ok(set_anchor): Result<Symbol<unsafe extern "C" fn(*mut c_void, c_int, c_int)>, _> =
                lib.get(b"gtk_layer_set_anchor\0")
            else {
                return false;
            };
            let Ok(set_margin): Result<Symbol<unsafe extern "C" fn(*mut c_void, c_int, c_int)>, _> =
                lib.get(b"gtk_layer_set_margin\0")
            else {
                return false;
            };
            let Ok(set_keyboard_mode): Result<
                Symbol<unsafe extern "C" fn(*mut c_void, c_int)>,
                _,
            > = lib.get(b"gtk_layer_set_keyboard_mode\0")
            else {
                return false;
            };

            init_for_window(gtk_window_ptr);
            set_layer(gtk_window_ptr, LAYER_OVERLAY);
            set_keyboard_mode(gtk_window_ptr, KEYBOARD_MODE_NONE);
            // Anchor TOP | LEFT so (margin_left, margin_top) places the orb anywhere on screen.
            set_anchor(gtk_window_ptr, EDGE_LEFT, 1);
            set_anchor(gtk_window_ptr, EDGE_TOP, 1);
            set_margin(gtk_window_ptr, EDGE_LEFT, x.max(0));
            set_margin(gtk_window_ptr, EDGE_TOP, y.max(0));

            if let Ok(set_ns) = lib
                .get::<Symbol<unsafe extern "C" fn(*mut c_void, *const c_char)>>(
                    b"gtk_layer_set_namespace\0",
                )
            {
                if let Ok(ns) = CString::new("jarvis-orb") {
                    set_ns(gtk_window_ptr, ns.as_ptr());
                }
            }

            true
        }
    }

    pub fn set_position(gtk_window_ptr: *mut c_void, x: i32, y: i32) {
        let Some(lib) = load_lib() else {
            return;
        };
        unsafe {
            if let Ok(set_margin) = lib
                .get::<Symbol<unsafe extern "C" fn(*mut c_void, c_int, c_int)>>(
                    b"gtk_layer_set_margin\0",
                )
            {
                set_margin(gtk_window_ptr, EDGE_LEFT, x.max(0));
                set_margin(gtk_window_ptr, EDGE_TOP, y.max(0));
            }
        }
    }
}

/// Lazily creates (if needed) and shows ONLY the optional floating HUD orb (`companion`)
/// on the main UI thread at its saved position/size.
pub fn show_companion_only(app: &AppHandle) {
    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        let geom = get_orb_geometry();
        if let Some(existing) = app_main.get_webview_window(COMPANION_WINDOW_LABEL) {
            if !geom.layer_shell {
                let _ = existing.set_size(LogicalSize::new(geom.size as f64, geom.size as f64));
                let _ = existing.set_position(LogicalPosition::new(geom.x as f64, geom.y as f64));
            }
            let _ = existing.show();
            return;
        }

        let assistant = app_main.state::<AppRuntime>().config_snapshot().assistant_name;
        let title = format!("{assistant} Orb");

        match WebviewWindowBuilder::new(
            &app_main,
            COMPANION_WINDOW_LABEL,
            WebviewUrl::App("index.html".into()),
        )
        .title(&title)
        .inner_size(geom.size as f64, geom.size as f64)
        .resizable(true)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .visible(false)
        .build()
        {
            Ok(win) => {
                let layer_shell = configure_companion_instance(&win, geom.x, geom.y, geom.size);
                if let Ok(mut g) = orb_state().lock() {
                    g.layer_shell = layer_shell;
                }
                if let Err(err) = win.show() {
                    warn!(target: "jarvis::window", error = %err, "failed to show lazy floating orb");
                }
                if !layer_shell {
                    let _ = win.set_always_on_top(true);
                }
                info!(target: "jarvis::window", layer_shell, "created and shown floating HUD orb");
            }
            Err(err) => {
                warn!(target: "jarvis::window", error = %err, "failed to create lazy floating orb window");
            }
        }
    });
}

/// Immediately hides and destroys the optional floating HUD orb window (`companion`)
/// so Wayland layer-shell unmaps it in `< 1 ms` and WebKit RAM (~250 MB) is freed.
pub fn hide_companion(app: &AppHandle) {
    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(companion) = app_main.get_webview_window(COMPANION_WINDOW_LABEL) {
            let _ = companion.hide();
            if let Err(err) = companion.destroy() {
                warn!(target: "jarvis::window", error = %err, "failed to destroy floating orb window");
            }
            crate::os_util::trim_process_heap();
            debug!(target: "jarvis::window", "floating HUD orb hidden and destroyed (WebView RAM freed)");
        }
    });
}

/// Explicitly shows and focuses the full `main` Control Workspace window,
/// lazily recreating it if it was destroyed to tray to free WebKit RAM (`ADR-UI-06`).
pub fn show_main_window(app: &AppHandle) {
    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(main_win) = app_main.get_webview_window(MAIN_WINDOW_LABEL) {
            let _ = main_win.unminimize();
            let _ = main_win.show();
            let _ = main_win.set_focus();
            info!(target: "jarvis::window", "focused existing main Control Workspace window");
            return;
        }

        let title = app_main
            .state::<AppRuntime>()
            .config_snapshot()
            .assistant_name;

        match WebviewWindowBuilder::new(
            &app_main,
            MAIN_WINDOW_LABEL,
            WebviewUrl::App("index.html".into()),
        )
        .title(&title)
        .inner_size(980.0, 680.0)
        .min_inner_size(760.0, 540.0)
        .resizable(true)
        .center()
        .build()
        {
            Ok(win) => {
                let _ = win.show();
                let _ = win.set_focus();
                info!(target: "jarvis::window", "recreated main Control Workspace window from tray");
            }
            Err(err) => {
                warn!(target: "jarvis::window", error = %err, "failed to recreate main window");
            }
        }
    });
}

/// Updates window titles and tray tooltip whenever the assistant is renamed.
pub fn sync_assistant_identity(app: &AppHandle, assistant_name: &str) {
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.set_title(assistant_name);
    }
    if let Some(companion) = app.get_webview_window(COMPANION_WINDOW_LABEL) {
        let _ = companion.set_title(&format!("{assistant_name} Orb"));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(assistant_name));
    }
}

/// Builds the system tray icon and menu with Open, Push-to-Talk, Stop, and Quit actions.
pub fn setup_system_tray(app: &AppHandle, assistant_name: &str) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(
        app,
        MENU_OPEN_MAIN,
        format!("Open {assistant_name}"),
        true,
        None::<&str>,
    )?;
    let ptt_item = MenuItem::with_id(app, MENU_PUSH_TO_TALK, "Push-to-Talk", true, None::<&str>)?;
    let stop_item = MenuItem::with_id(app, MENU_STOP, "Stop / Sleep", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(
        app,
        MENU_QUIT,
        format!("Turn Off / Quit {assistant_name}"),
        true,
        None::<&str>,
    )?;

    let menu = Menu::with_items(app, &[&open_item, &ptt_item, &stop_item, &separator, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(assistant_name)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_OPEN_MAIN => show_main_window(app),
            MENU_PUSH_TO_TALK => {
                let runtime = app.state::<AppRuntime>();
                let cfg = runtime.config_snapshot();
                runtime.dispatch(
                    app,
                    FsmEvent::Wake {
                        source: ActivationSource::PushToTalk,
                        greeting: cfg.format_greeting(),
                        already_listening_reply: Some(cfg.format_already_listening()),
                    },
                );
            }
            MENU_STOP => {
                let runtime = app.state::<AppRuntime>();
                runtime.dispatch(app, FsmEvent::Stop);
            }
            MENU_QUIT => {
                shutdown_app(app);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    info!(target: "jarvis::window", "system tray initialized");
    Ok(())
}

/// Handles `main` and `companion` window close requests according to `run_in_background`.
pub fn handle_window_event(window: &tauri::Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        let app = window.app_handle();
        let label = window.label();

        if label == COMPANION_WINDOW_LABEL {
            // Closing companion hides it cleanly and transitions FSM back to Sleeping.
            api.prevent_close();
            let runtime = app.state::<AppRuntime>();
            runtime.dispatch(app, FsmEvent::Stop);
            return;
        }

        if label == MAIN_WINDOW_LABEL {
            let runtime = app.state::<AppRuntime>();
            if runtime.config_snapshot().run_in_background {
                // Zero-WebView background tray mode (`ADR-UI-06`): allow main WebView to destroy
                // so ~200+ MB of WebKitWebProcess RAM is freed immediately while tray & audio keep running!
                info!(
                    target: "jarvis::window",
                    "main window closed to system tray (destroying WebView to free RAM)"
                );
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    crate::os_util::trim_process_heap();
                });
            } else {
                api.prevent_close();
                info!(
                    target: "jarvis::window",
                    "main window closed with run_in_background = false; performing full shutdown"
                );
                shutdown_app(app);
            }
        }
    }
}

/// Single authoritative shutdown path for exiting the application cleanly.
///
/// Stops all microphone capture, wake-word, and TTS playback threads, then
/// removes the tray icon and exits with status `0` on the main UI thread.
pub fn shutdown_app(app: &AppHandle) {
    info!(target: "jarvis::lifecycle", "executing clean full shutdown");
    let runtime = app.state::<AppRuntime>();
    runtime.mark_quitting();
    runtime.shutdown(app);

    let app_for_exit = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = app_for_exit.remove_tray_by_id(TRAY_ID) {
            drop(tray);
        }
        app_for_exit.exit(0);
    });
}

/// Triggers a clean full shutdown from a background worker thread (such as the
/// voice `"Jarvis, turn off"` spotter) without deadlocking on thread join or
/// touching GTK/tray APIs off the main UI thread.
pub fn shutdown_app_from_background_thread(app: AppHandle) {
    std::thread::spawn(move || {
        shutdown_app(&app);
    });
}

/// Opens a local assets directory in the OS native file manager (`open_assets_folder`).
pub fn open_folder_in_file_manager(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create folder {}: {e}", dir.display()))?;
    }

    #[cfg(target_os = "linux")]
    let child = crate::os_util::command("xdg-open").arg(dir).spawn();

    #[cfg(target_os = "windows")]
    let child = crate::os_util::command("explorer").arg(dir).spawn();

    #[cfg(target_os = "macos")]
    let child = crate::os_util::command("open").arg(dir).spawn();

    let spawned = child.map_err(|e| format!("Failed to open folder {}: {e}", dir.display()))?;
    crate::os_util::reap_child_in_background(spawned);
    info!(target: "jarvis::window", path = %dir.display(), "opened assets folder in file manager");
    Ok(())
}
