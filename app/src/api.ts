// Typed wrappers for every Tauri command and event. The frontend talks to
// the backend only through this file; keep it in sync with src-tauri/src/lib.rs.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Item = {
  id: number;
  kind: "url" | "text" | string;
  title: string;
  url: string | null;
  /** Full text from getItem(); a 500-char preview in list results. */
  content: string | null;
  summary: string | null;
  tags: string[];
  status: "active" | "archived" | string;
  created_at: string;
  due_at: string;
  /** Last successful AI enrichment; null = never enriched. */
  enriched_at: string | null;
  interval_days: number;
  ease: number;
  repetitions: number;
};

export type Verdict = "useful" | "hard" | "snooze" | "dead";

export type Settings = {
  ollama_host: string;
  chat_model: string;
  embed_model: string;
  min_summary_chars: number;
  notify_enabled: boolean;
  notify_time: string;
  hotkey: string;
};

export type SettingsReport = {
  /** What's saved in the vault — what the settings form edits. */
  stored: Settings;
  /** What roost actually runs with (stored + env overrides). */
  effective: Settings;
  /** Settings fields currently overridden by an environment variable. */
  env_overrides: { field: keyof Settings; var: string }[];
  /** Whether roost is registered as a login item (OS state, not stored). */
  login_item: boolean;
};

// ---- items

export const listDue = () => invoke<Item[]>("list_due");
export const listAll = () => invoke<Item[]>("list_all");
export const getItem = (id: number) => invoke<Item>("get_item", { id });

export const reviewItem = (id: number, outcome: Verdict) =>
  invoke<void>("review_item", { id, outcome });

/**
 * Save a URL or text. Resolves once the item is saved (URLs are fetched
 * first); AI enrichment continues in the background and fires
 * `item-enriched` when done.
 */
export const addItem = (value: string, title?: string) =>
  invoke<Item>("add_item", { value, title: title ?? null });

export const updateItem = (id: number, title: string, tags: string[]) =>
  invoke<Item>("update_item", { id, title, tags });

export const archiveItem = (id: number) => invoke<void>("archive_item", { id });
export const restoreItem = (id: number) => invoke<void>("restore_item", { id });
/** Permanent. Prefer archive unless the user explicitly deletes. */
export const deleteItem = (id: number) => invoke<void>("delete_item", { id });

/** Re-run enrichment in the background; fires `item-enriched` when done. */
export const enrichItem = (id: number) => invoke<void>("enrich_item", { id });

// ---- settings

export const getSettings = () => invoke<SettingsReport>("get_settings");
/** Validates, saves, and applies (e.g. re-registers the hotkey). */
export const saveSettings = (settings: Settings) =>
  invoke<SettingsReport>("save_settings", { settings });
export const setLoginItem = (enabled: boolean) =>
  invoke<void>("set_login_item", { enabled });
export type ModelReport = {
  installed: string[];
  /** Model actually used for summaries/tags (null: none suitable installed). */
  chat: string | null;
  /** Model actually used for embeddings (null: none installed). */
  embed: string | null;
};

/**
 * Installed models and which ones roost would actually use, previewing the
 * given (possibly unsaved) host/models. null if Ollama is unreachable.
 */
export const modelReport = (opts: { host?: string; chatModel?: string; embedModel?: string } = {}) =>
  invoke<ModelReport | null>("model_report", {
    host: opts.host ?? null,
    chatModel: opts.chatModel ?? null,
    embedModel: opts.embedModel ?? null,
  });

// ---- events

export type EnrichedEvent = { id: number; ok: boolean };

/** Background enrichment finished (ok=false: Ollama unreachable). */
export const onItemEnriched = (f: (e: EnrichedEvent) => void): Promise<UnlistenFn> =>
  listen<EnrichedEvent>("item-enriched", (e) => f(e.payload));

/** Something changed the vault from the backend (hotkey capture, etc.). */
export const onVaultChanged = (f: () => void): Promise<UnlistenFn> =>
  listen("vault-changed", () => f());

// ---- formatting helpers

/** Stored timestamps are UTC; show the local calendar date. */
export function localDate(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso.slice(0, 10) : d.toLocaleDateString();
}
