use crate::ollama::ModelTier;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, State};

/// Source unique des modèles par défaut : config/models.json (lu à la compilation).
const DEFAULT_MODELS: &str = include_str!("../../config/models.json");

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Models {
    pub fast: String,
    pub medium: String,
}

/// Forme brute de config/models.json, sans #[serde(default)] (évite la récursion).
#[derive(Deserialize)]
struct ModelsFile {
    fast: String,
    medium: String,
}

impl Default for Models {
    fn default() -> Self {
        let f: ModelsFile =
            serde_json::from_str(DEFAULT_MODELS).expect("config/models.json invalide");
        Self { fast: f.fast, medium: f.medium }
    }
}

impl Models {
    pub fn for_tier(&self, tier: ModelTier) -> &str {
        match tier {
            ModelTier::Fast => &self.fast,
            ModelTier::Medium => &self.medium,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct FirebaseConfig {
    pub project_id: String,
    pub api_key: String,
    pub user_id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Mascot {
    pub color: String,
    pub shape: String,
}

impl Default for Mascot {
    fn default() -> Self {
        Self { color: "#10B981".into(), shape: "round".into() }
    }
}

/// Fournisseur de modèle actif. Les images passent toujours par le modèle vision local.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Ollama,
    Gemini,
    Claude,
}

/// Clés API et modèles des fournisseurs cloud. Stockés dans settings.json (hors dépôt Git).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct CloudSettings {
    pub gemini_key: String,
    pub gemini_fast: String,
    pub gemini_medium: String,
    pub claude_key: String,
    pub claude_fast: String,
    pub claude_medium: String,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            gemini_key: String::new(),
            gemini_fast: "gemini-2.5-flash-lite".into(),
            gemini_medium: "gemini-2.5-flash".into(),
            claude_key: String::new(),
            claude_fast: "claude-haiku-5-5".into(),
            claude_medium: "claude-sonnet-5-5".into(),
        }
    }
}

impl CloudSettings {
    pub fn key(&self, provider: Provider) -> &str {
        match provider {
            Provider::Gemini => self.gemini_key.as_str(),
            Provider::Claude => self.claude_key.as_str(),
            Provider::Ollama => "",
        }
    }
}

/// Dossier de travail autorisé pour les outils fichiers.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Project {
    pub name: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AppSettings {
    pub shortcut: String,
    pub hide_spotlight_on_blur: bool,
    pub ollama_url: String,
    pub models: Models,
    pub projects: Vec<Project>,
    pub active_project: Option<String>,
    pub vision_model: String,
    pub firebase: FirebaseConfig,
    pub mascot: Mascot,
    pub provider: Provider,
    pub cloud: CloudSettings,
    /// Demande une validation pour les commandes sensibles (destructrices ou hors liste).
    pub confirm_commands: bool,
    /// Affiche la mascotte flottante permanente.
    pub companion: bool,
}

impl AppSettings {
    /// Modèle à utiliser pour un niveau, selon le fournisseur actif.
    pub fn model_for(&self, tier: ModelTier) -> String {
        match self.provider {
            Provider::Ollama => self.models.for_tier(tier).to_string(),
            Provider::Gemini | Provider::Claude => {
                let c = &self.cloud;
                let (fast, medium) = match self.provider {
                    Provider::Gemini => (&c.gemini_fast, &c.gemini_medium),
                    _ => (&c.claude_fast, &c.claude_medium),
                };
                match tier {
                    ModelTier::Fast => fast.clone(),
                    ModelTier::Medium => medium.clone(),
                }
            }
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            shortcut: "Ctrl+Alt+Space".into(),
            hide_spotlight_on_blur: true,
            ollama_url: "http://localhost:11434".into(),
            models: Models::default(),
            projects: vec![],
            active_project: None,
            vision_model: "qwen2.5vl:7b".into(),
            firebase: FirebaseConfig::default(),
            mascot: Mascot::default(),
            provider: Provider::default(),
            cloud: CloudSettings::default(),
            confirm_commands: true,
            companion: true,
        }
    }
}

pub struct SettingsState(pub Mutex<AppSettings>);

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

pub fn load(app: &AppHandle) -> AppSettings {
    settings_path(app)
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn persist(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(settings_path(app)?, json).map_err(|e| e.to_string())
}

/// Supprime le préfixe `\\?\` que Windows ajoute aux chemins canoniques.
fn clean_path(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

#[tauri::command]
pub fn get_settings(state: State<SettingsState>) -> AppSettings {
    state.0.lock().unwrap().clone()
}

/// Sauvegarde les réglages (le raccourci est géré par `set_global_shortcut`).
#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<SettingsState>,
    mut settings: AppSettings,
) -> Result<(), String> {
    let mut guard = state.0.lock().unwrap();
    settings.shortcut = guard.shortcut.clone();
    persist(&app, &settings)?;
    *guard = settings;
    Ok(())
}

/// Ajoute un dossier comme projet et le rend actif.
#[tauri::command]
pub fn add_project(
    app: AppHandle,
    state: State<SettingsState>,
    path: String,
) -> Result<AppSettings, String> {
    let canon = PathBuf::from(&path)
        .canonicalize()
        .map_err(|e| format!("dossier introuvable : {e}"))?;
    if !canon.is_dir() {
        return Err("ce chemin n'est pas un dossier".into());
    }
    let clean = clean_path(&canon);
    let name = canon
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| clean.clone());

    let mut s = state.0.lock().map_err(|e| e.to_string())?;
    if !s.projects.iter().any(|p| p.path == clean) {
        s.projects.push(Project { name, path: clean.clone() });
    }
    s.active_project = Some(clean);
    persist(&app, &s)?;
    Ok(s.clone())
}

#[tauri::command]
pub fn remove_project(
    app: AppHandle,
    state: State<SettingsState>,
    path: String,
) -> Result<AppSettings, String> {
    let mut s = state.0.lock().map_err(|e| e.to_string())?;
    s.projects.retain(|p| p.path != path);
    if s.active_project.as_deref() == Some(path.as_str()) {
        s.active_project = None;
    }
    persist(&app, &s)?;
    Ok(s.clone())
}

#[tauri::command]
pub fn set_active_project(
    app: AppHandle,
    state: State<SettingsState>,
    path: Option<String>,
) -> Result<AppSettings, String> {
    let mut s = state.0.lock().map_err(|e| e.to_string())?;
    s.active_project = path;
    persist(&app, &s)?;
    Ok(s.clone())
}
