//! Gestion des fenêtres `main` et `spotlight`.

use tauri::{AppHandle, Manager, PhysicalPosition};

pub fn is_visible(app: &AppHandle, label: &str) -> bool {
    app.get_webview_window(label)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Centre horizontalement, dans le tiers supérieur de l'écran.
fn position_spotlight(app: &AppHandle) {
    let Some(win) = app.get_webview_window("spotlight") else { return };
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    let (Some(mon), Ok(size)) = (monitor, win.outer_size()) else { return };

    let mon_pos = mon.position();
    let mon_size = mon.size();
    let x = mon_pos.x + (mon_size.width as i32 - size.width as i32) / 2;
    let y = mon_pos.y + (mon_size.height as f64 * 0.22) as i32;
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

pub fn show_spotlight(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("spotlight") {
        position_spotlight(app);
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn hide_spotlight(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("spotlight") {
        let _ = w.hide();
    }
}

pub fn toggle_spotlight(app: &AppHandle) {
    if is_visible(app, "spotlight") {
        hide_spotlight(app);
    } else {
        show_spotlight(app);
    }
}
