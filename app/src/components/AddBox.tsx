import { useState } from "react";
import { addItem } from "../api";

/**
 * Paste a URL or text and save it. URLs are fetched before the promise
 * resolves; enrichment continues in the background.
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

  const isUrl = /^https?:\/\/\S+$/.test(value.trim());
  const multiline = value.includes("\n");

  const save = async () => {
    if (!value.trim() || saving) return;
    setSaving(true);
    try {
      const item = await addItem(value, title.trim() || undefined);
      setLast(`Saved #${item.id} — ${item.title}`);
      setValue("");
      setTitle("");
      await onAdded();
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
        onChange={(e) => setValue(e.target.value)}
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
      <button type="submit" disabled={!value.trim() || saving}>
        {saving ? (isUrl ? "Fetching…" : "Saving…") : "Save"}
      </button>
      {last && !value && <span className="muted small addbox-last">{last}</span>}
    </form>
  );
}
