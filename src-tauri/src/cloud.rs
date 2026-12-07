//! Fournisseurs cloud (Claude, Gemini) : un tour de conversation en streaming, avec appels d'outils.
//! Les messages arrivent au format Ollama (rôles system/user/assistant/tool) et sont convertis ici.

use crate::ollama::{emit, ChatEvent};
use crate::settings::{CloudSettings, Provider, SettingsState};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, State};

const CLAUDE_URL: &str = "https://api.anthropic.com/v1";
const CLAUDE_VERSION: &str = "2023-06-01";
const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
const MAX_TOKENS: u32 = 4096;

pub fn provider_name(p: Provider) -> &'static str {
    match p {
        Provider::Ollama => "Ollama",
        Provider::Gemini => "Gemini",
        Provider::Claude => "Claude",
    }
}

/// Texte et appels d'outils assemblés pendant un tour de conversation.
#[derive(Default)]
struct Acc {
    text: String,
    /// Blocs `tool_use` de Claude en cours : (index du bloc, id, nom, arguments JSON partiels).
    blocks: Vec<(usize, String, String, String)>,
    /// Appels complets (Gemini les envoie d'un bloc).
    calls: Vec<Value>,
}

/// Un tour complet : le texte est émis en direct, les appels sont retournés au format Ollama
/// (`{"id", "function": {"name", "arguments"}}`) pour que la boucle d'outils reste commune.
pub async fn round(
    app: &AppHandle,
    id: &str,
    provider: Provider,
    cloud: &CloudSettings,
    model: &str,
    messages: &[Value],
    tools: Option<&Value>,
) -> Result<(String, Vec<Value>), String> {
    let client = reqwest::Client::new();
    let mut acc = Acc::default();
    match provider {
        Provider::Claude => {
            let (system, turns) = claude_turns(messages);
            let mut body = json!({
                "model": model,
                "max_tokens": MAX_TOKENS,
                "stream": true,
                "system": system,
                "messages": turns,
            });
            if let Some(t) = tools {
                body["tools"] = claude_tools(t);
            }
            let resp = client
                .post(format!("{CLAUDE_URL}/messages"))
                .header("x-api-key", cloud.claude_key.trim())
                .header("anthropic-version", CLAUDE_VERSION)
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("Claude est injoignable ({e})."))?;
            let resp = check(resp, "Claude").await?;
            pump(app, id, resp, &mut acc, claude_event).await?;
            let calls: Vec<Value> = acc
                .blocks
                .iter()
                .map(|(_, call_id, name, raw)| {
                    let args = if raw.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(raw).unwrap_or_else(|_| json!({}))
                    };
                    json!({ "id": call_id, "function": { "name": name, "arguments": args } })
                })
                .collect();
            Ok((acc.text, calls))
        }
        Provider::Gemini => {
            let (system, contents) = gemini_contents(messages);
            let mut body = json!({ "contents": contents });
            if !system.is_empty() {
                body["systemInstruction"] = json!({ "parts": [{ "text": system }] });
            }
            if let Some(t) = tools {
                body["tools"] = gemini_tools(t);
            }
            let resp = client
                .post(format!("{GEMINI_URL}/models/{model}:streamGenerateContent?alt=sse"))
                .header("x-goog-api-key", cloud.gemini_key.trim())
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("Gemini est injoignable ({e})."))?;
            let resp = check(resp, "Gemini").await?;
            pump(app, id, resp, &mut acc, gemini_event).await?;
            Ok((acc.text, acc.calls))
        }
        Provider::Ollama => Err("ce chemin ne sert qu'aux fournisseurs cloud".into()),
    }
}

/// Vérifie le statut HTTP et renvoie un message court avec le corps de la réponse.
async fn check(resp: reqwest::Response, name: &str) -> Result<reqwest::Response, String> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let short: String = text.chars().take(300).collect();
    Err(format!("{name} a répondu {status} : {short}"))
}

/// Lit le flux SSE ligne par ligne et transmet chaque événement JSON au gestionnaire.
async fn pump<F>(app: &AppHandle, id: &str, resp: reqwest::Response, acc: &mut Acc, mut handle: F) -> Result<(), String>
where
    F: FnMut(&AppHandle, &str, &Value, &mut Acc) -> Result<bool, String>,
{
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut done = false;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("flux interrompu : {e}"))?;
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            if let Some(v) = sse_json(&line)? {
                if handle(app, id, &v, acc)? {
                    done = true;
                    break;
                }
            }
        }
        if done {
            break;
        }
    }
    if !done && !buf.is_empty() {
        if let Some(v) = sse_json(&buf)? {
            handle(app, id, &v, acc)?;
        }
    }
    Ok(())
}

/// Extrait le JSON d'une ligne `data: ...` ; les autres lignes SSE sont ignorées.
fn sse_json(line: &[u8]) -> Result<Option<Value>, String> {
    let line = line.trim_ascii();
    let Some(data) = line.strip_prefix(b"data:") else {
        return Ok(None);
    };
    let data = data.trim_ascii();
    if data.is_empty() || data == &b"[DONE]"[..] {
        return Ok(None);
    }
    serde_json::from_slice(data)
        .map(Some)
        .map_err(|e| format!("réponse illisible : {e}"))
}

// ───────────────────────── Claude (Messages API) ─────────────────────────

/// Retourne true quand le flux est terminé.
fn claude_event(app: &AppHandle, id: &str, v: &Value, acc: &mut Acc) -> Result<bool, String> {
    match v["type"].as_str().unwrap_or("") {
        "error" => Err(v["error"]["message"].as_str().unwrap_or("erreur Claude").to_string()),
        "content_block_start" => {
            let block = &v["content_block"];
            if block["type"].as_str() == Some("tool_use") {
                let index = v["index"].as_u64().unwrap_or(0) as usize;
                acc.blocks.push((
                    index,
                    block["id"].as_str().unwrap_or_default().to_string(),
                    block["name"].as_str().unwrap_or_default().to_string(),
                    String::new(),
                ));
            }
            Ok(false)
        }
        "content_block_delta" => {
            let delta = &v["delta"];
            match delta["type"].as_str() {
                Some("text_delta") => {
                    let t = delta["text"].as_str().unwrap_or_default();
                    if !t.is_empty() {
                        acc.text.push_str(t);
                        emit(app, ChatEvent::Delta { id: id.to_string(), text: t.to_string() });
                    }
                }
                Some("input_json_delta") => {
                    let index = v["index"].as_u64().unwrap_or(0) as usize;
                    let part = delta["partial_json"].as_str().unwrap_or_default();
                    if let Some(slot) = acc.blocks.iter_mut().rev().find(|b| b.0 == index) {
                        slot.3.push_str(part);
                    }
                }
                _ => {}
            }
            Ok(false)
        }
        "message_stop" => Ok(true),
        _ => Ok(false),
    }
}

/// Messages Ollama → (system, tours Claude). Chaque tour est une liste de blocs ;
/// les résultats d'outils consécutifs sont regroupés dans un seul tour `user`.
fn claude_turns(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system: Vec<String> = Vec::new();
    let mut turns: Vec<Value> = Vec::new();
    for m in messages {
        let content = m["content"].as_str().unwrap_or_default();
        match m["role"].as_str().unwrap_or("user") {
            "system" => system.push(content.to_string()),
            "user" if !content.trim().is_empty() => {
                push_turn(&mut turns, "user", json!({ "type": "text", "text": content }));
            }
            "assistant" => {
                if !content.trim().is_empty() {
                    push_turn(&mut turns, "assistant", json!({ "type": "text", "text": content }));
                }
                for call in m["tool_calls"].as_array().into_iter().flatten() {
                    let block = json!({
                        "type": "tool_use",
                        "id": call["id"].as_str().unwrap_or_default(),
                        "name": call["function"]["name"].as_str().unwrap_or_default(),
                        "input": call["function"]["arguments"].clone(),
                    });
                    push_turn(&mut turns, "assistant", block);
                }
            }
            "tool" => {
                let block = json!({
                    "type": "tool_result",
                    "tool_use_id": m["tool_call_id"].as_str().unwrap_or_default(),
                    "content": content,
                });
                push_turn(&mut turns, "user", block);
            }
            _ => {}
        }
    }
    (system.join("\n\n"), turns)
}

fn push_turn(turns: &mut Vec<Value>, role: &str, block: Value) {
    if let Some(last) = turns.last_mut() {
        if last["role"].as_str() == Some(role) {
            if let Some(blocks) = last["content"].as_array_mut() {
                blocks.push(block);
                return;
            }
        }
    }
    turns.push(json!({ "role": role, "content": [block] }));
}

/// Définitions Ollama → outils Claude (`input_schema`).
fn claude_tools(defs: &Value) -> Value {
    let list: Vec<Value> = defs
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            json!({
                "name": d["function"]["name"],
                "description": d["function"]["description"],
                "input_schema": d["function"]["parameters"],
            })
        })
        .collect();
    Value::Array(list)
}

// ───────────────────────── Gemini (generateContent) ─────────────────────────

fn gemini_event(app: &AppHandle, id: &str, v: &Value, acc: &mut Acc) -> Result<bool, String> {
    if let Some(msg) = v["error"]["message"].as_str() {
        return Err(msg.to_string());
    }
    for part in v["candidates"][0]["content"]["parts"].as_array().into_iter().flatten() {
        if let Some(t) = part["text"].as_str() {
            if !t.is_empty() {
                acc.text.push_str(t);
                emit(app, ChatEvent::Delta { id: id.to_string(), text: t.to_string() });
            }
        }
        if let Some(fc) = part.get("functionCall") {
            let name = fc["name"].as_str().unwrap_or_default();
            let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
            let call_id = format!("gemini-{}-{}", name, acc.calls.len());
            acc.calls.push(json!({ "id": call_id, "function": { "name": name, "arguments": args } }));
        }
    }
    Ok(false)
}

/// Messages Ollama → (system, contenus Gemini). Les résultats d'outils sont des parts `functionResponse`.
fn gemini_contents(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system: Vec<String> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    for m in messages {
        let content = m["content"].as_str().unwrap_or_default();
        match m["role"].as_str().unwrap_or("user") {
            "system" => system.push(content.to_string()),
            "user" if !content.trim().is_empty() => {
                push_part(&mut contents, "user", json!({ "text": content }));
            }
            "assistant" => {
                if !content.trim().is_empty() {
                    push_part(&mut contents, "model", json!({ "text": content }));
                }
                for call in m["tool_calls"].as_array().into_iter().flatten() {
                    let part = json!({ "functionCall": {
                        "name": call["function"]["name"],
                        "args": call["function"]["arguments"],
                    }});
                    push_part(&mut contents, "model", part);
                }
            }
            "tool" => {
                let part = json!({ "functionResponse": {
                    "name": m["name"].as_str().unwrap_or_default(),
                    "response": { "result": content },
                }});
                push_part(&mut contents, "user", part);
            }
            _ => {}
        }
    }
    (system.join("\n\n"), contents)
}

fn push_part(contents: &mut Vec<Value>, role: &str, part: Value) {
    if let Some(last) = contents.last_mut() {
        if last["role"].as_str() == Some(role) {
            if let Some(parts) = last["parts"].as_array_mut() {
                parts.push(part);
                return;
            }
        }
    }
    contents.push(json!({ "role": role, "parts": [part] }));
}

/// Définitions Ollama → une seule liste `functionDeclarations` pour Gemini.
fn gemini_tools(defs: &Value) -> Value {
    let decls: Vec<Value> = defs
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            json!({
                "name": d["function"]["name"],
                "description": d["function"]["description"],
                "parameters": d["function"]["parameters"],
            })
        })
        .collect();
    json!([{ "functionDeclarations": decls }])
}

// ───────────────────────── Test de connexion ─────────────────────────

/// Vérifie qu'un fournisseur répond avec les réglages enregistrés.
#[tauri::command]
pub async fn test_provider(provider: Provider, state: State<'_, SettingsState>) -> Result<String, String> {
    let (ollama_url, cloud) = {
        let s = state.0.lock().map_err(|e| e.to_string())?;
        (s.ollama_url.trim_end_matches('/').to_string(), s.cloud.clone())
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let name = provider_name(provider);
    let request = match provider {
        Provider::Ollama => client.get(format!("{ollama_url}/api/tags")),
        Provider::Claude => {
            let key = cloud.claude_key.trim();
            if key.is_empty() {
                return Err("clé API Claude manquante".into());
            }
            client
                .get(format!("{CLAUDE_URL}/models"))
                .header("x-api-key", key)
                .header("anthropic-version", CLAUDE_VERSION)
        }
        Provider::Gemini => {
            let key = cloud.gemini_key.trim();
            if key.is_empty() {
                return Err("clé API Gemini manquante".into());
            }
            client.get(format!("{GEMINI_URL}/models")).header("x-goog-api-key", key)
        }
    };
    let resp = request
        .send()
        .await
        .map_err(|e| format!("connexion impossible ({e})"))?;
    if resp.status().is_success() {
        Ok(format!("{name} répond correctement."))
    } else {
        Err(format!("{name} a répondu {}", resp.status()))
    }
}
