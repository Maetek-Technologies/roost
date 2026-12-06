import { useEffect, useState } from "react";
import { addItem, bumpItem, checkUrl, type Duplicate, matchReason, type OnDuplicate } from "../api";

/**
 * Paste a URL or text and save it. URLs are fetched before the promise
 * resolves; enrichment continues in the background. If it matches
 * something already saved, asks what to do instead of saving.
 */
export default function AddBox({
  onAdded,
  onError,
}: {
  onAdded: () => Promise<void>;
  onError: (e: string) => void;
}) {
  const [value, setValue] = useState("");
  const [title, setTitle] = useState("");
  const [saving, setSaving] = useState(false);
  const [last, setLast] = useState<string | null>(null);
  const [duplicate, setDuplicate] = useState<Duplicate | null>(null);

  const isUrl = /^https?:\/\/\S+$/.test(value.trim());
  const multiline = value.includes("\n");

  // Warn about a URL you already have as soon as it's pasted, before saving.
  useEffect(() => {
    if (!isUrl) return;
    let current = true;
    const t = setTimeout(() => {
      checkUrl(value)
        .then((d) => current && d && setDuplicate(d))
        .catch(() => {}); // the save-time check still runs
    }, 200);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [value, isUrl]);

  const done = async (message: string) => {
    setLast(message);
    setValue("");
    setTitle("");
    setDuplicate(null);
    await onAdded();
  };

  const save = async (onDuplicate: OnDuplicate = "report") => {
    if (!value.trim() || saving) return;
    setSaving(true);
    try {
      const r = await addItem(value, title.trim() || undefined, onDuplicate);
      if (r.status === "duplicate") setDuplicate(r.duplicate);
      else if (r.status === "bumped") await done(`#${r.duplicate.item.id} is due for review now.`);
      else await done(`Saved #${r.item.id} — ${r.item.title}`);
    } catch (e) {
      onError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const bump = async () => {
    if (!duplicate) return;
    setSaving(true);
    try {
      await bumpItem(duplicate.item.id);
      await done(`#${duplicate.item.id} is due for review now.`);
    } catch (e) {
      onError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      className="addbox"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <textarea
        rows={multiline ? 4 : 1}
        placeholder="Paste a URL or a snippet to save…  (⌘↩ to save)"
        value={value}
        onChange={(e) => {
          setValue(e.target.value);
          setDuplicate(null);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || (!multiline && !e.shiftKey))) {
            e.preventDefault();
            save();
          }
        }}
      />
      {value.trim() && !isUrl && (
        <input
          className="addbox-title"
          placeholder="Title (optional — defaults to the first line)"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
        />
      )}
      <button type="submit" disabled={!value.trim() || saving || !!duplicate}>
        {saving ? (isUrl ? "Fetching…" : "Saving…") : "Save"}
      </button>
      {duplicate && (
        <div className="addbox-dupe" role="alert">
          <span>
            Already in your vault ({matchReason(duplicate)}
            {duplicate.item.status === "archived" ? ", archived" : ""}):{" "}
            <strong>
              #{duplicate.item.id} {duplicate.item.title}
            </strong>
          </span>
          <span className="addbox-dupe-actions">
            <button type="button" className="primary" disabled={saving} onClick={bump}>
              Review it again
            </button>
            <button type="button" disabled={saving} onClick={() => save("save")}>
              Save anyway
            </button>
            <button
              type="button"
              className="link"
              disabled={saving}
              onClick={() => {
                setDuplicate(null);
                setValue("");
                setTitle("");
              }}
            >
              Cancel
            </button>
          </span>
        </div>
      )}
      {last && !value && <span className="muted small addbox-last">{last}</span>}
    </form>
  );
}
