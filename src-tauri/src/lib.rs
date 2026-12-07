mod attachments;
mod clipboard;
mod cloud;
mod ollama;
mod settings;
mod setup;
mod tools;
mod windows;

use std::sync::Mutex;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use settings::{AppSettings, SettingsState};

#[derive(Clone, serde::Serialize)]
struct SpotlightPayload {
    context: Option<String>,
    truncated: bool,
}

// ───────────────────────── Raccourci global ─────────────────────────

fn on_shortcut(app: &AppHandle) {
    // Raccourci pressé alors que le spotlight est ouvert : on le referme.
    if windows::is_visible(app, "spotlight") {
        windows::hide_spotlight(app);
        return;
    }

    // La capture dort quelques ms : on sort du thread d'événements.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let captured = clipboard::capture_selection().unwrap_or_else(|e| {
            eprintln!("[ori] capture presse-papiers échouée : {e}");
            None
        });

        let payload = SpotlightPayload {
            truncated: captured.as_ref().is_some_and(|c| c.truncated),
            context: captured.map(|c| c.text),
        };

        windows::show_spotlight(&app);
        let _ = app.emit_to("spotlight", "ori://spotlight-opened", payload);
    });
}

#[tauri::command]
fn set_global_shortcut(
    app: AppHandle,
    state: State<SettingsState>,
    accelerator: String,
) -> Result<(), String> {
    let gs = app.global_shortcut();
    let mut settings = state.0.lock().unwrap();
    let old = settings.shortcut.clone();

    let _ = gs.unregister(old.as_str());
    if let Err(e) = gs.register(accelerator.as_str()) {
        let _ = gs.register(old.as_str()); // rollback
        return Err(format!("Raccourci invalide ou déjà pris : {e}"));
    }
    settings.shortcut = accelerator;
    settings::persist(&app, &settings)
}

// ───────────────────────── Commandes fenêtres ─────────────────────────

#[tauri::command]
fn hide_spotlight(app: AppHandle) {
    windows::hide_spotlight(&app);
}

#[tauri::command]
fn toggle_spotlight(app: AppHandle) {
    windows::toggle_spotlight(&app);
}

/// Clic sur la mascotte : ouvre la conversation et place le curseur dans la zone de saisie.
#[tauri::command]
fn show_main_focus(app: AppHandle) {
    windows::show_main(&app);
    let _ = app.emit_to("main", "ori://focus-input", ());
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    windows::show_main(&app);
    let _ = app.emit_to("main", "ori://open-settings", ());
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Affiche ou masque la mascotte flottante, et retient le choix.
#[tauri::command]
fn set_companion(app: AppHandle, state: State<SettingsState>, visible: bool) -> Result<(), String> {
    {
        let mut s = state.0.lock().map_err(|e| e.to_string())?;
        s.companion = visible;
        settings::persist(&app, &s)?;
    }
    if visible {
        windows::show_companion(&app);
    } else {
        windows::hide_companion(&app);
    }
    Ok(())
}

/// « Ouvrir dans l'application complète » : transfère la conversation vers `main`.
#[tauri::command]
fn open_in_main(app: AppHandle, payload: serde_json::Value) {
    windows::hide_spotlight(&app);
    windows::show_main(&app);
    let _ = app.emit_to("main", "ori://open-conversation", payload);
}

// ───────────────────────── System tray ─────────────────────────

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Ouvrir Ori", true, None::<&str>)?;
    let spot = MenuItem::with_id(app, "spotlight", "Fenêtre rapide", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &spot, &quit])?;

    TrayIconBuilder::with_id("ori-tray")
        .icon(app.default_window_icon().cloned().expect("icône par défaut manquante"))
        .tooltip("Ori")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => windows::show_main(app),
            "spotlight" => windows::toggle_spotlight(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                windows::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

// ───────────────────────── Point d'entrée ─────────────────────────

pub fn run() {
    tauri::Builder::default()
        // Doit être le premier plugin : une 2e instance réveille la 1re.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        on_shortcut(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();

            let settings: AppSettings = settings::load(&handle);
            let accelerator = settings.shortcut.clone();
            let companion_on = settings.companion;
            app.manage(SettingsState(Mutex::new(settings)));
            app.manage(tools::Approvals::default());

            if let Err(e) = handle.global_shortcut().register(accelerator.as_str()) {
                eprintln!("[ori] impossible d'enregistrer {accelerator} : {e}");
            }

            build_tray(&handle)?;

            // Mascotte flottante : affichée selon le réglage, suivi du curseur en continu.
            if companion_on {
                windows::show_companion(&handle);
            }
            windows::start_pointer_tracking(handle.clone());
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            // La croix masque la fenêtre principale au lieu de quitter.
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = window.hide();
            }
            // Le spotlight se masque à la perte de focus (réglable).
            ("spotlight", WindowEvent::Focused(false)) => {
                let app = window.app_handle();
                let hide = app
                    .state::<SettingsState>()
                    .0
                    .lock()
                    .map(|s| s.hide_spotlight_on_blur)
                    .unwrap_or(true);
                if hide {
                    windows::hide_spotlight(app);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            settings::get_settings,
            settings::save_settings,
            settings::add_project,
            settings::remove_project,
            settings::set_active_project,
            set_global_shortcut,
            hide_spotlight,
            toggle_spotlight,
            show_main_focus,
            open_settings,
            quit_app,
            set_companion,
            cloud::test_provider,
            open_in_main,
            ollama::chat_send,
            ollama::ollama_status,
            tools::resolve_approval,
            tools::undo_change,
            attachments::read_attachment,
            setup::setup_status,
            setup::pull_models,
            setup::open_download_page,
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement d'Ori");
}
