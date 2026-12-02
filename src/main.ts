// Fenêtre principale d'Ori : conversation, niveaux, projets, pièces jointes et validations d'écriture.
import "./styles.css";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  DEFAULT_COLOR,
  TIER_COLORS,
  VISION_COLOR,
  mountMascot,
  type Mascot,
  type MascotState,
} from "./mascot/mascot";
import { renderMarkdown } from "./lib/markdown";
import {
  addProject,
  getSettings,
  newId,
  setupStatus,
  openDownloadPage,
  pullModels,
  onPullEvent,
  type SetupStatus,
  onChatEvent,
  readAttachment,
  removeProject,
  resolveApproval,
  sendChat,
  setActiveProject,
  undoChange,
  type AppSettings,
  type Attachment,
  type ChatEvent,
  type ChatMessage,
  type OpenPayload,
  type Tier,
} from "./lib/ipc";

const ADD_PROJECT = "__add__";
const LEVEL_LABEL: Record<Tier, string> = { fast: "Rapide", medium: "Moyen" };
/** Extensions proposées dans le sélecteur de fichiers (la liste n'est qu'un filtre, pas une limite). */
const SUPPORTED = [
  "txt", "md", "markdown", "pdf", "png", "jpg", "jpeg", "webp",
  "ts", "tsx", "js", "jsx", "mjs", "json", "toml", "yaml", "yml", "rs", "py", "go", "java",
  "kt", "c", "h", "cpp", "hpp", "cs", "css", "html", "sh", "ps1", "sql", "csv", "xml", "rb", "php", "swift",
];

type Level = "auto" | Tier;
type ApprovalEvent = Extract<ChatEvent, { type: "approval" }>;

interface Turn {
  id: string;
  root: HTMLElement;
  meta: HTMLElement;
  body: HTMLElement;
  /** Texte du segment courant (entre deux outils). */
  raw: string;
  /** Texte complet de la réponse, pour l'historique. */
  full: string;
  /** Dernière puce d'outil, mise à jour par le résultat réel. */
  lastChip: HTMLElement | null;
}

const $ = <T extends HTMLElement>(sel: string): T => document.querySelector<T>(sel)!;
const rootEl = $<HTMLElement>("#root");
const chat = $<HTMLElement>("#chat");
const input = $<HTMLTextAreaElement>("#input");
const sendBtn = $<HTMLButtonElement>("#send");
const attachBtn = $<HTMLButtonElement>("#attach");
const attachBox = $<HTMLElement>("#attachments");
const ctxBox = $<HTMLElement>("#ctx");
const ctxLabel = $<HTMLElement>("#ctx-label");
const projectSel = $<HTMLSelectElement>("#project");
const projectRemove = $<HTMLButtonElement>("#project-remove");
const statusDot = $<HTMLElement>("#status");
const statusLabel = $<HTMLElement>("#status-label");
const drop = $<HTMLElement>("#drop");
const mascot: Mascot = mountMascot($<HTMLElement>("#mascot"));

let settings: AppSettings | null = null;
let level: Level = "auto";
let pending: Attachment[] = [];
let context: string | null = null;
let convo: ChatMessage[] = [];
let current: Turn | null = null;
let busy = false;
let renderQueued = false;
let moodTimer = 0;

// ───────── Utilitaires d'affichage ─────────

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

const basename = (p: string): string => p.split(/[\\/]/).pop() ?? p;

/** Applique une mutation du DOM, et ne fait défiler que si l'utilisateur était déjà en bas. */
function keepBottom(mutate: () => void): void {
  const follow = chat.scrollHeight - chat.scrollTop - chat.clientHeight < 80;
  mutate();
  rootEl.classList.toggle("is-empty", chat.childElementCount === 0);
  if (follow) chat.scrollTop = chat.scrollHeight;
}

/** Humeur de la mascotte. Avec une durée, revient à l'état courant (occupé ou au repos). */
function mood(state: MascotState, ms = 0): void {
  window.clearTimeout(moodTimer);
  mascot.setState(state);
  if (ms > 0) {
    moodTimer = window.setTimeout(() => mascot.setState(busy ? "thinking" : "idle"), ms);
  }
}

/** Couleur du corps et du halo : suit le niveau de routage du dernier message. */
function paintTier(color: string): void {
  document.documentElement.style.setProperty("--tier", color);
  mascot.setBodyColor(color);
}

function notice(text: string): void {
  keepBottom(() => chat.append(el("div", "notice", text)));
}

function userBubble(text: string, files: string[]): void {
  keepBottom(() => {
    const m = el("article", "msg msg-user");
    if (files.length > 0) {
      const row = el("div", "msg-files");
      for (const f of files) row.append(el("span", "file-tag", f));
      m.append(row);
    }
    if (text) m.append(el("div", "user-text", text));
    chat.append(m);
  });
}

function assistantTurn(id: string): Turn {
  const root = el("article", "msg msg-assistant");
  const meta = el("div", "meta");
  const body = el("div", "md is-waiting");
  root.append(meta, body);
  keepBottom(() => chat.append(root));
  return { id, root, meta, body, raw: "", full: "", lastChip: null };
}

/** Termine le segment courant (rendu immédiat) et en ouvre un nouveau après un outil. */
function newSegment(t: Turn): void {
  if (t.raw) renderMarkdown(t.raw, t.body);
  t.raw = "";
  t.body = el("div", "md");
  t.root.append(t.body);
}

function queueRender(): void {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    const t = current;
    if (t) keepBottom(() => renderMarkdown(t.raw, t.body));
  });
}

function markToolsDone(t: Turn): void {
  t.root.querySelectorAll(".tool-chip:not(.is-done)").forEach((c) => c.classList.add("is-done"));
}

function toolChip(t: Turn, label: string): void {
  keepBottom(() => {
    markToolsDone(t);
    t.body.classList.remove("is-waiting");
    const chip = el("div", "tool-chip", label);
    t.root.append(chip);
    t.lastChip = chip;
    newSegment(t);
  });
}

function approvalCard(t: Turn, ev: ApprovalEvent): void {
  keepBottom(() => {
    const card = el("div", "approval");
    const head = el("div", "approval-head");
    const title = el("span", "", `Action sur « ${ev.path} »`);
    const tag = el("span", "tag", ev.is_new ? "nouveau fichier" : "modification");
    head.append(title, tag);

    const pre = el("pre", "diff");
    if (ev.diff.length === 0) pre.append(el("span", "info", "(aucun changement de contenu)"));
    for (const line of ev.diff) {
      const cls = line.startsWith("+ ") ? "add" : line.startsWith("- ") ? "del" : "info";
      pre.append(el("span", cls, line));
    }

    const actions = el("div", "approval-actions");
    const refuse = el("button", "btn", "Annuler");
    const allow = el("button", "btn primary", "Autoriser");
    refuse.type = "button";
    allow.type = "button";
    const answer = (ok: boolean): void => {
      refuse.disabled = true;
      allow.disabled = true;
      tag.textContent = ok ? "autorisé" : "refusé";
      resolveApproval(ev.approval_id, ok).catch((e: unknown) => notice(String(e)));
      mood("thinking");
    };
    refuse.addEventListener("click", () => answer(false));
    allow.addEventListener("click", () => answer(true));
    actions.append(refuse, allow);

    card.append(head, pre, actions);
    t.root.append(card);
    newSegment(t);
  });
  mood("listening");
}

function tierBadge(t: Turn, ev: Extract<ChatEvent, { type: "started" }>): void {
  const label = ev.vision ? "Vision" : LEVEL_LABEL[ev.tier];
  t.meta.replaceChildren(el("span", "badge-tier", label), el("span", "model", ev.model));
  paintTier(ev.vision ? VISION_COLOR : TIER_COLORS[ev.tier]);
}

function fail(message: string): void {
  const t = current;
  busy = false;
  sendBtn.disabled = false;
  current = null;
  keepBottom(() => {
    // Une réponse vide qui échoue disparaît : seule l'erreur reste visible.
    if (t && !t.full) t.root.remove();
    else t?.body.classList.remove("is-waiting");
    chat.append(el("div", "msg msg-error", message));
  });
  mood("error", 3000);
}

function finishTurn(): void {
  const t = current;
  if (!t) return;
  renderMarkdown(t.raw, t.body);
  markToolsDone(t);
  if (t.full) {
    convo.push({ role: "assistant", content: t.full });
  } else {
    keepBottom(() => t.root.remove());
  }
  busy = false;
  sendBtn.disabled = false;
  current = null;
  mood("happy", 2500);
}

// ───────── Événements du moteur ─────────

function handle(ev: ChatEvent): void {
  const t = current;
  if (!t || ev.id !== t.id) return;
  switch (ev.type) {
    case "started":
      tierBadge(t, ev);
      break;
    case "delta":
      t.body.classList.remove("is-waiting");
      t.raw += ev.text;
      t.full += ev.text;
      mood("speaking");
      queueRender();
      break;
    case "tool":
      toolChip(t, ev.label);
      mood("speaking");
      break;
    case "toolresult": {
      const chip = t.lastChip;
      if (chip) {
        chip.textContent = `${ev.ok ? "✓" : "✗"} ${ev.message}`;
        chip.classList.toggle("is-error", !ev.ok);
        chip.classList.add("is-done");
        const undoId = ev.undo_id;
        if (ev.ok && undoId !== null) {
          const undo = el("button", "btn small", "Annuler");
          undo.type = "button";
          undo.addEventListener("click", async () => {
            undo.disabled = true;
            try {
              chip.textContent = `↶ ${await undoChange(undoId)}`;
              undo.remove();
            } catch (e) {
              undo.disabled = false;
              notice(String(e));
            }
          });
          chip.append(undo);
        }
      }
      if (ev.ok && (ev.name === "write_file" || ev.name === "edit_file" || ev.name === "delete_file")) mood("happy", 2500);
      break;
    }
    case "approval":
      approvalCard(t, ev);
      break;
    case "done":
      finishTurn();
      break;
    case "error":
      fail(ev.message);
      break;
  }
}

// ───────── Envoi ─────────

async function send(): Promise<void> {
  const text = input.value.trim();
  if (busy || (!text && pending.length === 0)) return;

  const attachments = pending;
  pending = [];
  renderAttachments();

  const id = newId();
  const shown = text || "Analyse la ou les pièces jointes.";
  convo.push({ role: "user", content: shown });
  userBubble(text, attachments.map((a) => a.name));

  input.value = "";
  resize();
  busy = true;
  sendBtn.disabled = true;
  current = assistantTurn(id);
  mood("thinking");

  try {
    await sendChat({
      id,
      messages: convo.slice(),
      context,
      forced: level === "auto" ? null : level,
      tools: Boolean(settings?.active_project),
      attachments,
    });
  } catch (e) {
    fail(String(e));
  }
}

function resize(): void {
  input.style.height = "auto";
  input.style.height = `${Math.min(input.scrollHeight, 160)}px`;
}

input.addEventListener("input", () => {
  resize();
  if (!busy) mood("listening", 1500);
});
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    void send();
  }
});
sendBtn.addEventListener("click", () => void send());

// ───────── Pièces jointes ─────────

function renderAttachments(): void {
  attachBox.replaceChildren(
    ...pending.map((a, i) => {
      const chip = el("span", "chip");
      const kind = a.kind === "image" ? "image" : a.kind === "pdf" ? "pdf" : "texte";
      const x = el("button", "", "×");
      x.type = "button";
      x.title = "Retirer";
      x.addEventListener("click", () => {
        pending = pending.filter((_, j) => j !== i);
        renderAttachments();
      });
      chip.append(el("span", "chip-kind", kind), el("span", "chip-name", a.name), x);
      return chip;
    }),
  );
  attachBox.hidden = pending.length === 0;
}

async function addFiles(paths: string[]): Promise<void> {
  for (const path of paths) {
    try {
      pending.push(await readAttachment(path));
    } catch (e) {
      notice(`${basename(path)} : ${String(e)}`);
    }
  }
  renderAttachments();
  if (!busy) mood("listening", 1500);
}

attachBtn.addEventListener("click", async () => {
  try {
    const picked = await open({
      multiple: true,
      directory: false,
      filters: [
        { name: "Fichiers pris en charge", extensions: SUPPORTED },
        { name: "Tous les fichiers", extensions: ["*"] },
      ],
    });
    if (!picked) return;
    await addFiles(Array.isArray(picked) ? picked : [picked]);
  } catch (e) {
    notice(String(e));
  }
});

// ───────── Projets ─────────

function renderProjects(): void {
  const s = settings;
  if (!s) return;
  const active = s.active_project;
  projectSel.replaceChildren(new Option("Aucun projet", ""));
  for (const p of s.projects) projectSel.append(new Option(p.name, p.path));
  projectSel.append(new Option("+ Ajouter un dossier…", ADD_PROJECT));
  projectSel.value = active ?? "";
  projectSel.title = active ?? "Aucun dossier de travail";
  projectRemove.hidden = !active;
  rootEl.classList.toggle("has-project", Boolean(active));
}

projectSel.addEventListener("change", async () => {
  const v = projectSel.value;
  try {
    if (v === ADD_PROJECT) {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked === "string") settings = await addProject(picked);
    } else {
      settings = await setActiveProject(v || null);
    }
  } catch (e) {
    notice(String(e));
  }
  renderProjects();
});

projectRemove.addEventListener("click", async () => {
  const active = settings?.active_project;
  if (!active) return;
  try {
    settings = await removeProject(active);
  } catch (e) {
    notice(String(e));
  }
  renderProjects();
});

// ───────── Niveau, contexte, fenêtre ─────────

document.querySelectorAll<HTMLButtonElement>("#tiers button").forEach((b) => {
  b.addEventListener("click", () => {
    level = (b.dataset.tier as Level | undefined) ?? "auto";
    document.querySelectorAll<HTMLButtonElement>("#tiers button").forEach((x) => {
      x.classList.toggle("is-active", x === b);
    });
  });
});

function renderContext(): void {
  ctxBox.hidden = !context;
  if (context) ctxLabel.textContent = `Contexte joint · ${context.length} car.`;
}

$<HTMLButtonElement>("#ctx-clear").addEventListener("click", () => {
  context = null;
  renderContext();
});

$<HTMLButtonElement>("#win-close").addEventListener("click", () => {
  void getCurrentWindow().hide();
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") void getCurrentWindow().hide();
});

function replayAssistant(text: string): void {
  const t = assistantTurn("");
  t.body.classList.remove("is-waiting");
  renderMarkdown(text, t.body);
}

async function refreshStatus(): Promise<void> {
  const s = await setupStatus().catch(() => null);
  const ok = s?.ollama ?? false;
  statusDot.dataset.ok = String(ok);
  statusLabel.textContent = ok ? "Ollama connecté" : "Ollama hors ligne";
  renderSetup(s);
}

// ───────── Assistant de premier lancement ─────────

const setupBox = $<HTMLElement>("#setup");
const setupTitle = $<HTMLElement>("#setup-title");
const setupText = $<HTMLElement>("#setup-text");
const setupAction = $<HTMLButtonElement>("#setup-action");
const setupRetry = $<HTMLButtonElement>("#setup-retry");
const setupBar = $<HTMLElement>("#setup-bar");
const setupFill = $<HTMLElement>("#setup-fill");
let pulling = false;

function renderSetup(s: SetupStatus | null): void {
  if (pulling) return;
  if (!s) {
    setupBox.hidden = false;
    setupTitle.textContent = "Ori ne répond pas";
    setupText.textContent = "Impossible de vérifier l'état d'Ollama.";
    setupAction.hidden = true;
    return;
  }
  if (!s.ollama) {
    setupBox.hidden = false;
    setupTitle.textContent = "Ollama n'est pas détecté";
    setupText.textContent = "Installe Ollama (il tourne ensuite en arrière-plan), puis clique sur Réessayer.";
    setupAction.hidden = false;
    setupAction.textContent = "Télécharger Ollama";
    setupAction.dataset.action = "download";
    return;
  }
  const missing = [s.fast_ok ? null : s.fast_model, s.medium_ok ? null : s.medium_model].filter(
    (m): m is string => m !== null,
  );
  if (missing.length === 0) {
    setupBox.hidden = true;
    return;
  }
  setupBox.hidden = false;
  setupTitle.textContent = "Modèles à télécharger";
  setupText.textContent = `Il manque : ${missing.join(", ")}. Téléchargement unique.`;
  setupAction.hidden = false;
  setupAction.textContent = "Télécharger les modèles (6,7 Go)";
  setupAction.dataset.action = "pull";
  setupAction.dataset.models = missing.join(",");
}

async function pullMissing(models: string[]): Promise<void> {
  pulling = true;
  setupAction.disabled = true;
  setupBar.hidden = false;
  setupFill.style.width = "0%";
  const unlisten = await onPullEvent((ev) => {
    setupText.textContent =
      ev.percent !== null ? `${ev.model} · ${ev.status} · ${ev.percent} %` : `${ev.model} · ${ev.status}`;
    if (ev.percent !== null) setupFill.style.width = `${ev.percent}%`;
  });
  try {
    await pullModels(models);
    setupText.textContent = "Modèles prêts.";
  } catch (e) {
    setupText.textContent = `Téléchargement interrompu : ${String(e)}`;
  } finally {
    unlisten();
    pulling = false;
    setupAction.disabled = false;
    setupBar.hidden = true;
    await refreshStatus();
  }
}

setupAction.addEventListener("click", () => {
  if (setupAction.dataset.action === "download") {
    void openDownloadPage();
  } else {
    const models = (setupAction.dataset.models ?? "").split(",").filter(Boolean);
    void pullMissing(models);
  }
});
setupRetry.addEventListener("click", () => void refreshStatus());

// ───────── Démarrage ─────────

async function boot(): Promise<void> {
  await onChatEvent(handle);

  // Conversation transférée depuis la fenêtre rapide.
  await listen<OpenPayload>("ori://open-conversation", ({ payload }) => {
    chat.replaceChildren();
    convo = [];
    current = null;
    busy = false;
    sendBtn.disabled = false;
    context = payload.context;
    renderContext();
    for (const m of payload.messages) {
      convo.push(m);
      if (m.role === "user") userBubble(m.content, []);
      else replayAssistant(m.content);
    }
    rootEl.classList.toggle("is-empty", chat.childElementCount === 0);
  });

  // Glisser-déposer de fichiers sur la fenêtre.
  await getCurrentWebview().onDragDropEvent((event) => {
    const p = event.payload;
    if (p.type === "enter" || p.type === "over") {
      drop.hidden = false;
    } else if (p.type === "leave") {
      drop.hidden = true;
    } else if (p.type === "drop") {
      drop.hidden = true;
      void addFiles(p.paths);
    }
  });

  settings = await getSettings().catch(() => null);
  paintTier(settings?.mascot.color ?? DEFAULT_COLOR);
  renderProjects();
  renderContext();
  rootEl.classList.toggle("is-empty", chat.childElementCount === 0);

  await refreshStatus();
  window.setInterval(() => void refreshStatus(), 5000);

  mood("idle");
  input.focus();
}

void boot();
