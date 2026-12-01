//! Lecture des pièces jointes côté Rust : texte/code, PDF (texte extrait) et images (base64).

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const MAX_TEXT: u64 = 200_000;
const MAX_PDF: u64 = 25_000_000;
const MAX_IMAGE: u64 = 8_000_000;
const MAX_PDF_CHARS: usize = 60_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Attachment {
    pub name: String,
    /// "text" | "pdf" | "image"
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    /// Image encodée en base64 (sans préfixe data:).
    #[serde(default)]
    pub image: Option<String>,
}

#[tauri::command]
pub fn read_attachment(path: String) -> Result<Attachment, String> {
    let p = Path::new(&path);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let size = fs::metadata(p)
        .map_err(|e| format!("fichier introuvable : {e}"))?
        .len();

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" => {
            if size > MAX_IMAGE {
                return Err("image trop lourde (limite 8 Mo)".into());
            }
            let bytes = fs::read(p).map_err(|e| e.to_string())?;
            Ok(Attachment {
                name,
                kind: "image".into(),
                text: None,
                image: Some(STANDARD.encode(bytes)),
            })
        }
        "pdf" => {
            if size > MAX_PDF {
                return Err("PDF trop lourd (limite 25 Mo)".into());
            }
            // pdf-extract peut paniquer sur des fichiers malformés : on isole l'appel.
            let owned = path.clone();
            let extracted = std::panic::catch_unwind(move || pdf_extract::extract_text(&owned))
                .map_err(|_| "extraction PDF interrompue".to_string())?
                .map_err(|e| format!("extraction PDF échouée : {e}"))?;
            let mut text = extracted.trim().to_string();
            if text.is_empty() {
                return Err("PDF sans texte extractible (scan ?)".into());
            }
            if text.chars().count() > MAX_PDF_CHARS {
                text = text.chars().take(MAX_PDF_CHARS).collect::<String>() + "\n… (texte tronqué)";
            }
            Ok(Attachment { name, kind: "pdf".into(), text: Some(text), image: None })
        }
        _ => {
            if size > MAX_TEXT {
                return Err("fichier trop gros (limite 200 Ko)".into());
            }
            let text = fs::read_to_string(p).map_err(|_| {
                "type non pris en charge (texte UTF-8, PDF ou image attendus)".to_string()
            })?;
            Ok(Attachment { name, kind: "text".into(), text: Some(text), image: None })
        }
    }
}
