import { useEffect, useState } from "react";
import {
  archiveItem,
  dismissDuplicate,
  type DuplicatePair,
  findDuplicates,
  type Item,
  localDate,
  matchReason,
} from "../../api";

type Props = {
  refresh: () => Promise<void>;
  onError: (e: string) => void;
  /** Open an item in the detail pane (closes this panel). */
  onOpen: (id: number) => void;
  onClose: () => void;
};

const pairKey = (p: DuplicatePair) => `${p.a.id}-${p.b.id}`;

/** Likely duplicates among active items: archive one side, or dismiss the pair. */
export default function DuplicatesPanel({ refresh, onError, onOpen, onClose }: Props) {
  const [pairs, setPairs] = useState<DuplicatePair[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = async () => {
    try {
      setPairs(await findDuplicates());
    } catch (e) {
      onError(String(e));
      setPairs([]);
    }
  };

  useEffect(() => {
    load();
  }, []);

  const act = async (p: DuplicatePair, f: () => Promise<void>) => {
    setBusy(pairKey(p));
    try {
      await f();
      await load(); // archiving can settle other pairs too
      await refresh();
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="dupes">
      <div className="dupes-head">
        <h3>Possible duplicates</h3>
        <button className="link" onClick={onClose}>
          Close
        </button>
      </div>
      {pairs === null ? (
        <p className="muted small">Checking… (items that haven't been embedded yet are embedded first)</p>
      ) : pairs.length === 0 ? (
        <p className="muted small">
          No duplicates found. Items count as duplicates when they share a URL or are at least as similar as the
          threshold in Settings.
        </p>
      ) : (
        <ul className="dupes-list">
          {pairs.map((p) => (
            <li key={pairKey(p)} className="dupes-pair">
              <div className="dupes-reason">{matchReason(p)}</div>
              {[p.a, p.b].map((item) => (
                <DupeSide
                  key={item.id}
                  item={item}
                  disabled={busy !== null}
                  onOpen={() => onOpen(item.id)}
                  onArchive={() => act(p, () => archiveItem(item.id))}
                />
              ))}
              <button
                className="link small"
                disabled={busy !== null}
                onClick={() => act(p, () => dismissDuplicate(p.a.id, p.b.id))}
              >
                Not duplicates
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function DupeSide({
  item,
  disabled,
  onOpen,
  onArchive,
}: {
  item: Item;
  disabled: boolean;
  onOpen: () => void;
  onArchive: () => void;
}) {
  const blurb = item.summary ?? item.content ?? "";
  return (
    <div className="dupes-side">
      <div className="dupes-side-main">
        <button className="dupes-title" onClick={onOpen} title="Open in the vault">
          #{item.id} {item.title}
        </button>
        <div className="muted small">
          saved {localDate(item.created_at)}
          {item.url ? ` · ${item.url}` : ""}
        </div>
        {blurb && <p className="dupes-blurb small">{blurb.slice(0, 200)}</p>}
      </div>
      <button className="dupes-archive" disabled={disabled} onClick={onArchive}>
        Archive
      </button>
    </div>
  );
}
