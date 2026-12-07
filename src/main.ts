// Fenêtre principale d'Ori : conversation, niveaux, projets, pièces jointes et validations d'écriture.
import "./styles.css";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { emit, listen } from "@tauri-apps/api/event";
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
  saveSettings,
  setCompanion,
  testProvider,
  type Provider,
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
const PROVIDER_LABEL: Record<Provider, string> = { ollama: "Ollama", gemini: "Gemini", claude: "Claude" };
/** Invites des actions rapides : le contenu à traiter est celui du contexte, des pièces jointes ou du projet. */
const QUICK: Record<string, string> = {
  explain: "Explique clairement ce contenu, étape par étape.",
  debug: "Trouve l'erreur ou le bug dans ce contenu, explique sa cause et propose la correction.",
  refactor: "Refactore ce code pour le rendre plus lisible et plus robuste, sans changer son comportement.",
  document: "Ajoute une documentation et des commentaires utiles à ce code, sans le réécrire.",
  summary: "Résume l'essentiel de ce contenu en quelques points.",
};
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
// Dernier état de la mascotte, renvoyé à la mascotte flottante quand elle le demande.
let lastMascot: { state: MascotState; color: string } = { state: "idle", color: DEFAULT_COLOR };
const mascot: Mascot = mountMascot($<HTMLElement>("#mascot"), (state, color) => {
  lastMascot = { state, color };
  void emit("ori://mascot", lastMascot);
});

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
    const tag = el("span", "tag", ev.label);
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
  const badges = [el("span", "badge-tier", label), el("span", "model", ev.model)];
  // Un modèle cloud envoie la conversation hors de la machine : le signaler dans le fil.
  if (ev.cloud) badges.push(el("span", "badge-cloud", "☁ cloud"));
  t.meta.replaceChildren(...badges);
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

/** Bloc terminal : commande, code de retour et sortie (texte brut, jamais interprété). */
function terminalBlock(t: Turn, ev: Extract<ChatEvent, { type: "terminal" }>): void {
  keepBottom(() => {
    const block = el("div", "terminal");
    const head = el("div", "term-head");
    const ok = ev.code === 0;
    head.append(
      el("span", "term-cmd", `$ ${ev.command}`),
      el("span", ok ? "term-code ok" : "term-code err", ev.code === null ? "interrompue" : `code ${ev.code}`),
    );
    block.append(head, el("pre", "term-out", ev.output || "(aucune sortie)"));
    t.root.append(block);
    newSegment(t);
  });
  mood("speaking");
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
    case "terminal":
      terminalBlock(t, ev);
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

async function send(override?: string): Promise<void> {
  const typed = (override ?? input.value).trim();
  if (busy || (!typed && pending.length === 0)) return;

  const attachments = pending;
  pending = [];
  renderAttachments();

  const id = newId();
  const shown = typed || "Analyse la ou les pièces jointes.";
  convo.push({ role: "user", content: shown });
  userBubble(typed, attachments.map((a) => a.name));

  // Une action rapide ne vide pas le brouillon que l'utilisateur est en train d'écrire.
  if (override === undefined) {
    input.value = "";
    resize();
  }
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

/** Lance une action rapide avec le contenu disponible (contexte, pièces jointes, projet). */
function quickAction(key: string): void {
  const prompt = QUICK[key];
  if (!prompt || busy) return;
  if (!context && pending.length === 0 && !settings?.active_project) {
    notice("Copie un texte, joins un fichier ou choisis un projet : l'action a besoin d'un contenu à traiter.");
    return;
  }
  void send(prompt);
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
  if (e.key !== "Escape") return;
  if (!settingsModal.hidden) closeSettings();
  else void getCurrentWindow().hide();
});

function replayAssistant(text: string): void {
  const t = assistantTurn("");
  t.body.classList.remove("is-waiting");
  renderMarkdown(text, t.body);
}

/** Une clé est-elle saisie pour le fournisseur cloud ? */
function cloudKeyPresent(p: Provider): boolean {
  const c = settings?.cloud;
  if (!c) return false;
  return (p === "gemini" ? c.gemini_key : c.claude_key).trim() !== "";
}

async function refreshStatus(): Promise<void> {
  const provider: Provider = settings?.provider ?? "ollama";
  if (provider !== "ollama") {
    // Mode cloud : pas de sonde locale, seulement la présence de la clé.
    const ready = cloudKeyPresent(provider);
    statusDot.dataset.ok = String(ready);
    statusLabel.textContent = ready
      ? `${PROVIDER_LABEL[provider]} · cloud`
      : `${PROVIDER_LABEL[provider]} : clé manquante`;
    setupBox.hidden = true;
    return;
  }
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
  if (settings && settings.provider !== "ollama") {
    setupBox.hidden = true;
    return;
  }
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

// ───────── Paramètres ─────────

const settingsModal = $<HTMLElement>("#settings");
const settingsForm = $<HTMLFormElement>("#settings-form");
const providerSel = $<HTMLSelectElement>("#s-provider");
const testResult = $<HTMLElement>("#s-test-result");

const field = (id: string): HTMLInputElement => $<HTMLInputElement>(`#${id}`);
/** Valeur saisie, ou la valeur précédente si le champ est vide. */
const orDefault = (value: string, fallback: string): string => value.trim() || fallback;

function syncProviderFields(): void {
  const p = providerSel.value;
  settingsForm.querySelectorAll<HTMLElement>("fieldset.group").forEach((g) => {
    g.hidden = g.dataset.for !== p;
  });
}

function openSettings(): void {
  const s = settings;
  if (!s) return;
  providerSel.value = s.provider;
  field("s-ollama-url").value = s.ollama_url;
  field("s-ollama-fast").value = s.models.fast;
  field("s-ollama-medium").value = s.models.medium;
  field("s-gemini-key").value = s.cloud.gemini_key;
  field("s-gemini-fast").value = s.cloud.gemini_fast;
  field("s-gemini-medium").value = s.cloud.gemini_medium;
  field("s-claude-key").value = s.cloud.claude_key;
  field("s-claude-fast").value = s.cloud.claude_fast;
  field("s-claude-medium").value = s.cloud.claude_medium;
  $<HTMLInputElement>("#s-companion").checked = s.companion;
  $<HTMLInputElement>("#s-confirm").checked = s.confirm_commands;
  testResult.textContent = "";
  syncProviderFields();
  settingsModal.hidden = false;
}

function closeSettings(): void {
  settingsModal.hidden = true;
}

/** Construit les réglages depuis le formulaire, les enregistre puis applique la mascotte flottante. */
async function saveFromForm(): Promise<AppSettings> {
  const prev = settings;
  if (!prev) throw new Error("réglages indisponibles");
  const next: AppSettings = {
    ...prev,
    provider: providerSel.value as Provider,
    ollama_url: orDefault(field("s-ollama-url").value, prev.ollama_url),
    models: {
      fast: orDefault(field("s-ollama-fast").value, prev.models.fast),
      medium: orDefault(field("s-ollama-medium").value, prev.models.medium),
    },
    cloud: {
      gemini_key: field("s-gemini-key").value.trim(),
      gemini_fast: orDefault(field("s-gemini-fast").value, prev.cloud.gemini_fast),
      gemini_medium: orDefault(field("s-gemini-medium").value, prev.cloud.gemini_medium),
      claude_key: field("s-claude-key").value.trim(),
      claude_fast: orDefault(field("s-claude-fast").value, prev.cloud.claude_fast),
      claude_medium: orDefault(field("s-claude-medium").value, prev.cloud.claude_medium),
    },
    confirm_commands: $<HTMLInputElement>("#s-confirm").checked,
    companion: $<HTMLInputElement>("#s-companion").checked,
  };
  await saveSettings(next);
  settings = next;
  if (next.companion !== prev.companion) await setCompanion(next.companion);
  return next;
}

settingsForm.addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    await saveFromForm();
    closeSettings();
    renderProjects();
    await refreshStatus();
  } catch (err) {
    testResult.textContent = String(err);
  }
});

providerSel.addEventListener("change", syncProviderFields);
$<HTMLButtonElement>("#s-cancel").addEventListener("click", closeSettings);
$<HTMLButtonElement>("#settings-close").addEventListener("click", closeSettings);
$<HTMLButtonElement>("#open-settings").addEventListener("click", openSettings);

$<HTMLButtonElement>("#s-test").addEventListener("click", async () => {
  // Le test lit les réglages enregistrés : on enregistre d'abord ce qui est saisi.
  testResult.textContent = "Enregistrement puis test…";
  try {
    await saveFromForm();
    testResult.textContent = await testProvider(providerSel.value as Provider);
    await refreshStatus();
  } catch (err) {
    testResult.textContent = String(err);
  }
});

document.querySelectorAll<HTMLButtonElement>("#quick .quick-btn").forEach((b) => {
  b.addEventListener("click", () => quickAction(b.dataset.action ?? ""));
});

async function boot(): Promise<void> {
  await onChatEvent(handle);

  // Événements venus de la mascotte flottante et du menu de la barre de la mascotte.
  await listen("ori://mascot-ask", () => void emit("ori://mascot", lastMascot));
  await listen("ori://focus-input", () => input.focus());
  await listen("ori://focus-project", () => projectSel.focus());
  await listen("ori://open-settings", () => openSettings());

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
