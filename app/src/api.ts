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
  /** Where an imported item came from, e.g. "outline:<doc id>". */
  source_id: string | null;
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
  /** Cosine similarity (0.5–1) at which a capture counts as a duplicate. */
  dedupe_threshold: number;
  /** Self-hosted Outline base URL; "" = not set up. */
  outline_url: string;
  /** Sync Outline hourly while the app runs. */
  outline_auto_sync: boolean;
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

export type MatchKind = "url" | "similar";

/** An existing item that a capture duplicates (content is a preview). */
export type Duplicate = { item: Item; kind: MatchKind; similarity: number };

/** Two items already in the vault that look like duplicates; a is older. */
export type DuplicatePair = { a: Item; b: Item; kind: MatchKind; similarity: number };

/**
 * report: save nothing and return the match (default) · bump: bring the
 * existing item back for review instead · save: skip the check.
 */
export type OnDuplicate = "report" | "bump" | "save";

export type AddResult =
  | { status: "saved"; item: Item }
  | { status: "bumped"; duplicate: Duplicate }
  | { status: "duplicate"; duplicate: Duplicate };

/**
 * Save a URL or text, checking for duplicates (same URL, or similar
 * content). Resolves once saved (URLs are fetched first); AI enrichment
 * continues in the background and fires `item-enriched` when done.
 */
export const addItem = (value: string, title?: string, onDuplicate: OnDuplicate = "report") =>
  invoke<AddResult>("add_item", { value, title: title ?? null, onDuplicate });

/** An existing item with the same URL as `value`, if it's a URL (instant, no fetch). */
export const checkUrl = (value: string) => invoke<Duplicate | null>("check_url", { value });

/** Make an item active and due now. */
export const bumpItem = (id: number) => invoke<Item>("bump_item", { id });

/** Likely duplicates in the vault (embeds un-embedded items first, so it can take a moment). */
export const findDuplicates = () => invoke<DuplicatePair[]>("find_duplicates");

/** Stop listing two items as duplicates. */
export const dismissDuplicate = (a: number, b: number) =>
  invoke<void>("dismiss_duplicate", { a, b });

/** "same URL" / "93% similar". */
export const matchReason = (d: { kind: MatchKind; similarity: number }) =>
  d.kind === "url" ? "same URL" : `${Math.round(d.similarity * 100)}% similar`;

export const updateItem = (id: number, title: string, tags: string[]) =>
  invoke<Item>("update_item", { id, title, tags });

export const archiveItem = (id: number) => invoke<void>("archive_item", { id });
export const restoreItem = (id: number) => invoke<void>("restore_item", { id });
/** Permanent. Prefer archive unless the user explicitly deletes. */
export const deleteItem = (id: number) => invoke<void>("delete_item", { id });

/** Re-run enrichment in the background; fires `item-enriched` when done. */
export const enrichItem = (id: number) => invoke<void>("enrich_item", { id });

/** Queue several items for enrichment (one runs at a time). */
export const enrichItems = (ids: number[]) => invoke<void>("enrich_items", { ids });
/** How many items are queued for enrichment. */
export const enrichPending = () => invoke<number>("enrich_pending");
/** Make items active (due as scheduled); never-enriched ones get enriched. */
export const restoreItems = (ids: number[]) => invoke<void>("restore_items", { ids });
export const archiveItems = (ids: number[]) => invoke<void>("archive_items", { ids });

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

// ---- browser extension

export type ExtensionInfo = {
  port: number;
  /** null while the local server is listening. */
  server_error: string | null;
  token: string;
  /** Folder to pick in edge://extensions → Load unpacked. */
  folder: string;
};

export const extensionInfo = () => invoke<ExtensionInfo>("extension_info");
/** New token; the extension has to be paired again. */
export const regenerateExtensionToken = () => invoke<ExtensionInfo>("regenerate_extension_token");
export const copyText = (text: string) => invoke<void>("copy_text", { text });

// ---- Outline

export type OutlineSyncReport = {
  at: string;
  added: number;
  updated: number;
  linked: number;
  unchanged: number;
  /** Set if the sync stopped partway. */
  error: string | null;
};

export type OutlineStatus = {
  /** An API key is saved in the Keychain. */
  has_key: boolean;
  syncing: boolean;
  last_sync: OutlineSyncReport | null;
};

export const outlineStatus = () => invoke<OutlineStatus>("outline_status");
/** Checks the key against `url`, then saves it to the Keychain. */
export const saveOutlineKey = (url: string, key: string) =>
  invoke<{ user: string; team: string }>("save_outline_key", { url, key });
export const forgetOutlineKey = () => invoke<void>("forget_outline_key");
/** Import new/edited docs now (as archived reference items). */
export const syncOutline = () => invoke<OutlineSyncReport>("sync_outline");
export const onOutlineSynced = (f: () => void): Promise<UnlistenFn> =>
  listen("outline-synced", () => f());

// ---- export

/** Writes to ~/Downloads (a .json file or a folder of .md files), shows it in Finder, returns the path. */
export const exportVault = (format: "json" | "markdown") => invoke<string>("export_vault", { format });

// ---- events

/** pending: items still queued for enrichment after this one. */
export type EnrichedEvent = { id: number; ok: boolean; pending: number };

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
