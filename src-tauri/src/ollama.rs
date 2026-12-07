//! Moteur Ollama : routage, pièces jointes, streaming, boucle d'outils et filet de sécurité
//! pour les appels d'outils écrits en texte brut par le modèle.

use crate::attachments::Attachment;
use crate::cloud;
use crate::settings::{AppSettings, Provider, SettingsState};
use crate::tools::{self, Approvals};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

const PERSONA: &str = "Tu es Ori, un compagnon de bureau pour développeur. \
Tu tutoies l'utilisateur. Tu es direct, vif, un brin malicieux, et tu vas droit au but. \
Pas de formule d'accueil ni de politesse creuse : jamais « Bonjour ! Comment puis-je vous aider ? ». \
Sur une question simple, réponds court. Sur un sujet technique, structure proprement \
(Markdown, blocs de code annotés avec leur langage). Si la demande est ambiguë, pose une \
question précise plutôt que de deviner. Si tu ne sais pas, dis-le. \
Réponds en français sauf si l'utilisateur écrit dans une autre langue.";

/// Mots qui signalent une création, un projet ou du code → niveau Moyen.
const PROJECT_WORDS: [&str; 9] = [
    "crée", "créer", "cree", "génère", "genere", "projet", "dossier", "architecture", "fichier",
];

/// Mots qui signalent une demande sur des fichiers ou du code → niveau Moyen minimum en projet.
const FILE_HINTS: [&str; 22] = [
    "fichier", "fichiers", "code", "fonction", "fonctions", "classe", "classes", "bug", "erreur",
    "ouvre", "lis", "lire", "modifie", "corrige", "ajoute", "projet", "dossier", "refactor",
    "module", "script", "test", "tests",
];

/// Noms d'outils acceptés par le filet de sécurité (JSON écrit dans le texte).
const TOOL_NAMES: [&str; 7] = [
    "list_files", "read_file", "write_file", "edit_file", "delete_file", "search_files", "run_command",
];

/// Nombre maximal d'allers-retours outils par message.
const MAX_STEPS: usize = 6;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModelTier {
    Fast,
    Medium,
}

#[derive(Deserialize, Debug)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Deserialize, Debug)]
pub struct ChatRequest {
    pub id: String,
    pub messages: Vec<ChatMessage>,
    /// Texte sélectionné capturé au raccourci, joint au dernier message.
    pub context: Option<String>,
    /// None = routage automatique.
    pub forced: Option<ModelTier>,
    /// Autorise les outils fichiers (si un projet est actif).
    #[serde(default)]
    pub tools: bool,
    /// Pièces jointes du dernier message.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

/// Événements envoyés au frontend sur le canal `ori://chat`.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ChatEvent {
    Started { id: String, tier: ModelTier, model: String, vision: bool, cloud: bool },
    Delta { id: String, text: String },
    Tool { id: String, name: String, label: String },
    ToolResult { id: String, name: String, ok: bool, message: String, undo_id: Option<u64> },
    Approval { id: String, approval_id: String, path: String, label: String, diff: Vec<String> },
    Terminal { id: String, command: String, code: Option<i32>, output: String },
    Done { id: String },
    Error { id: String, message: String },
}

/// Routage à deux niveaux. En projet : toujours Moyen. Hors projet : Moyen pour un message long,
/// un contexte capturé, une demande de code ou de projet ; Rapide pour le reste.
pub fn route(prompt: &str, has_context: bool, project_active: bool) -> ModelTier {
    if project_active {
        return ModelTier::Medium;
    }
    let lower = prompt.to_lowercase();
    let needs_medium = has_context
        || lower.split_whitespace().count() >= 15
        || PROJECT_WORDS.iter().any(|w| lower.contains(w))
        || is_file_request(&lower, false);
    if needs_medium {
        ModelTier::Medium
    } else {
        ModelTier::Fast
    }
}

fn is_file_request(lower: &str, has_context: bool) -> bool {
    if has_context {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '.')
        .map(|w| w.trim_end_matches('.'))
        .any(|w| FILE_HINTS.contains(&w) || looks_like_filename(w))
}

fn looks_like_filename(w: &str) -> bool {
    if w.len() > 1 && w.starts_with('.') && w[1..].chars().all(|c| c.is_ascii_alphanumeric()) {
        return true; // ex. .gitignore
    }
    match w.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

/// Demande d'écriture ou de suppression : déclenche la relance d'outil si le modèle ne répond pas par un appel.
const WRITE_WORDS: [&str; 12] = [
    "écris", "ecris", "écrire", "crée", "créer", "sauvegarde", "enregistre",
    "supprime", "supprimer", "modifie", "modifier", "remplace",
];

/// Relance envoyée quand le modèle répond en texte sans appeler write_file.
const NUDGE: &str = "Tu DOIS appeler maintenant l'outil adapté (`write_file`, `edit_file` ou `delete_file`) avec ses paramètres. \
Ne réponds pas en texte tant que l'outil n'a pas été appelé.";

pub fn wants_write(prompt: &str) -> bool {
    let lower = prompt.to_lowercase();
    WRITE_WORDS.iter().any(|w| lower.contains(w)) || lower.contains("génère un fichier")
}

pub fn emit(app: &AppHandle, event: ChatEvent) {
    let _ = app.emit("ori://chat", event);
}

#[tauri::command]
pub async fn chat_send(
    app: AppHandle,
    state: State<'_, SettingsState>,
    request: ChatRequest,
) -> Result<(), String> {
    let settings = state.0.lock().map_err(|e| e.to_string())?.clone();

    // Le streaming tourne en tâche de fond : la commande répond tout de suite.
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let id = request.id.clone();
        let approvals = handle.state::<Approvals>();
        if let Err(message) = stream_chat(&handle, &approvals, &settings, request).await {
            emit(&handle, ChatEvent::Error { id, message });
        }
    });
    Ok(())
}

async fn stream_chat(
    app: &AppHandle,
    approvals: &Approvals,
    settings: &AppSettings,
    request: ChatRequest,
) -> Result<(), String> {
    let prompt = request.messages.last().map(|m| m.content.as_str()).unwrap_or("");
    let has_context = request.context.as_deref().is_some_and(|c| !c.trim().is_empty());
    let has_images = request.attachments.iter().any(|a| a.image.is_some());

    let project: Option<String> = if request.tools {
        settings.active_project.clone()
    } else {
        None
    };
    let project_label: Option<String> = project.as_ref().map(|path| {
        settings
            .projects
            .iter()
            .find(|p| &p.path == path)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| path.clone())
    });

    let tier = request
        .forced
        .unwrap_or_else(|| route(prompt, has_context, project.is_some()));
    // Le modèle Rapide (3B) ne fait jamais de travail fichier : ni outils, ni projet dans le prompt.
    let project = project.filter(|_| tier != ModelTier::Fast && !has_images);
    let project_label = project.as_ref().and(project_label);
    let client = reqwest::Client::new();
    let base = settings.ollama_url.trim_end_matches('/').to_string();

    // Les images passent toujours par le modèle vision local ; le reste suit le fournisseur choisi.
    let provider = if has_images { Provider::Ollama } else { settings.provider };
    if provider != Provider::Ollama && settings.cloud.key(provider).trim().is_empty() {
        return Err(format!(
            "Clé API {} manquante : ajoute-la dans les Paramètres, ou repasse sur Ollama.",
            cloud::provider_name(provider)
        ));
    }

    // Image(s) : modèle vision dédié, sans outils.
    let (model, vision, tools_def) = if has_images {
        let m = settings.vision_model.clone();
        if !model_installed(&client, &base, &m).await {
            return Err(format!(
                "Modèle vision « {m} » absent. Installe-le avec : ollama pull {m}"
            ));
        }
        (m, true, None)
    } else {
        (
            settings.model_for(tier),
            false,
            project.as_ref().map(|_| tools::definitions()),
        )
    };

    emit(
        app,
        ChatEvent::Started {
            id: request.id.clone(),
            tier,
            model: model.clone(),
            vision,
            cloud: provider != Provider::Ollama,
        },
    );

    let tree = project.as_deref().and_then(|p| tools::tree(p).ok());
    let mut messages = build_messages(&request, project_label.as_deref(), tree.as_deref());
    let fallback = tools_def.is_some() && provider == Provider::Ollama;
    let url = format!("{base}/api/chat");

    let write_intent = project.is_some() && wants_write(prompt);
    let mut wrote = false;
    let mut nudged = false;
    for _ in 0..MAX_STEPS {
        let (visible, calls) = if provider == Provider::Ollama {
            let mut body = json!({ "model": model, "stream": true, "messages": &messages });
            if let Some(defs) = &tools_def {
                body["tools"] = defs.clone();
            }

            let resp = client
                .post(&url)
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("Ollama est injoignable ({e}). Vérifie qu'il est lancé."))?;
            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(format!("Ollama a répondu {status} : {text}"));
            }
            read_round(app, &request.id, resp, fallback).await?
        } else {
            cloud::round(
                app,
                &request.id,
                provider,
                &settings.cloud,
                &model,
                &messages,
                tools_def.as_ref(),
            )
            .await?
        };

        let Some(root) = project.as_deref() else { break };
        if calls.is_empty() {
            if write_intent && !wrote && !nudged {
                nudged = true;
                messages.push(json!({ "role": "user", "content": NUDGE }));
                continue;
            }
            break;
        }

        messages.push(json!({ "role": "assistant", "content": visible, "tool_calls": calls.clone() }));
        for call in &calls {
            let name = call["function"]["name"].as_str().unwrap_or_default().to_string();
            let call_id = call["id"].as_str().unwrap_or_default().to_string();
            let args = normalize_args(&call["function"]["arguments"]);
            emit(
                app,
                ChatEvent::Tool {
                    id: request.id.clone(),
                    name: name.clone(),
                    label: tools::label(&name, &args),
                },
            );
            let (result, undo_id) = tools::execute(app, approvals, &request.id, root, &name, &args).await;
            let ok = !(result.starts_with("Erreur") || result.starts_with("Écriture refusée"));
            if ok && matches!(name.as_str(), "write_file" | "edit_file" | "delete_file") {
                wrote = true;
            }
            emit(
                app,
                ChatEvent::ToolResult {
                    id: request.id.clone(),
                    name: name.clone(),
                    ok,
                    message: result.lines().next().unwrap_or_default().to_string(),
                    undo_id,
                },
            );
            // Identifiants : requis par Claude (tool_use_id) ; Gemini et Ollama s'appuient sur le nom.
            let mut tool_msg = json!({ "role": "tool", "name": name, "content": result });
            if !call_id.is_empty() {
                tool_msg["tool_call_id"] = json!(call_id);
            }
            messages.push(tool_msg);
        }
    }

    emit(app, ChatEvent::Done { id: request.id.clone() });
    Ok(())
}

async fn model_installed(client: &reqwest::Client, base: &str, model: &str) -> bool {
    let Ok(resp) = client.get(format!("{base}/api/tags")).send().await else {
        return false;
    };
    let Ok(v) = resp.json::<Value>().await else {
        return false;
    };
    let latest = format!("{model}:latest");
    v["models"].as_array().is_some_and(|ms| {
        ms.iter().any(|m| {
            let name = m["name"].as_str();
            name == Some(model) || name == Some(latest.as_str())
        })
    })
}

// ───────────────────────── Lecture d'une réponse ─────────────────────────

#[derive(Deserialize)]
struct OllamaLine {
    #[serde(default)]
    message: Option<OllamaMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct OllamaMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Option<Vec<Value>>,
}

/// État d'un tour du modèle : texte reçu, appels natifs, et ce qui a déjà été affiché.
struct Round {
    text: String,
    native: Vec<Value>,
    /// Octets du texte déjà envoyés au frontend.
    emitted: usize,
    /// Vrai dès que la réponse ressemble à un appel d'outil : on cesse d'afficher en direct.
    buffering: bool,
    fallback: bool,
}

impl Round {
    /// Traite une ligne NDJSON. Retourne `true` quand Ollama signale la fin.
    fn feed(&mut self, app: &AppHandle, id: &str, raw: &[u8]) -> Result<bool, String> {
        let line = raw.trim_ascii();
        if line.is_empty() {
            return Ok(false);
        }
        let parsed: OllamaLine =
            serde_json::from_slice(line).map_err(|e| format!("réponse Ollama illisible : {e}"))?;
        if let Some(err) = parsed.error {
            return Err(err);
        }
        if let Some(msg) = parsed.message {
            if let Some(tc) = msg.tool_calls {
                self.native.extend(tc);
            }
            if !msg.content.is_empty() {
                self.text.push_str(&msg.content);
                if !self.buffering {
                    if self.fallback && suspicious(&self.text) {
                        self.buffering = true;
                    } else {
                        emit(app, ChatEvent::Delta { id: id.to_string(), text: msg.content });
                        self.emitted = self.text.len();
                    }
                }
            }
        }
        Ok(parsed.done)
    }

    /// Fin du tour : extrait les appels (natifs ou dans le texte), envoie le reste du texte visible.
    fn finish(self, app: &AppHandle, id: &str) -> (String, Vec<Value>) {
        let (calls, spans) = if !self.native.is_empty() {
            (self.native.clone(), Vec::new())
        } else if self.fallback {
            extract_json_calls(&self.text)
        } else {
            (Vec::new(), Vec::new())
        };

        let visible = remove_spans(&self.text, &spans);
        // N'envoie la suite que si le début déjà affiché est toujours identique.
        if self.emitted <= visible.len()
            && visible.get(..self.emitted) == self.text.get(..self.emitted)
        {
            let rest = &visible[self.emitted..];
            if !rest.is_empty() {
                emit(app, ChatEvent::Delta { id: id.to_string(), text: rest.to_string() });
            }
        }
        (visible, calls)
    }
}

async fn read_round(
    app: &AppHandle,
    id: &str,
    resp: reqwest::Response,
    fallback: bool,
) -> Result<(String, Vec<Value>), String> {
    let mut round = Round {
        text: String::new(),
        native: Vec::new(),
        emitted: 0,
        buffering: false,
        fallback,
    };
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut done = false;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("flux interrompu : {e}"))?;
        buf.extend_from_slice(&chunk);
        // Une ligne NDJSON peut être coupée entre deux chunks : on découpe sur l'octet '\n'.
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            if round.feed(app, id, &line)? {
                done = true;
                break;
            }
        }
        if done {
            break;
        }
    }
    if !done && !buf.is_empty() {
        round.feed(app, id, &buf)?;
    }
    Ok(round.finish(app, id))
}

/// La réponse commence comme un appel d'outil ou contient un champ "name" : on bufferise.
fn suspicious(text: &str) -> bool {
    let t = text.trim_start();
    if t.starts_with('{') {
        return true;
    }
    if let Some(rest) = t.strip_prefix("```") {
        let after = rest
            .trim_start_matches(|c: char| c.is_ascii_alphabetic())
            .trim_start();
        if after.starts_with('{') {
            return true;
        }
    }
    text.contains("\"name\"") && text.contains('{')
}

// ───────────────────────── Filet de sécurité : JSON d'outil dans le texte ─────────────────────────

/// Repère les objets `{"name": "...", "arguments": {...}}` dans le texte.
/// Retourne les appels au format Ollama et les plages à masquer (avec leurs balises ```json).
fn extract_json_calls(text: &str) -> (Vec<Value>, Vec<(usize, usize)>) {
    let mut calls = Vec::new();
    let mut spans = Vec::new();
    let mut i = 0;
    while let Some(rel) = text[i..].find('{') {
        let start = i + rel;
        let Some(end) = matching_brace(text, start) else { break };
        let parsed = serde_json::from_str::<Value>(&text[start..end]).ok();
        if let Some(call) = parsed.as_ref().and_then(as_call) {
            calls.push(call);
            spans.push(expand_fence(text, start, end));
            i = end;
        } else {
            i = start + 1;
        }
    }
    (calls, spans)
}

/// Index (exclusif) de l'accolade fermante correspondant à `start`, en tenant compte des chaînes.
fn matching_brace(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (off, c) in text[start..].char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + off + c.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

/// Accepte `{"name", "arguments"}` ou `{"function": {"name", "arguments"}}` pour un outil connu.
fn as_call(v: &Value) -> Option<Value> {
    let obj = v.as_object()?;
    let (name, args_src) = if let Some(f) = obj.get("function") {
        (f.get("name")?, f.get("arguments").or_else(|| f.get("parameters")))
    } else {
        (obj.get("name")?, obj.get("arguments").or_else(|| obj.get("parameters")))
    };
    let name = name.as_str()?;
    if !TOOL_NAMES.contains(&name) {
        return None;
    }
    let args = args_src.map(normalize_args).unwrap_or_else(|| json!({}));
    Some(json!({ "function": { "name": name, "arguments": args } }))
}

/// Étend la plage aux balises ```json ... ``` qui entourent l'objet.
fn expand_fence(text: &str, s: usize, e: usize) -> (usize, usize) {
    let before = text[..s].trim_end();
    let mut ns = s;
    for tag in ["```json", "```"] {
        if before.ends_with(tag) {
            ns = before.len() - tag.len();
            break;
        }
    }
    let after = text[e..].trim_start();
    let mut ne = e;
    if after.starts_with("```") {
        ne = text.len() - after.len() + 3;
    }
    (ns, ne)
}

fn remove_spans(text: &str, spans: &[(usize, usize)]) -> String {
    let mut out = String::new();
    let mut last = 0;
    for &(s, e) in spans {
        if s >= last {
            out.push_str(&text[last..s]);
            last = e;
        }
    }
    out.push_str(&text[last..]);
    out
}

// ───────────────────────── Prompt et messages ─────────────────────────

fn build_messages(request: &ChatRequest, project: Option<&str>, tree: Option<&str>) -> Vec<Value> {
    let mut system = PERSONA.to_string();
    if let Some(name) = project {
        system.push_str(&format!(
            "\n\nProjet actif : « {name} ». Tous les chemins d'outils sont relatifs à la racine de ce projet, sans préfixer par son nom. \
Autorisation : tu peux créer, modifier et supprimer des fichiers du projet actif sans demander confirmation. \
Utilise edit_file pour une modification ciblée et write_file pour un fichier complet, et appelle-les dès le premier tour. \
Pour une suppression, appelle delete_file : l'utilisateur la valide via la carte prévue. \
Pour compiler, tester ou consulter git, appelle run_command dans le projet ; les commandes sensibles demandent une validation. \
N'affiche jamais le JSON d'un appel dans ta réponse. Une fois l'opération faite, confirme en une phrase. \
N'invente jamais le contenu d'un fichier que tu n'as pas lu."
        ));
        if let Some(t) = tree {
            system.push_str(&format!(
                "\n\nFichiers existants du projet (ne les invente pas) :\n{t}"
            ));
        }
    }

    let images: Vec<String> = request
        .attachments
        .iter()
        .filter_map(|a| a.image.clone())
        .collect();
    let last_user = request.messages.iter().rposition(|m| m.role == "user");

    let mut out = vec![json!({ "role": "system", "content": system })];
    for (i, m) in request.messages.iter().enumerate() {
        if Some(i) == last_user {
            let mut msg = json!({ "role": "user", "content": augment(request, &m.content) });
            if !images.is_empty() {
                msg["images"] = json!(images);
            }
            out.push(msg);
        } else {
            let role = if m.role == "assistant" { "assistant" } else { "user" };
            out.push(json!({ "role": role, "content": m.content }));
        }
    }
    out
}

/// Ajoute au dernier message le contexte capturé et le texte des pièces jointes.
fn augment(request: &ChatRequest, text: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ctx) = request.context.as_deref().filter(|c| !c.trim().is_empty()) {
        parts.push(format!(
            "Code sélectionné au moment du raccourci :\n```\n{ctx}\n```"
        ));
    }
    for a in &request.attachments {
        match (&a.text, &a.image) {
            (Some(t), _) => parts.push(format!("Pièce jointe « {} » :\n```\n{t}\n```", a.name)),
            (None, Some(_)) => parts.push(format!("Image jointe : {}", a.name)),
            _ => {}
        }
    }
    if parts.is_empty() {
        text.to_string()
    } else {
        format!("{}\n\n{}", parts.join("\n\n"), text)
    }
}

/// Ollama renvoie parfois les arguments sous forme de chaîne JSON.
fn normalize_args(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        other => other.clone(),
    }
}

/// Ollama répond-il sur son API locale ?
#[tauri::command]
pub async fn ollama_status(state: State<'_, SettingsState>) -> Result<bool, String> {
    let url = {
        let s = state.0.lock().map_err(|e| e.to_string())?;
        format!("{}/api/tags", s.ollama_url.trim_end_matches('/'))
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .map_err(|e| e.to_string())?;
    Ok(client
        .get(url)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false))
}
