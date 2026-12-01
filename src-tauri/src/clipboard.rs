//! Capture silencieuse de la sélection courante via le presse-papiers.
//!
//! Séquence : sauvegarde -> vidage -> Ctrl+C simulé -> lecture -> restauration.
//! On VIDE le presse-papiers avant la copie (au lieu de comparer avant/après) :
//! ainsi une sélection identique à l'ancien contenu est quand même détectée.

use arboard::{Clipboard, ImageData};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::{thread::sleep, time::Duration};

const MAX_CONTEXT_CHARS: usize = 20_000;

enum Saved {
    Text(String),
    Image(ImageData<'static>),
    Empty,
}

pub struct Captured {
    pub text: String,
    pub truncated: bool,
}

pub fn capture_selection() -> Result<Option<Captured>, String> {
    let mut cb = Clipboard::new().map_err(|e| e.to_string())?;

    // 1. Sauvegarde du contenu actuel (texte, sinon image).
    let saved = match cb.get_text() {
        Ok(t) => Saved::Text(t),
        Err(_) => match cb.get_image() {
            Ok(img) => Saved::Image(img.to_owned_img()),
            Err(_) => Saved::Empty,
        },
    };

    let _ = cb.clear();

    // 2. Ctrl+C simulé. L'utilisateur tient encore Ctrl+Alt+Espace : on relâche
    //    d'abord les modificateurs gênants, sinon l'appli cible reçoit Alt+Ctrl+C.
    let copy_result = simulate_copy();

    // 3. Lecture avec petit polling (l'appli cible met parfois quelques ms à écrire).
    let mut selected: Option<String> = None;
    if copy_result.is_ok() {
        for _ in 0..12 {
            sleep(Duration::from_millis(25));
            if let Ok(t) = cb.get_text() {
                if !t.trim().is_empty() {
                    selected = Some(t);
                    break;
                }
            }
        }
    }

    // 4. Restauration immédiate du presse-papiers de l'utilisateur.
    match saved {
        Saved::Text(t) => {
            let _ = cb.set_text(t);
        }
        Saved::Image(img) => {
            let _ = cb.set_image(img);
        }
        Saved::Empty => {
            let _ = cb.clear();
        }
    }

    copy_result?;

    Ok(selected.map(|text| {
        if text.chars().count() > MAX_CONTEXT_CHARS {
            Captured { text: text.chars().take(MAX_CONTEXT_CHARS).collect(), truncated: true }
        } else {
            Captured { text, truncated: false }
        }
    }))
}

fn simulate_copy() -> Result<(), String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
    let e = |r: Result<(), enigo::InputError>| r.map_err(|e| e.to_string());

    // Laisse le temps à l'utilisateur de relâcher physiquement, puis neutralise les modificateurs.
    sleep(Duration::from_millis(120));
    for k in [Key::Alt, Key::Shift, Key::Meta, Key::Space] {
        e(enigo.key(k, Direction::Release))?;
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    e(enigo.key(modifier, Direction::Press))?;
    e(enigo.key(Key::Unicode('c'), Direction::Click))?;
    e(enigo.key(modifier, Direction::Release))?;
    Ok(())
}
