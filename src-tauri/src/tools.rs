//! Outils fichiers du projet actif, sandboxés. Les écritures passent par une validation utilisateur.

use crate::ollama::{emit, ChatEvent};
use crate::settings::SettingsState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::sync::oneshot;

const IGNORED: [&str; 4] = [".git", "node_modules", "target", "dist"];
const MAX_READ: u64 = 200_000;
const MAX_WRITE: usize = 300_000;
const MAX_LIST: usize = 400;
const MAX_HITS: usize = 100;
const MAX_DIFF_LINES: usize = 150;
const APPROVAL_TIMEOUT_SECS: u64 = 300;
const COMMAND_TIMEOUT_SECS: u64 = 60;
const MAX_OUTPUT: usize = 6000;

/// Commandes lancées sans validation (en plus de `git status|diff|log|show`).
const DIRECT_COMMANDS: [&str; 17] = [
    "cargo", "npm", "npx", "node", "java", "javac", "python", "python3", "py", "tsc", "rustc",
    "ls", "dir", "pwd", "echo", "cat", "type",
];
const GIT_READ: [&str; 4] = ["status", "diff", "log", "show"];
/// Commandes qui suppriment ou détruisent : toujours validées.
const DESTRUCTIVE: [&str; 10] = ["rm", "del", "erase", "rmdir", "rd", "remove-item", "format", "mkfs", "dd", "shred"];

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
                "description": "Crée ou remplace un fichier texte du projet, directement.",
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
        },
        {
            "type": "function",
            "function": {
                "name": "edit_file",
                "description": "Remplace un passage précis d'un fichier existant du projet, directement. old_text doit être copié exactement et n'apparaître qu'une fois.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Chemin relatif au projet" },
                        "old_text": { "type": "string", "description": "Passage exact à remplacer" },
                        "new_text": { "type": "string", "description": "Nouveau texte" }
                    },
                    "required": ["path", "old_text", "new_text"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Lance une commande dans le dossier du projet actif (ex. cargo build, npm test, git status) et renvoie sa sortie. Les commandes sensibles demandent la validation de l'utilisateur.",
                "parameters": {
                    "type": "object",
                    "properties": { "command": { "type": "string", "description": "Commande complète, sans cd" } },
                    "required": ["command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "delete_file",
                "description": "Supprime un fichier du projet. L'utilisateur valide la suppression.",
                "parameters": {
                    "type": "object",
                    "properties": { "path": { "type": "string", "description": "Chemin relatif au projet" } },
                    "required": ["path"]
                }
            }
        }
    ])
}

/// Exécute un outil. Retourne le texte pour le modèle et, si une modification a eu lieu,
/// l'identifiant pour l'annuler.
pub async fn execute(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    root: &str,
    name: &str,
    args: &Value,
) -> (String, Option<u64>) {
    match run(app, approvals, chat_id, root, name, args).await {
        Ok(out) => out,
        Err(e) => (format!("Erreur : {e}"), None),
    }
}

async fn run(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    root: &str,
    name: &str,
    args: &Value,
) -> Result<(String, Option<u64>), String> {
    let sb = Sandbox::open(root)?;
    let plain = |r: Result<String, String>| -> Result<(String, Option<u64>), String> { r.map(|s| (s, None)) };
    match name {
        "list_files" => plain(sb.list(arg(args, "subpath").unwrap_or(""))),
        "read_file" => plain(sb.read(arg(args, "path")?)),
        "search_files" => plain(sb.search(arg(args, "query")?)),
        "write_file" => write_file_tool(&sb, arg(args, "path")?, arg(args, "content")?),
        "edit_file" => edit_file_tool(&sb, arg(args, "path")?, arg(args, "old_text")?, arg(args, "new_text")?),
        "delete_file" => delete_file_tool(app, approvals, chat_id, &sb, arg(args, "path")?).await,
        "run_command" => run_command_tool(app, approvals, chat_id, &sb, arg(args, "command")?).await,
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
        let root_name = self.root.file_name().map(|n| n.to_os_string());
        let parts: Vec<Component> = Path::new(rel).components().collect();
        // « testIA/Fichier.java » dans le projet « testIA » : le préfixe redondant est retiré.
        let strip_first = match (parts.first(), parts.len()) {
            (Some(Component::Normal(first)), n) if n > 1 => root_name.as_deref() == Some(*first),
            _ => false,
        };
        for (i, c) in parts.into_iter().enumerate() {
            if strip_first && i == 0 {
                continue;
            }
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

// ───────────────────────── Modifications et annulation ─────────────────────────

/// Une modification sur disque, avec le contenu précédent (None = fichier créé) pour l'annuler.
struct Change {
    id: u64,
    path: PathBuf,
    previous: Option<String>,
}

static CHANGES: Mutex<Vec<Change>> = Mutex::new(Vec::new());
static CHANGE_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_CHANGES: usize = 50;

fn remember(path: PathBuf, previous: Option<String>) -> u64 {
    let id = CHANGE_SEQ.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut list) = CHANGES.lock() {
        list.push(Change { id, path, previous });
        if list.len() > MAX_CHANGES {
            list.remove(0);
        }
    }
    id
}

/// Chemin affiché sans le préfixe `\\?\` de Windows.
fn display_path(p: &Path) -> String {
    p.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}

/// Annule une modification récente : restaure le contenu précédent, ou supprime le fichier créé.
#[tauri::command]
pub fn undo_change(id: u64) -> Result<String, String> {
    let mut list = CHANGES.lock().map_err(|e| e.to_string())?;
    let pos = list
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| "annulation indisponible".to_string())?;
    let change = list.remove(pos);
    match change.previous {
        Some(text) => fs::write(&change.path, text).map_err(|e| e.to_string())?,
        None => fs::remove_file(&change.path).map_err(|e| e.to_string())?,
    }
    Ok(format!("Annulé : {}", display_path(&change.path)))
}

/// Écriture directe : pas de validation, annulable.
fn write_file_tool(sb: &Sandbox, rel: &str, content: &str) -> Result<(String, Option<u64>), String> {
    if content.len() > MAX_WRITE {
        return Err("contenu trop long (limite 300 Ko)".into());
    }
    let target = sb.writable(rel)?;
    let previous = if target.exists() {
        Some(fs::read_to_string(&target).map_err(|_| "ancien fichier non texte".to_string())?)
    } else {
        None
    };
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target, content).map_err(|e| e.to_string())?;
    let id = remember(target.clone(), previous);
    Ok((
        format!("Fichier écrit : {} ({} lignes)", display_path(&target), content.lines().count()),
        Some(id),
    ))
}

/// Modification ciblée : le passage doit exister une seule fois. Pas de validation, annulable.
fn edit_file_tool(sb: &Sandbox, rel: &str, old: &str, new: &str) -> Result<(String, Option<u64>), String> {
    if old.is_empty() {
        return Err("old_text ne peut pas être vide".into());
    }
    let target = sb.existing(rel)?;
    if !target.is_file() {
        return Err("ce n'est pas un fichier".into());
    }
    let text = fs::read_to_string(&target).map_err(|_| "fichier non texte (UTF-8 requis)".to_string())?;
    match text.matches(old).count() {
        0 => return Err("old_text introuvable : recopie le passage exactement".into()),
        1 => {}
        n => return Err(format!("old_text apparaît {n} fois : ajoute du contexte pour le rendre unique")),
    }
    let updated = text.replacen(old, new, 1);
    if updated.len() > MAX_WRITE {
        return Err("fichier trop long après modification".into());
    }
    fs::write(&target, &updated).map_err(|e| e.to_string())?;
    let id = remember(target.clone(), Some(text));
    Ok((format!("Fichier modifié : {}", display_path(&target)), Some(id)))
}

/// Suppression : la seule action qui garde une validation (la carte liste le contenu supprimé).
async fn delete_file_tool(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    sb: &Sandbox,
    rel: &str,
) -> Result<(String, Option<u64>), String> {
    let target = sb.existing(rel)?;
    if !target.is_file() {
        return Err("ce n'est pas un fichier".into());
    }
    let text = fs::read_to_string(&target).map_err(|_| "fichier non texte : suppression refusée".to_string())?;
    let diff: Vec<String> = text.lines().take(MAX_DIFF_LINES).map(|l| format!("- {l}")).collect();
    if !request_approval(app, approvals, chat_id, &sb.rel(&target), "suppression", diff).await {
        return Ok(("Suppression refusée par l'utilisateur.".into(), None));
    }
    fs::remove_file(&target).map_err(|e| e.to_string())?;
    let id = remember(target.clone(), Some(text));
    Ok((format!("Fichier supprimé : {}", display_path(&target)), Some(id)))
}

/// Lance une commande dans le projet. Exécution directe pour la liste blanche ; validation sinon,
/// sauf si l'utilisateur a désactivé la confirmation dans les Paramètres.
async fn run_command_tool(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    sb: &Sandbox,
    command: &str,
) -> Result<(String, Option<u64>), String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("commande vide".into());
    }
    let confirm = app
        .state::<SettingsState>()
        .0
        .lock()
        .map(|s| s.confirm_commands)
        .unwrap_or(true);
    let risks = command_risks(command);
    if confirm && !risks.is_empty() {
        let diff: Vec<String> = risks.iter().map(|r| format!("! {r}")).collect();
        if !request_approval(app, approvals, chat_id, command, "commande", diff).await {
            return Ok(("Commande refusée par l'utilisateur.".into(), None));
        }
    }

    let (code, output) = exec_command(command, &sb.root).await?;
    emit(
        app,
        ChatEvent::Terminal {
            id: chat_id.to_string(),
            command: command.to_string(),
            code,
            output: output.clone(),
        },
    );
    let head = match code {
        Some(0) => format!("Commande : {command} (code 0)"),
        Some(c) => format!("Erreur : la commande a échoué (code {c})"),
        None => "Erreur : la commande a été interrompue".to_string(),
    };
    let code_text = code.map_or("inconnu".to_string(), |c| c.to_string());
    Ok((format!("{head}\ncode de sortie : {code_text}\n{output}"), None))
}

/// Raisons qui imposent une validation. Liste vide = exécution directe.
fn command_risks(command: &str) -> Vec<&'static str> {
    let mut risks: Vec<&'static str> = Vec::new();
    let lower = command.to_lowercase();
    for segment in lower.split(['&', '|', ';', '\n']) {
        let words: Vec<&str> = segment.split_whitespace().collect();
        let Some(first) = words.first().map(|w| w.trim_matches(|c: char| c == '(' || c == '"')) else {
            continue;
        };
        if DESTRUCTIVE.contains(&first) {
            push_risk(&mut risks, "commande destructrice");
        } else if first == "git" {
            let sub = words.get(1).copied().unwrap_or("");
            if sub == "clean" || (sub == "reset" && words.contains(&"--hard")) {
                push_risk(&mut risks, "git reset --hard ou clean : perte de modifications possible");
            } else if !GIT_READ.contains(&sub) {
                push_risk(&mut risks, "git modifie le dépôt");
            }
        } else if !DIRECT_COMMANDS.contains(&first) {
            push_risk(&mut risks, "commande hors de la liste autorisée");
        }
    }
    let reaches_out = command.split_whitespace().any(|w| {
        w.contains("..") || w.starts_with('/') || w.starts_with('~') || w.contains(":\\") || w.contains(":/")
    });
    if reaches_out {
        push_risk(&mut risks, "accès possible en dehors du projet");
    }
    risks
}

fn push_risk(risks: &mut Vec<&'static str>, reason: &'static str) {
    if !risks.contains(&reason) {
        risks.push(reason);
    }
}

/// Exécute la commande avec le projet comme dossier courant. Retourne le code et la sortie tronquée.
async fn exec_command(command: &str, root: &Path) -> Result<(Option<i32>, String), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(command);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    // Le chemin canonique Windows (préfixe \\?\) n'est pas accepté par cmd.exe.
    cmd.current_dir(PathBuf::from(display_path(root))).kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(COMMAND_TIMEOUT_SECS), cmd.output())
        .await
        .map_err(|_| format!("commande interrompue après {COMMAND_TIMEOUT_SECS} s"))?
        .map_err(|e| format!("lancement impossible : {e}"))?;

    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("--- stderr ---\n");
        text.push_str(&err);
    }
    let text = if text.chars().count() > MAX_OUTPUT {
        let head: String = text.chars().take(MAX_OUTPUT).collect();
        format!("{head}\n… (sortie tronquée)")
    } else {
        text
    };
    Ok((out.status.code(), text))
}

async fn request_approval(
    app: &AppHandle,
    approvals: &Approvals,
    chat_id: &str,
    path: &str,
    label: &str,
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
            label: label.to_string(),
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
        "edit_file" => format!("Modification de {}…", s("path")),
        "delete_file" => format!("Suppression de {}…", s("path")),
        "run_command" => format!("Commande : {}…", s("command")),
        "search_files" => format!("Recherche de « {} »…", s("query")),
        other => other.to_string(),
    }
}
