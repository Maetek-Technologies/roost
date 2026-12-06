import { useEffect, useState } from "react";
import {
  copyText,
  type ExtensionInfo,
  exportVault,
  extensionInfo,
  forgetOutlineKey,
  getSettings,
  onOutlineSynced,
  type OutlineStatus,
  outlineStatus,
  saveOutlineKey,
  syncOutline,
  modelReport,
  type ModelReport,
  regenerateExtensionToken,
  saveSettings,
  setLoginItem,
  type Settings as SettingsT,
  type SettingsReport,
} from "../api";

export type SettingsProps = {
  onError: (e: string) => void;
};

const isEmbedder = (m: string) => m.toLowerCase().includes("embed");

export default function Settings({ onError }: SettingsProps) {
  const [report, setReport] = useState<SettingsReport | null>(null);
  const [draft, setDraft] = useState<SettingsT | null>(null);
  // undefined = checking, null = Ollama unreachable
  const [models, setModels] = useState<ModelReport | null | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);

  const load = async () => {
    try {
      const r = await getSettings();
      setReport(r);
      setDraft(r.stored);
    } catch (e) {
      onError(String(e));
    }
  };

  const checkModels = async (s?: SettingsT) => {
    setModels(undefined);
    try {
      setModels(
        await modelReport(
          s ? { host: s.ollama_host, chatModel: s.chat_model, embedModel: s.embed_model } : {},
        ),
      );
    } catch (e) {
      onError(String(e));
      setModels(null);
    }
  };

  useEffect(() => {
    load();
  }, []);

  // Re-resolve whenever the model choices change, so the "actually using"
  // note always reflects the form (host changes wait for "Check").
  useEffect(() => {
    if (draft) checkModels(draft);
  }, [draft?.chat_model, draft?.embed_model]);

  if (!report || !draft) return <p className="muted">Loading settings…</p>;

  const dirty = JSON.stringify(draft) !== JSON.stringify(report.stored);
  const set = <K extends keyof SettingsT>(key: K, value: SettingsT[K]) => {
    setDraft({ ...draft, [key]: value });
    setSaved(false);
  };
  const override = (field: keyof SettingsT) =>
    report.env_overrides.find((o) => o.field === field);

  const save = async () => {
    setSaving(true);
    try {
      const r = await saveSettings(draft);
      setReport(r);
      setDraft(r.stored);
      setSaved(true);
    } catch (e) {
      onError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const toggleLogin = async (enabled: boolean) => {
    try {
      await setLoginItem(enabled);
      setReport({ ...report, login_item: enabled });
    } catch (e) {
      onError(String(e));
    }
  };

  const chatModels = models?.installed.filter((m) => !isEmbedder(m)) ?? [];
  const embedModels = models?.installed.filter(isEmbedder) ?? [];

  return (
    <div className="settings">
      <section>
        <h3>Capture</h3>
        <Field
          label="Capture hotkey"
          hint="Press it anywhere to save what's on the clipboard. Click the box and press a key combination; clear it to turn the hotkey off."
        >
          <div className="row">
            <HotkeyInput value={draft.hotkey} onChange={(v) => set("hotkey", v)} />
            {draft.hotkey && (
              <button className="link" onClick={() => set("hotkey", "")}>
                Clear
              </button>
            )}
          </div>
        </Field>
      </section>

      <section>
        <h3>AI enrichment (Ollama)</h3>
        <Field label="Ollama host" override={override("ollama_host")} effective={report.effective.ollama_host}>
          <div className="row">
            <input
              value={draft.ollama_host}
              onChange={(e) => set("ollama_host", e.target.value)}
              spellCheck={false}
            />
            <button className="link" onClick={() => checkModels(draft)}>
              Check
            </button>
          </div>
          <ModelStatus models={models} />
        </Field>

        <Field
          label="Summary & tag model"
          hint="If this model isn't installed, roost uses the closest installed one."
          override={override("chat_model")}
          effective={report.effective.chat_model}
        >
          <ModelPicker value={draft.chat_model} options={chatModels} onChange={(v) => set("chat_model", v)} />
          <ResolvedNote wanted={draft.chat_model} used={models?.chat} models={models} kind="summaries" />
        </Field>

        <Field
          label="Embedding model"
          hint={
            models && embedModels.length === 0
              ? "No embedding model installed — duplicate detection needs one: ollama pull nomic-embed-text"
              : "Used to spot duplicates. If you switch models, existing items keep their old embeddings and won't be compared."
          }
          override={override("embed_model")}
          effective={report.effective.embed_model}
        >
          <ModelPicker value={draft.embed_model} options={embedModels} onChange={(v) => set("embed_model", v)} />
          {embedModels.length > 0 && (
            <ResolvedNote wanted={draft.embed_model} used={models?.embed} models={models} kind="embeddings" />
          )}
        </Field>

        <Field
          label="Duplicate threshold"
          hint="How similar a new capture must be to something you already have before roost asks about it. Related pages usually score 60–75%, copies of the same page 85% or more. Same-URL matches are always caught."
        >
          <div className="row">
            <input
              type="range"
              min={50}
              max={100}
              step={1}
              value={Math.round(draft.dedupe_threshold * 100)}
              onChange={(e) => set("dedupe_threshold", Number(e.target.value) / 100)}
              style={{ width: 200, padding: 0 }}
            />
            <span className="small">{Math.round(draft.dedupe_threshold * 100)}% similar</span>
          </div>
        </Field>

        <Field label="Summarize text longer than" hint="Shorter snippets are tagged but not summarized — they speak for themselves.">
          <div className="row">
            <input
              type="number"
              min={0}
              step={20}
              value={draft.min_summary_chars}
              onChange={(e) => set("min_summary_chars", Math.max(0, Number(e.target.value) || 0))}
              style={{ width: 100 }}
            />
            <span className="muted small">characters</span>
          </div>
        </Field>
      </section>

      <section>
        <h3>Reminders</h3>
        <Field label="Daily notification" hint="Once a day, when something is due.">
          <div className="row">
            <label className="check">
              <input
                type="checkbox"
                checked={draft.notify_enabled}
                onChange={(e) => set("notify_enabled", e.target.checked)}
              />
              Notify at
            </label>
            <input
              type="time"
              value={draft.notify_time}
              disabled={!draft.notify_enabled}
              onChange={(e) => set("notify_time", e.target.value)}
            />
          </div>
        </Field>
        <Field label="Launch at login" hint="Starts quietly in the menu bar. Applies immediately.">
          <label className="check">
            <input
              type="checkbox"
              checked={report.login_item}
              onChange={(e) => toggleLogin(e.target.checked)}
            />
            Open roost when I log in
          </label>
        </Field>
      </section>

      <section>
        <h3>Outline</h3>
        <Field
          label="Outline URL"
          hint="Your self-hosted Outline. Every document is imported as reference: searchable in the Vault and used to spot duplicates, but only scheduled for review if you restore it."
        >
          <input
            value={draft.outline_url}
            placeholder="https://outline.example.com"
            onChange={(e) => set("outline_url", e.target.value)}
            spellCheck={false}
          />
        </Field>
        <OutlineKey url={draft.outline_url} savedUrl={report.stored.outline_url} onError={onError} />
        <Field label="Automatic sync" hint="New and edited documents are picked up while roost is running.">
          <label className="check">
            <input
              type="checkbox"
              checked={draft.outline_auto_sync}
              onChange={(e) => set("outline_auto_sync", e.target.checked)}
            />
            Sync every hour
          </label>
        </Field>
      </section>

      <ExtensionSection onError={onError} />

      <ExportSection onError={onError} />

      <div className="settings-actions">
        <button className="primary" disabled={!dirty || saving} onClick={save}>
          {saving ? "Saving…" : "Save settings"}
        </button>
        {dirty && (
          <button className="link" onClick={() => setDraft(report.stored)}>
            Discard changes
          </button>
        )}
        {saved && !dirty && <span className="muted small">Saved.</span>}
      </div>
    </div>
  );
}

function Field({
  label,
  hint,
  override,
  effective,
  children,
}: {
  label: string;
  hint?: string;
  override?: { var: string };
  effective?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="field">
      <label>{label}</label>
      {children}
      {override && (
        <p className="small override">
          ${override.var} is set, so roost is using <code>{effective}</code> until it's unset.
        </p>
      )}
      {hint && <p className="muted small">{hint}</p>}
    </div>
  );
}

function ModelStatus({ models }: { models: ModelReport | null | undefined }) {
  if (models === undefined) return <p className="muted small">Checking Ollama…</p>;
  if (models === null)
    return <p className="small override">Ollama isn't reachable at this host. Items still save; enrichment waits.</p>;
  const n = models.installed.length;
  return (
    <p className="muted small">
      Connected — {n} model{n === 1 ? "" : "s"} installed.
    </p>
  );
}

/** Says which model roost will really use when it differs from the setting. */
function ResolvedNote({
  wanted,
  used,
  models,
  kind,
}: {
  wanted: string;
  used: string | null | undefined;
  models: ModelReport | null | undefined;
  kind: string;
}) {
  // Ollama treats "name" and "name:latest" as the same model.
  const full = (m: string) => (m.includes(":") ? m : `${m}:latest`);
  if (!models || (used && full(used) === full(wanted))) return null;
  if (!used) return <p className="small override">No installed model can do {kind}.</p>;
  return (
    <p className="small override">
      “{wanted}” isn't installed — roost is using <code>{used}</code> for {kind}.
    </p>
  );
}

/** A select of installed models, keeping the current value even if it isn't installed. */
function ModelPicker({
  value,
  options,
  onChange,
}: {
  value: string;
  options: string[];
  onChange: (v: string) => void;
}) {
  const all = options.includes(value) ? options : [value, ...options];
  return (
    <select value={value} onChange={(e) => onChange(e.target.value)}>
      {all.map((m) => (
        <option key={m} value={m}>
          {m}
          {!options.includes(m) ? " (not installed)" : ""}
        </option>
      ))}
    </select>
  );
}

const MODIFIER_CODES = new Set([
  "MetaLeft", "MetaRight", "ControlLeft", "ControlRight",
  "AltLeft", "AltRight", "ShiftLeft", "ShiftRight",
]);

/** Records a key combination as the global-shortcut format, e.g. "Command+Shift+S". */
function HotkeyInput({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false);
  return (
    <input
      className="hotkey"
      readOnly
      value={recording ? "Press a combination…" : value || "Off"}
      onFocus={() => setRecording(true)}
      onBlur={() => setRecording(false)}
      onKeyDown={(e) => {
        e.preventDefault();
        if (e.key === "Escape") return (e.target as HTMLInputElement).blur();
        if (MODIFIER_CODES.has(e.code)) return;
        const mods = [
          e.ctrlKey && "Control",
          e.altKey && "Alt",
          e.shiftKey && "Shift",
          e.metaKey && "Command",
        ].filter(Boolean);
        if (mods.length === 0) return; // a bare key would hijack normal typing
        const key = e.code.replace(/^Key|^Digit/, "");
        onChange([...mods, key].join("+"));
        (e.target as HTMLInputElement).blur();
      }}
    />
  );
}

/** Pairing token and setup steps for the browser extension. Applies immediately. */
function ExtensionSection({ onError }: { onError: (e: string) => void }) {
  const [info, setInfo] = useState<ExtensionInfo | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    extensionInfo().then(setInfo).catch((e) => onError(String(e)));
  }, []);

  if (!info) return null;

  const copy = async (what: string, text: string) => {
    try {
      await copyText(text);
      setCopied(what);
      setTimeout(() => setCopied(null), 1500);
    } catch (e) {
      onError(String(e));
    }
  };

  const regenerate = async () => {
    try {
      setInfo(await regenerateExtensionToken());
      setConfirming(false);
      setRevealed(true);
    } catch (e) {
      onError(String(e));
    }
  };

  return (
    <section>
      <h3>Browser extension</h3>
      <Field label="Status">
        {info.server_error ? (
          <p className="small override">Not available: {info.server_error}</p>
        ) : (
          <p className="muted small">Listening for the extension on 127.0.0.1:{info.port} (this Mac only).</p>
        )}
      </Field>
      <Field
        label="Pairing token"
        hint="Paste this into the extension the first time you use it. It works like a password: only the extension should have it."
      >
        <div className="row">
          <input readOnly value={revealed ? info.token : "•".repeat(24)} spellCheck={false} style={{ flex: 1 }} />
          <button className="link" onClick={() => setRevealed(!revealed)}>
            {revealed ? "Hide" : "Show"}
          </button>
          <button className="link" onClick={() => copy("token", info.token)}>
            {copied === "token" ? "Copied" : "Copy"}
          </button>
        </div>
        {confirming ? (
          <p className="small">
            The extension will stop working until you paste the new token.{" "}
            <button className="link" onClick={regenerate}>
              Make a new token
            </button>{" "}
            ·{" "}
            <button className="link" onClick={() => setConfirming(false)}>
              Keep this one
            </button>
          </p>
        ) : (
          <p className="small">
            <button className="link" onClick={() => setConfirming(true)}>
              Make a new token…
            </button>
          </p>
        )}
      </Field>
      <Field label="Install in Edge">
        <ol className="small steps">
          <li>
            Open <code>edge://extensions</code> and turn on <b>Developer mode</b>.
          </li>
          <li>
            Click <b>Load unpacked</b> and choose{" "}
            <code>{info.folder}</code>{" "}
            <button className="link" onClick={() => copy("folder", info.folder)}>
              {copied === "folder" ? "Copied" : "Copy path"}
            </button>
            . (In the file picker, ⌘⇧G lets you paste the path.)
          </li>
          <li>Pin roost to the toolbar, click it on any page, and paste the token.</li>
        </ol>
        <p className="muted small">
          Click the button or press ⌥⇧R to save a page. Right-click a page, link or selection for "Save … to roost".
          Change the shortcut at <code>edge://extensions/shortcuts</code>.
        </p>
      </Field>
    </section>
  );
}

/** API key (kept in the Keychain), sync button and last result. Applies immediately. */
function OutlineKey({ url, savedUrl, onError }: { url: string; savedUrl: string; onError: (e: string) => void }) {
  const [status, setStatus] = useState<OutlineStatus | null>(null);
  const [key, setKey] = useState("");
  const [checking, setChecking] = useState(false);
  const [who, setWho] = useState<string | null>(null);

  const load = () => outlineStatus().then(setStatus).catch((e) => onError(String(e)));
  useEffect(() => {
    load();
    const un = onOutlineSynced(load);
    return () => {
      un.then((f) => f());
    };
  }, []);

  if (!status) return null;

  const saveKey = async () => {
    setChecking(true);
    try {
      const w = await saveOutlineKey(url, key);
      setWho(`Signed in to ${w.team} as ${w.user}.`);
      setKey("");
      await load();
    } catch (e) {
      onError(String(e));
    } finally {
      setChecking(false);
    }
  };

  const forget = async () => {
    try {
      await forgetOutlineKey();
      setWho(null);
      await load();
    } catch (e) {
      onError(String(e));
    }
  };

  const sync = async () => {
    setStatus({ ...status, syncing: true });
    try {
      await syncOutline();
    } catch (e) {
      onError(String(e));
    }
    await load();
  };

  const last = status.last_sync;
  const urlUnsaved = url.trim() !== savedUrl.trim();

  return (
    <>
      <Field
        label="API key"
        hint="Create one in Outline under Settings → API & Apps. roost keeps it in your macOS Keychain, not in the vault."
      >
        {status.has_key ? (
          <p className="small">
            Saved in the Keychain. {who}{" "}
            <button className="link" onClick={forget}>
              Remove
            </button>
          </p>
        ) : (
          <div className="row">
            <input
              type="password"
              value={key}
              placeholder="ol_api_…"
              onChange={(e) => setKey(e.target.value)}
              spellCheck={false}
              style={{ flex: 1 }}
            />
            <button className="link" disabled={!key.trim() || !url.trim() || checking} onClick={saveKey}>
              {checking ? "Checking…" : "Check & save"}
            </button>
          </div>
        )}
      </Field>
      <Field label="Sync">
        <div className="row">
          <button
            className="primary"
            disabled={!status.has_key || !savedUrl.trim() || urlUnsaved || status.syncing}
            onClick={sync}
          >
            {status.syncing ? "Syncing…" : "Sync now"}
          </button>
          {urlUnsaved && <span className="muted small">Save settings first.</span>}
        </div>
        {last ? (
          <p className={`small ${last.error ? "override" : "muted"}`}>
            Last sync {new Date(last.at).toLocaleString()}: {last.added} added, {last.updated} updated, {last.linked}{" "}
            linked to items you'd saved, {last.unchanged} unchanged.
            {last.error && <> Stopped early: {last.error}</>}
          </p>
        ) : (
          <p className="muted small">Not synced yet. The first sync imports everything, which can take a minute.</p>
        )}
      </Field>
    </>
  );
}

function ExportSection({ onError }: { onError: (e: string) => void }) {
  const [done, setDone] = useState<string | null>(null);
  const run = async (format: "json" | "markdown") => {
    try {
      setDone(`Exported to ${await exportVault(format)}`);
    } catch (e) {
      onError(String(e));
    }
  };
  return (
    <section>
      <h3>Export</h3>
      <Field
        label="Export everything"
        hint="Every item, archived ones included, saved to your Downloads folder. Markdown makes one file per item with its summary, tags and source; JSON has everything in one file."
      >
        <div className="row">
          <button className="link" onClick={() => run("markdown")}>
            Export Markdown
          </button>
          <button className="link" onClick={() => run("json")}>
            Export JSON
          </button>
        </div>
        {done && <p className="muted small">{done}</p>}
      </Field>
    </section>
  );
}
