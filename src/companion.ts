// Mascotte flottante : toujours visible à l'écran quand l'option est active.
// Le regard suit le curseur global (événement ori://pointer, envoyé par Rust) ;
// l'état et la couleur suivent la fenêtre principale (événement ori://mascot).
import { mountAvatar, type AvatarOptions, type MountedAvatar } from "open-bot-avatar/dom";
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize, PhysicalPosition } from "@tauri-apps/api/window";
import ori from "./mascot/ori.json";
import { DEFAULT_COLOR, ERROR_COLOR, LIBRARY_STATE, type MascotState } from "./mascot/mascot";
import {
  openSettingsWindow,
  quitApp,
  setCompanion,
  showMainFocus,
  toggleSpotlight,
} from "./lib/ipc";

const SIZE = 140;
const OPEN = 260;
const HALF = SIZE / 2;

const host = document.getElementById("avatar") as HTMLElement;
const menu = document.getElementById("menu") as HTMLElement;

let state: MascotState = "idle";
let bodyColor = DEFAULT_COLOR;

const avatar: MountedAvatar = mountAvatar(host, {
  definition: ori as unknown as AvatarOptions["definition"],
  color: bodyColor,
  eyeColor: "#111827",
  followPointer: false,
  label: "Ori",
});

function apply(): void {
  host.dataset.mascotState = state;
  avatar.update({
    state: LIBRARY_STATE[state],
    mood: state === "happy" ? "happy" : "neutral",
    color: state === "error" ? ERROR_COLOR : bodyColor,
  });
}

// ───────── Événements ─────────

void listen<{ state: MascotState; color: string }>("ori://mascot", ({ payload }) => {
  state = payload.state;
  bodyColor = payload.color;
  apply();
});

void listen<{ x: number; y: number }>("ori://pointer", ({ payload }) => {
  // x, y ∈ [-1, 1] : direction du curseur par rapport au centre de la mascotte.
  // Le regard est exprimé en pixels dans l'élément (voir la note dans le README développeur).
  avatar.update({ lookAt: { x: HALF + payload.x * 40, y: HALF + payload.y * 40 } });
});

// Demande l'état courant à la fenêtre principale (si la mascotte apparaît après elle).
void emit("ori://mascot-ask");
apply();

// ───────── Clic, glisser, menu ─────────

const win = getCurrentWindow();
let down: { x: number; y: number } | null = null;
let dragging = false;

host.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  down = { x: e.clientX, y: e.clientY };
  dragging = false;
});

host.addEventListener("pointermove", (e) => {
  if (!down || dragging) return;
  if (Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) {
    dragging = true;
    void win.startDragging();
  }
});

host.addEventListener("pointerup", () => {
  // Un clic sans déplacement ouvre la conversation.
  if (down && !dragging) {
    void setMenu(false);
    void showMainFocus();
  }
  down = null;
});

host.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  void setMenu(!menuOpen);
});

let menuOpen = false;

/** Ouvre le menu en agrandissant la fenêtre vers le haut et la gauche, la mascotte restant à sa place. */
async function setMenu(open: boolean): Promise<void> {
  if (open === menuOpen) return;
  menuOpen = open;
  try {
    const scale = await win.scaleFactor();
    const pos = await win.outerPosition();
    const delta = Math.round((OPEN - SIZE) * scale);
    const side = open ? OPEN : SIZE;
    const x = open ? pos.x - delta : pos.x + delta;
    const y = open ? pos.y - delta : pos.y + delta;
    await win.setSize(new LogicalSize(side, side));
    await win.setPosition(new PhysicalPosition(x, y));
  } catch {
    // Sans géométrie, le menu s'affiche tout de même dans la fenêtre actuelle.
  }
  menu.hidden = !open;
}

menu.querySelectorAll<HTMLButtonElement>("button").forEach((b) => {
  b.addEventListener("click", () => {
    const cmd = b.dataset.cmd;
    void setMenu(false);
    switch (cmd) {
      case "show":
        void showMainFocus();
        break;
      case "projects":
        void showMainFocus().then(() => emit("ori://focus-project"));
        break;
      case "spotlight":
        void toggleSpotlight();
        break;
      case "settings":
        void openSettingsWindow();
        break;
      case "hide":
        void setCompanion(false);
        break;
      case "quit":
        void quitApp();
        break;
    }
  });
});

// Le menu se referme dès que la mascotte perd le focus.
void win.onFocusChanged(({ payload: focused }) => {
  if (!focused) void setMenu(false);
});

// Suivi du curseur : la mascotte ne reçoit que les coordonnées normalisées ; si le système
// ne fournit pas le curseur global, le regard reste au centre.
document.addEventListener("mouseleave", () => {
  avatar.update({ lookAt: { x: HALF, y: HALF } });
});
