import { useEffect, useState } from "react";
import {
  archiveItem,
  deleteItem,
  enrichItem,
  getItem,
  type Item,
  localDate,
  restoreItem,
  reviewItem,
  updateItem,
  type Verdict,
} from "../../api";
import { ItemLink, Tags } from "../ItemBits";
import { parseTags } from "./filter";

/** Give up waiting for `item-enriched` after this long. */
const ENRICH_TIMEOUT_MS = 2 * 60 * 1000;

type Props = {
  /** Fresh list data for the selected item (content truncated). */
  item: Item;
  refresh: () => Promise<void>;
  onError: (e: string) => void;
  onClose: () => void;
};

/**
 * Everything about one item, plus every action on it. Mount with
 * `key={item.id}` so edit/confirm state resets when the selection changes.
 */
export default function VaultDetail({ item, refresh, onError, onClose }: Props) {
  const content = useFullContent(item, onError);
  const [editing, setEditing] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const run = async (action: () => Promise<unknown>, done?: string) => {
    setBusy(true);
    try {
      await action();
      if (done) setStatus(done);
      await refresh();
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const archived = item.status === "archived";

  return (
    <article className={`card vault-detail ${archived ? "archived" : ""}`}>
      <button className="link vault-back small" onClick={onClose}>
        ← Back to list
      </button>

      {editing ? (
        <EditForm
          item={item}
          busy={busy}
          onCancel={() => setEditing(false)}
          onSave={(title, tags) =>
            run(async () => {
              await updateItem(item.id, title, tags);
              setEditing(false);
            }, "Saved.")
          }
        />
      ) : (
        <>
          <div className="card-top">
            <span className="counter">
              #{item.id} · {item.kind === "url" ? "link" : item.kind === "outline" ? "Outline doc" : "text"}
              {archived && " · archived"}
            </span>
            <button className="link small" onClick={() => setEditing(true)}>
              Edit
            </button>
          </div>
          <h2>{item.title}</h2>
          <Tags tags={item.tags} />
        </>
      )}

      {item.url && <ItemLink url={item.url} onError={onError} />}
      {item.summary && <p className="summary">{item.summary}</p>}
      {content && <pre className="vault-content">{content}</pre>}

      <dl className="vault-facts small">
        <dt>Schedule</dt>
        <dd>
          {archived
            ? "archived — not scheduled"
            : `due ${localDate(item.due_at)} · seen ${item.repetitions}× · interval ${item.interval_days.toFixed(1)}d · ease ${item.ease.toFixed(2)}`}
        </dd>
        <dt>Saved</dt>
        <dd>{localDate(item.created_at)}</dd>
        <dt>Enriched</dt>
        <dd>{item.enriched_at ? localDate(item.enriched_at) : "never"}</dd>
      </dl>

      {!archived && (
        <div className="vault-review">
          <span className="muted small">Review now</span>
          <div className="verdicts">
            {(["useful", "hard", "snooze"] as Verdict[]).map((v) => (
              <button
                key={v}
                disabled={busy}
                onClick={() => run(() => reviewItem(item.id, v), `Reviewed: ${v}.`)}
              >
                {v[0].toUpperCase() + v.slice(1)}
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="vault-actions">
        {archived ? (
          <button disabled={busy} onClick={() => run(() => restoreItem(item.id), "Restored.")}>
            Restore
          </button>
        ) : (
          <button disabled={busy} onClick={() => run(() => archiveItem(item.id), "Archived.")}>
            Archive
          </button>
        )}
        <EnrichButton item={item} onError={onError} />
        <DeleteButton busy={busy} onDelete={() => run(() => deleteItem(item.id))} />
      </div>

      {status && <p className="status">{status}</p>}
    </article>
  );
}

/**
 * Full text via getItem (list content is a preview). Refetches whenever the
 * list data for the item changes, e.g. after enrichment or an edit.
 */
function useFullContent(item: Item, onError: (e: string) => void): string | null {
  const [full, setFull] = useState<string | null>(null);
  const version = [item.title, item.tags.join(","), item.status, item.enriched_at].join("|");

  useEffect(() => {
    let alive = true;
    getItem(item.id)
      .then((it) => alive && setFull(it.content))
      .catch((e) => alive && onError(String(e)));
    return () => {
      alive = false;
    };
    // onError is a fresh closure each render; refetch only on data changes.
  }, [item.id, version]);

  return full ?? item.content;
}

function EditForm({
  item,
  busy,
  onSave,
  onCancel,
}: {
  item: Item;
  busy: boolean;
  onSave: (title: string, tags: string[]) => void;
  onCancel: () => void;
}) {
  const [title, setTitle] = useState(item.title);
  const [tags, setTags] = useState(item.tags.join(", "));
  const canSave = title.trim() !== "" && !busy;

  const save = () => canSave && onSave(title.trim(), parseTags(tags));
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") save();
    if (e.key === "Escape") onCancel();
  };

  return (
    <div className="vault-edit">
      <label className="field">
        <span className="muted small">Title</span>
        <input value={title} autoFocus onChange={(e) => setTitle(e.target.value)} onKeyDown={onKeyDown} />
      </label>
      <label className="field">
        <span className="muted small">Tags (comma-separated)</span>
        <input value={tags} onChange={(e) => setTags(e.target.value)} onKeyDown={onKeyDown} />
      </label>
      <div className="vault-actions">
        <button className="primary" disabled={!canSave} onClick={save}>
          Save
        </button>
        <button onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}

/** Shows "Enriching…" until enriched_at changes in fresh props, or a timeout. */
function EnrichButton({ item, onError }: { item: Item; onError: (e: string) => void }) {
  // The enriched_at we started from; undefined = not enriching.
  const [from, setFrom] = useState<string | null | undefined>(undefined);
  const enriching = from !== undefined;

  useEffect(() => {
    if (!enriching) return;
    if (item.enriched_at !== from) {
      setFrom(undefined);
      return;
    }
    const t = setTimeout(() => setFrom(undefined), ENRICH_TIMEOUT_MS);
    return () => clearTimeout(t);
  }, [enriching, from, item.enriched_at]);

  return (
    <button
      disabled={enriching}
      onClick={() => {
        setFrom(item.enriched_at);
        enrichItem(item.id).catch((e) => {
          setFrom(undefined);
          onError(String(e));
        });
      }}
    >
      {enriching ? "Enriching…" : item.enriched_at ? "Re-enrich" : "Enrich"}
    </button>
  );
}

/** Two-step inline confirm; never window.confirm (it blocks the webview). */
function DeleteButton({ busy, onDelete }: { busy: boolean; onDelete: () => void }) {
  const [confirming, setConfirming] = useState(false);
  if (!confirming)
    return (
      <button className="vault-danger" disabled={busy} onClick={() => setConfirming(true)}>
        Delete…
      </button>
    );
  return (
    <span className="vault-confirm">
      <span className="small">Delete permanently?</span>
      <button className="vault-danger solid" disabled={busy} onClick={onDelete}>
        Yes, delete
      </button>
      <button disabled={busy} onClick={() => setConfirming(false)}>
        No
      </button>
    </span>
  );
}
