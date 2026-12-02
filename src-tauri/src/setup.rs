//! Assistant de premier lancement : état d'Ollama et des modèles, téléchargement avec progression.

use crate::settings::SettingsState;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

const DOWNLOAD_PAGE: &str = "https://ollama.com/download";

#[derive(Serialize)]
pub struct SetupStatus {
    pub ollama: bool,
    pub fast_model: String,
    pub medium_model: String,
    pub fast_ok: bool,
    pub medium_ok: bool,
}

#[derive(Serialize, Clone)]
struct PullProgress {
    model: String,
    status: String,
    percent: Option<f64>,
}

/// Noms des modèles installés, ou None si Ollama ne répond pas.
async fn installed_models(base: &str) -> Option<Vec<String>> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(3)).build().ok()?;
    let v: Value = client.get(format!("{base}/api/tags")).send().await.ok()?.json().await.ok()?;
    Some(
        v["models"]
            .as_array()?
            .iter()
            .filter_map(|m| m["name"].as_str().map(str::to_string))
            .collect(),
    )
}

fn has(installed: &[String], model: &str) -> bool {
    let latest = format!("{model}:latest");
    installed.iter().any(|n| n == model || *n == latest)
}

#[tauri::command]
pub async fn setup_status(state: State<'_, SettingsState>) -> Result<SetupStatus, String> {
    let (base, models) = {
        let s = state.0.lock().map_err(|e| e.to_string())?;
        (s.ollama_url.trim_end_matches('/').to_string(), s.models.clone())
    };
    let installed = installed_models(&base).await;
    let ollama = installed.is_some();
    let names = installed.unwrap_or_default();
    Ok(SetupStatus {
        ollama,
        fast_ok: has(&names, &models.fast),
        medium_ok: has(&names, &models.medium),
        fast_model: models.fast,
        medium_model: models.medium,
    })
}

/// Télécharge les modèles demandés, l'un après l'autre, en émettant `ori://pull`.
#[tauri::command]
pub async fn pull_models(
    app: AppHandle,
    state: State<'_, SettingsState>,
    models: Vec<String>,
) -> Result<(), String> {
    let base = {
        let s = state.0.lock().map_err(|e| e.to_string())?;
        s.ollama_url.trim_end_matches('/').to_string()
    };
    let client = reqwest::Client::new();
    for model in models {
        pull_one(&app, &client, &base, &model).await?;
    }
    Ok(())
}

async fn pull_one(app: &AppHandle, client: &reqwest::Client, base: &str, model: &str) -> Result<(), String> {
    let resp = client
        .post(format!("{base}/api/pull"))
        .json(&json!({ "name": model, "stream": true }))
        .send()
        .await
        .map_err(|e| format!("Ollama est injoignable ({e})."))?;
    if !resp.status().is_success() {
        return Err(format!("Ollama a répondu {}", resp.status()));
    }
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("téléchargement interrompu : {e}"))?;
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            handle_line(app, model, &line)?;
        }
    }
    if !buf.is_empty() {
        handle_line(app, model, &buf)?;
    }
    Ok(())
}

fn handle_line(app: &AppHandle, model: &str, raw: &[u8]) -> Result<(), String> {
    let line = raw.trim_ascii();
    if line.is_empty() {
        return Ok(());
    }
    let v: Value = serde_json::from_slice(line).map_err(|e| format!("réponse illisible : {e}"))?;
    if let Some(err) = v["error"].as_str() {
        return Err(err.to_string());
    }
    let percent = match (v["completed"].as_f64(), v["total"].as_f64()) {
        (Some(c), Some(t)) if t > 0.0 => Some((c / t * 100.0).round()),
        _ => None,
    };
    let status = v["status"].as_str().unwrap_or("").to_string();
    let _ = app.emit("ori://pull", PullProgress { model: model.to_string(), status, percent });
    Ok(())
}

/// Ouvre la page de téléchargement d'Ollama (adresse fixe).
#[tauri::command]
pub fn open_download_page() -> Result<(), String> {
    #[cfg(windows)]
    let result = std::process::Command::new("cmd").args(["/C", "start", "", DOWNLOAD_PAGE]).spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open").arg(DOWNLOAD_PAGE).spawn();
    result.map(|_| ()).map_err(|e| format!("impossible d'ouvrir le navigateur : {e}"))
}
