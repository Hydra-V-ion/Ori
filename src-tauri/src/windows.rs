//! Gestion des fenêtres `main` et `spotlight`.

use serde_json::json;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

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

// ───────────────────────── Mascotte flottante (« companion ») ─────────────────────────

/// Place la mascotte en bas à droite de l'écran, au-dessus de la barre des tâches.
fn position_companion(app: &AppHandle) {
    let Some(win) = app.get_webview_window("companion") else { return };
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    let (Some(mon), Ok(size)) = (monitor, win.outer_size()) else { return };

    let margin = (32.0 * mon.scale_factor()) as i32;
    let mon_pos = mon.position();
    let mon_size = mon.size();
    let x = mon_pos.x + mon_size.width as i32 - size.width as i32 - margin;
    let y = mon_pos.y + mon_size.height as i32 - size.height as i32 - margin;
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

pub fn show_companion(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("companion") {
        position_companion(app);
        let _ = w.show();
    }
}

pub fn hide_companion(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("companion") {
        let _ = w.hide();
    }
}

/// Distance (en pixels) à partir de laquelle le regard de la mascotte est au maximum.
const GAZE_RANGE: f64 = 400.0;

/// Suit le curseur à l'échelle de l'écran et envoie sa direction normalisée (-1 à 1) à la mascotte.
/// Si le système ne donne pas accès au curseur global (Wayland, par exemple), le suivi s'arrête.
pub fn start_pointer_tracking(app: AppHandle) {
    std::thread::spawn(move || {
        use enigo::{Enigo, Mouse, Settings};
        let Ok(enigo) = Enigo::new(&Settings::default()) else {
            eprintln!("[ori] suivi du curseur indisponible");
            return;
        };
        let mut last = (f64::NAN, f64::NAN);
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let Some(win) = app.get_webview_window("companion") else { continue };
            if !win.is_visible().unwrap_or(false) {
                continue;
            }
            let Ok((px, py)) = enigo.location() else {
                eprintln!("[ori] position du curseur illisible : suivi arrêté");
                return;
            };
            let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else { continue };
            let cx = pos.x as f64 + size.width as f64 / 2.0;
            let cy = pos.y as f64 + size.height as f64 / 2.0;
            let nx = ((px as f64 - cx) / GAZE_RANGE).clamp(-1.0, 1.0);
            let ny = ((py as f64 - cy) / GAZE_RANGE).clamp(-1.0, 1.0);
            if (nx - last.0).abs() + (ny - last.1).abs() > 0.02 {
                last = (nx, ny);
                let _ = app.emit_to("companion", "ori://pointer", json!({ "x": nx, "y": ny }));
            }
        }
    });
}
