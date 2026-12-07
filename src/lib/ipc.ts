// Pont entre le frontend et les commandes / événements Rust.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Tier = "fast" | "medium";
export type Provider = "ollama" | "gemini" | "claude";
export type Role = "user" | "assistant";

export interface ChatMessage {
  role: Role;
  content: string;
}

/** Pièce jointe lue par Rust : texte/code, texte extrait d'un PDF, ou image en base64. */
export interface Attachment {
  name: string;
  kind: "text" | "pdf" | "image";
  text: string | null;
  image: string | null;
}

export interface ChatRequest {
  id: string;
  messages: ChatMessage[];
  context: string | null;
  forced: Tier | null;
  tools: boolean;
  attachments: Attachment[];
}

/** Événements `ori://chat` (champs en snake_case, comme côté Rust). */
export type ChatEvent =
  | { type: "started"; id: string; tier: Tier; model: string; vision: boolean; cloud: boolean }
  | { type: "delta"; id: string; text: string }
  | { type: "tool"; id: string; name: string; label: string }
  | { type: "toolresult"; id: string; name: string; ok: boolean; message: string; undo_id: number | null }
  | { type: "approval"; id: string; approval_id: string; path: string; label: string; diff: string[] }
  | { type: "terminal"; id: string; command: string; code: number | null; output: string }
  | { type: "done"; id: string }
  | { type: "error"; id: string; message: string };

export interface Project {
  name: string;
  path: string;
}

export interface Models {
  fast: string;
  medium: string;
}

/** Clés et modèles des fournisseurs cloud (les clés ne quittent pas ta machine, sauf vers le fournisseur). */
export interface CloudSettings {
  gemini_key: string;
  gemini_fast: string;
  gemini_medium: string;
  claude_key: string;
  claude_fast: string;
  claude_medium: string;
}

export interface AppSettings {
  shortcut: string;
  hide_spotlight_on_blur: boolean;
  ollama_url: string;
  models: Models;
  projects: Project[];
  active_project: string | null;
  vision_model: string;
  firebase: { project_id: string; api_key: string; user_id: string };
  mascot: { color: string; shape: string };
  provider: Provider;
  cloud: CloudSettings;
  confirm_commands: boolean;
  companion: boolean;
}

export interface OpenPayload {
  messages: ChatMessage[];
  context: string | null;
}

export const newId = (): string => crypto.randomUUID();

export const sendChat = (request: ChatRequest): Promise<void> => invoke("chat_send", { request });

export const onChatEvent = (cb: (ev: ChatEvent) => void): Promise<UnlistenFn> =>
  listen<ChatEvent>("ori://chat", (e) => cb(e.payload));

export const ollamaStatus = (): Promise<boolean> => invoke("ollama_status");

export const getSettings = (): Promise<AppSettings> => invoke("get_settings");

export const addProject = (path: string): Promise<AppSettings> => invoke("add_project", { path });

export const removeProject = (path: string): Promise<AppSettings> => invoke("remove_project", { path });

export const setActiveProject = (path: string | null): Promise<AppSettings> =>
  invoke("set_active_project", { path });

export const resolveApproval = (approvalId: string, approved: boolean): Promise<void> =>
  invoke("resolve_approval", { approvalId, approved });

export const readAttachment = (path: string): Promise<Attachment> => invoke("read_attachment", { path });

export const hideSpotlight = (): Promise<void> => invoke("hide_spotlight");

export const openInMain = (payload: OpenPayload): Promise<void> => invoke("open_in_main", { payload });

export const undoChange = (id: number): Promise<string> => invoke("undo_change", { id });

export interface SetupStatus {
  ollama: boolean;
  fast_model: string;
  medium_model: string;
  fast_ok: boolean;
  medium_ok: boolean;
}

export interface PullEvent {
  model: string;
  status: string;
  percent: number | null;
}

export const setupStatus = (): Promise<SetupStatus> => invoke("setup_status");

export const pullModels = (models: string[]): Promise<void> => invoke("pull_models", { models });

export const openDownloadPage = (): Promise<void> => invoke("open_download_page");

export const onPullEvent = (cb: (ev: PullEvent) => void): Promise<UnlistenFn> =>
  listen<PullEvent>("ori://pull", (e) => cb(e.payload));

export const saveSettings = (settings: AppSettings): Promise<void> => invoke("save_settings", { settings });

export const testProvider = (provider: Provider): Promise<string> => invoke("test_provider", { provider });

export const setCompanion = (visible: boolean): Promise<void> => invoke("set_companion", { visible });

export const showMainFocus = (): Promise<void> => invoke("show_main_focus");

export const openSettingsWindow = (): Promise<void> => invoke("open_settings");

export const quitApp = (): Promise<void> => invoke("quit_app");

export const toggleSpotlight = (): Promise<void> => invoke("toggle_spotlight");
