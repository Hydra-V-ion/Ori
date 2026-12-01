// Fenêtre rapide (spotlight) d'Ori : réponse courte, puis transfert vers la fenêtre principale.
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { mountMascot, type Mascot } from "./mascot/mascot";
import { renderMarkdown } from "./lib/markdown";
import {
  hideSpotlight,
  newId,
  onChatEvent,
  openInMain,
  sendChat,
  type ChatEvent,
  type ChatMessage,
} from "./lib/ipc";

const WIDTH = 680;
const COLLAPSED = 120;
const MAX_HEIGHT = 520;

const $ = <T extends HTMLElement>(sel: string): T => document.querySelector<T>(sel)!;
const input = $<HTMLInputElement>("#prompt");
const badge = $<HTMLElement>("#badge");
const answer = $<HTMLElement>("#answer");
const actions = $<HTMLElement>("#actions");
const panel = $<HTMLElement>(".panel");
const mascot: Mascot = mountMascot($<HTMLElement>("#mascot"));

let messages: ChatMessage[] = [];
let context: string | null = null;
let currentId: string | null = null;
let raw = "";
let busy = false;
let renderQueued = false;
let errorTimer = 0;

async function fit(): Promise<void> {
  const h = Math.ceil(panel.getBoundingClientRect().height) + 16;
  await getCurrentWindow().setSize(new LogicalSize(WIDTH, Math.min(MAX_HEIGHT, Math.max(COLLAPSED, h))));
}

function reset(): void {
  messages = [];
  raw = "";
  busy = false;
  currentId = null;
  context = null;
  badge.hidden = true;
  answer.replaceChildren();
  answer.hidden = true;
  actions.hidden = true;
  input.value = "";
  void fit();
}

function queueRender(): void {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    renderMarkdown(raw, answer);
    void fit();
  });
}

async function send(): Promise<void> {
  const text = input.value.trim();
  if (!text || busy) return;

  busy = true;
  input.value = "";
  messages.push({ role: "user", content: text });
  const id = newId();
  currentId = id;
  raw = "";
  answer.replaceChildren();
  answer.hidden = false;
  actions.hidden = true;
  mascot.setState("thinking");
  void fit();

  try {
    await sendChat({ id, messages: [...messages], context, forced: null, tools: false, attachments: [] });
  } catch (e) {
    showError(String(e));
  }
}

function handle(ev: ChatEvent): void {
  if (ev.id !== currentId) return;
  if (ev.type === "delta") {
    raw += ev.text;
    mascot.setState("speaking");
    queueRender();
  } else if (ev.type === "done") {
    messages.push({ role: "assistant", content: raw });
    busy = false;
    currentId = null;
    mascot.setState("idle");
    actions.hidden = false;
    renderMarkdown(raw, answer);
    void fit();
  } else if (ev.type === "error") {
    showError(ev.message);
  }
}

function showError(message: string): void {
  busy = false;
  currentId = null;
  answer.hidden = false;
  const p = document.createElement("p");
  p.className = "err";
  p.textContent = message;
  answer.replaceChildren(p);
  actions.hidden = false;
  mascot.setState("error");
  window.clearTimeout(errorTimer);
  errorTimer = window.setTimeout(() => mascot.setState("idle"), 3000);
  void fit();
}

input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.isComposing) {
    e.preventDefault();
    void send();
  } else if (e.key === "Escape") {
    void hideSpotlight();
  }
});

$<HTMLButtonElement>("#open").addEventListener("click", async () => {
  await openInMain({ messages, context });
  reset();
});

$<HTMLButtonElement>("#close").addEventListener("click", () => {
  void hideSpotlight();
});

async function boot(): Promise<void> {
  await onChatEvent(handle);

  // Émis par Rust après la capture silencieuse du presse-papiers.
  await listen<{ context: string | null; truncated: boolean }>("ori://spotlight-opened", ({ payload }) => {
    reset();
    context = payload.context;
    badge.hidden = !context;
    if (context) {
      badge.textContent = `Contexte capturé · ${context.length} car.${payload.truncated ? " (tronqué)" : ""}`;
    }
    mascot.setState("listening");
    input.focus();
  });

  mascot.setState("listening");
  input.focus();
}

void boot();
