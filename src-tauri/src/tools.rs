//! Outils fichiers du projet actif, sandboxés. Les écritures passent par une validation utilisateur.

use crate::ollama::{emit, ChatEvent};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, State};
use tokio::sync::oneshot;

const IGNORED: [&str; 4] = [".git", "node_modules", "target", "dist"];
const MAX_READ: u64 = 200_000;
const MAX_WRITE: usize = 300_000;
const MAX_LIST: usize = 400;
const MAX_HITS: usize = 100;
const MAX_DIFF_LINES: usize = 150;
const APPROVAL_TIMEOUT_SECS: u64 = 300;

static SEQ: AtomicU64 = AtomicU64::new(1);

/// Demandes de validation en attente, indexées par identifiant.
#[derive(Default)]
pub struct Approvals(pub Mutex<HashMap<String, oneshot::Sender<bool>>>);

/// Définitions d'outils au format Ollama (tool calling).
pub fn definitions() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "list_files",
                "description": "Liste les fichiers et dossiers du projet actif. Sous-dossier optionnel.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "subpath": { "type": "string", "description": "Sous-dossier relatif, vide pour la racine" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Lit le contenu d'un fichier texte du projet.",
                "parameters": {
                    "type": "object",
                    "properties": { "path": { "type": "string", "description": "Chemin relatif au projet" } },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Crée ou remplace un fichier texte du projet. L'utilisateur doit valider l'écriture.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Chemin relatif au projet" },
                        "content": { "type": "string", "description": "Contenu complet du fichier" }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_files",
                "description": "Cherche une chaîne (insensible à la casse) dans les fichiers du projet.",
                "parameters": {
                    "type": "object",
                    "properties": { "query": { "type": "string" } },
                    "required": ["query"]
                }
            }
        }
    ])
}

/// Exécute un outil. Les erreurs sont renvoyées au modèle comme résultat, pas comme panne.
pub async fn execute(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    root: &str,
    name: &str,
    args: &Value,
) -> String {
    match run(app, approvals, chat_id, root, name, args).await {
        Ok(out) => out,
        Err(e) => format!("Erreur : {e}"),
    }
}

async fn run(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    root: &str,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let sb = Sandbox::open(root)?;
    match name {
        "list_files" => sb.list(arg(args, "subpath").unwrap_or("")),
        "read_file" => sb.read(arg(args, "path")?),
        "search_files" => sb.search(arg(args, "query")?),
        "write_file" => {
            write_file_tool(app, approvals, chat_id, &sb, arg(args, "path")?, arg(args, "content")?)
                .await
        }
        other => Err(format!("outil inconnu : {other}")),
    }
}

fn arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("paramètre « {key} » manquant"))
}

// ───────────────────────── Sandbox ─────────────────────────

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn open(root: &str) -> Result<Self, String> {
        let root = PathBuf::from(root)
            .canonicalize()
            .map_err(|e| format!("projet introuvable : {e}"))?;
        if !root.is_dir() {
            return Err("le projet n'est pas un dossier".into());
        }
        Ok(Self { root })
    }

    /// Relatif → absolu, en refusant chemins absolus, `..` et `.git`.
    fn relative(&self, rel: &str) -> Result<PathBuf, String> {
        let mut out = self.root.clone();
        for c in Path::new(rel).components() {
            match c {
                Component::Normal(s) => {
                    if s.to_string_lossy() == ".git" {
                        return Err("accès à .git interdit".into());
                    }
                    out.push(s);
                }
                Component::CurDir => {}
                _ => return Err("chemin interdit (absolu ou contenant ..)".into()),
            }
        }
        Ok(out)
    }

    /// Fichier existant : après résolution des liens symboliques, il doit rester dans la racine.
    fn existing(&self, rel: &str) -> Result<PathBuf, String> {
        let p = self
            .relative(rel)?
            .canonicalize()
            .map_err(|_| format!("introuvable : {rel}"))?;
        if !p.starts_with(&self.root) {
            return Err("chemin hors du projet".into());
        }
        Ok(p)
    }

    /// Cible d'écriture : vérifie le dossier ancêtre existant le plus proche. Ne crée rien.
    fn writable(&self, rel: &str) -> Result<PathBuf, String> {
        let p = self.relative(rel)?;
        if p.exists() {
            return self.existing(rel);
        }
        let mut anc = p.parent().ok_or("chemin invalide")?.to_path_buf();
        while !anc.exists() {
            anc = anc.parent().ok_or("chemin invalide")?.to_path_buf();
        }
        let anc = anc.canonicalize().map_err(|e| e.to_string())?;
        if !anc.starts_with(&self.root) {
            return Err("chemin hors du projet".into());
        }
        Ok(p)
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Parcours récursif (sans suivre les liens symboliques), dossiers ignorés exclus.
    fn entries(
        &self,
        dir: &Path,
        depth: usize,
        max_depth: usize,
        out: &mut Vec<(PathBuf, bool)>,
        limit: usize,
    ) {
        if depth > max_depth {
            return;
        }
        let Ok(read) = fs::read_dir(dir) else { return };
        let mut items: Vec<_> = read.flatten().collect();
        items.sort_by_key(|e| e.path());
        for e in items {
            if out.len() >= limit {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if IGNORED.contains(&name.as_str()) {
                continue;
            }
            let ft = e.file_type();
            let is_dir = ft.as_ref().map(|t| t.is_dir()).unwrap_or(false);
            let is_file = ft.as_ref().map(|t| t.is_file()).unwrap_or(false);
            let path = e.path();
            if is_dir {
                out.push((path.clone(), true));
                self.entries(&path, depth + 1, max_depth, out, limit);
            } else if is_file {
                out.push((path, false));
            }
        }
    }

    fn list(&self, sub: &str) -> Result<String, String> {
        let base = if sub.trim().is_empty() {
            self.root.clone()
        } else {
            self.existing(sub)?
        };
        if !base.is_dir() {
            return Err("ce n'est pas un dossier".into());
        }
        let mut items = Vec::new();
        self.entries(&base, 0, 4, &mut items, MAX_LIST);
        if items.is_empty() {
            return Ok("(dossier vide)".into());
        }
        let mut lines: Vec<String> = items
            .iter()
            .map(|(p, is_dir)| {
                let r = self.rel(p);
                if *is_dir { format!("{r}/") } else { r }
            })
            .collect();
        if lines.len() >= MAX_LIST {
            lines.push("… (liste tronquée)".into());
        }
        Ok(lines.join("\n"))
    }

    fn read(&self, rel: &str) -> Result<String, String> {
        let p = self.existing(rel)?;
        if !p.is_file() {
            return Err("ce n'est pas un fichier".into());
        }
        let len = fs::metadata(&p).map_err(|e| e.to_string())?.len();
        if len > MAX_READ {
            return Err(format!("fichier trop gros ({len} o, limite 200 Ko)"));
        }
        fs::read_to_string(&p).map_err(|_| "fichier non texte (UTF-8 requis)".to_string())
    }

    fn search(&self, query: &str) -> Result<String, String> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Err("requête vide".into());
        }
        let mut files = Vec::new();
        self.entries(&self.root, 0, 10, &mut files, 5000);

        let mut hits: Vec<String> = Vec::new();
        for (path, is_dir) in files {
            if is_dir {
                continue;
            }
            if fs::metadata(&path).map(|m| m.len()).unwrap_or(u64::MAX) > 1_000_000 {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else { continue };
            for (i, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&q) {
                    let shown: String = line.trim().chars().take(160).collect();
                    hits.push(format!("{}:{}: {}", self.rel(&path), i + 1, shown));
                    if hits.len() >= MAX_HITS {
                        return Ok(hits.join("\n"));
                    }
                }
            }
        }
        Ok(if hits.is_empty() { "Aucun résultat".into() } else { hits.join("\n") })
    }
}

// ───────────────────────── Écriture validée ─────────────────────────

async fn write_file_tool(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    sb: &Sandbox,
    rel: &str,
    content: &str,
) -> Result<String, String> {
    if content.len() > MAX_WRITE {
        return Err("contenu trop long (limite 300 Ko)".into());
    }
    let target = sb.writable(rel)?;
    let is_new = !target.exists();
    let old = if is_new {
        String::new()
    } else {
        fs::read_to_string(&target).map_err(|_| "ancien fichier non texte".to_string())?
    };

    let mut diff = line_diff(&old, content);
    if diff.len() > MAX_DIFF_LINES {
        let extra = diff.len() - MAX_DIFF_LINES;
        diff.truncate(MAX_DIFF_LINES);
        diff.push(format!("… {extra} lignes de plus"));
    }

    // Rien n'est écrit (ni dossier créé) avant l'accord de l'utilisateur.
    if !request_approval(app, approvals, chat_id, rel, is_new, diff).await {
        return Ok("Écriture refusée par l'utilisateur.".to_string());
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target, content).map_err(|e| e.to_string())?;
    Ok(format!("Fichier écrit : {rel} ({} lignes)", content.lines().count()))
}

/// Diff compact : seules les lignes ajoutées (+) et supprimées (-) sont listées.
fn line_diff(old: &str, new: &str) -> Vec<String> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > 1_000_000 {
        return vec![format!("(fichier trop gros pour un diff : {n} → {m} lignes)")];
    }

    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }

    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(format!("- {}", a[i]));
            i += 1;
        } else {
            out.push(format!("+ {}", b[j]));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| format!("- {l}")));
    out.extend(b[j..].iter().map(|l| format!("+ {l}")));
    out
}

async fn request_approval(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    path: &str,
    is_new: bool,
    diff: Vec<String>,
) -> bool {
    let approval_id = format!("ap-{}", SEQ.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = oneshot::channel();
    approvals.0.lock().unwrap().insert(approval_id.clone(), tx);

    emit(
        app,
        ChatEvent::Approval {
            id: chat_id.to_string(),
            approval_id: approval_id.clone(),
            path: path.to_string(),
            is_new,
            diff,
        },
    );

    let answer = tokio::time::timeout(Duration::from_secs(APPROVAL_TIMEOUT_SECS), rx).await;
    approvals.0.lock().unwrap().remove(&approval_id);
    matches!(answer, Ok(Ok(true)))
}

/// Appelée par le frontend quand l'utilisateur clique « Autoriser » ou « Refuser ».
#[tauri::command]
pub fn resolve_approval(approvals: State<Approvals>, approval_id: String, approved: bool) {
    if let Some(tx) = approvals.0.lock().unwrap().remove(&approval_id) {
        let _ = tx.send(approved);
    }
}

/// Arborescence du projet (fichiers cachés inclus) pour le prompt système.
pub fn tree(root: &str) -> Result<String, String> {
    Sandbox::open(root)?.list("")
}

/// Libellé court affiché dans le chat pendant un appel d'outil.
pub fn label(name: &str, args: &Value) -> String {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "list_files" => {
            let p = s("subpath");
            if p.trim().is_empty() { "Listing du projet…".into() } else { format!("Listing de {p}…") }
        }
        "read_file" => format!("Lecture de {}…", s("path")),
        "write_file" => format!("Écriture de {}…", s("path")),
        "search_files" => format!("Recherche de « {} »…", s("query")),
        other => other.to_string(),
    }
}
