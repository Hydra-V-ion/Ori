// Mascotte Ori : rendu par open-bot-avatar 0.5.2 (https://github.com/DominikScholz/open-bot-avatar),
// à partir de src/mascot/ori.json. Les états de l'application sont traduits vers les six états
// de la librairie : idle, thinking, working, waiting, blocked, done.
import { mountAvatar, type AvatarOptions, type MountedAvatar } from "open-bot-avatar/dom";
import ori from "./ori.json";

/** États utilisés par l'application. */
export type MascotState = "idle" | "listening" | "thinking" | "speaking" | "happy" | "error";

/** Les six états de la librairie (AvatarState). */
export type LibraryState = "idle" | "thinking" | "working" | "waiting" | "blocked" | "done";

export const LIBRARY_STATE: Record<MascotState, LibraryState> = {
  idle: "idle",
  listening: "waiting", // l'utilisateur écrit ou un contexte est prêt
  thinking: "thinking", // envoi, avant le premier token
  speaking: "working", // streaming des tokens, exécution d'un outil
  happy: "done", // fin de réponse ou fichier écrit
  error: "blocked", // erreur Ollama, écriture échouée
};

/** Couleur du corps par niveau de routage, couleur du modèle vision, couleur par défaut et d'erreur. */
export const TIER_COLORS = { fast: "#10B981", medium: "#3B82F6" } as const;
export const VISION_COLOR = "#8B5CF6";
export const DEFAULT_COLOR = "#10B981";
export const ERROR_COLOR = "#EF4444";

export interface Mascot {
  setState(state: MascotState): void;
  setBodyColor(hex: string): void;
}

/** Appelée à chaque changement, pour que la mascotte flottante suive le même état. */
export type MascotListener = (state: MascotState, color: string) => void;

export function mountMascot(host: HTMLElement, onChange?: MascotListener): Mascot {
  let state: MascotState = "idle";
  let bodyColor = DEFAULT_COLOR;

  const avatar: MountedAvatar = mountAvatar(host, {
    // ori.json suit le contrat v1 d'open-bot-avatar (version, id, name, body, eyes).
    definition: ori as unknown as AvatarOptions["definition"],
    color: bodyColor,
    eyeColor: "#111827",
    followPointer: true,
    label: "Ori",
  });

  function apply(): void {
    host.dataset.mascotState = state;
    avatar.update({
      state: LIBRARY_STATE[state],
      mood: state === "happy" ? "happy" : "neutral",
      color: state === "error" ? ERROR_COLOR : bodyColor,
    });
    // La couleur transmise est la couleur de corps choisie ; l'erreur est recalculée par chaque fenêtre.
    onChange?.(state, bodyColor);
  }

  host.dataset.mascotState = state;
  return {
    setState(next: MascotState): void {
      state = next;
      apply();
    },
    setBodyColor(hex: string): void {
      bodyColor = hex;
      apply();
    },
  };
}
