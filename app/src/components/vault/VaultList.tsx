import { useEffect, useRef } from "react";
import { type Item, localDate } from "../../api";
import { isDue } from "./filter";

type Props = {
  items: Item[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onTag: (tag: string) => void;
};

/** The filtered items, one row each; keeps the selected row in view. */
export default function VaultList({ items, selectedId, onSelect, onTag }: Props) {
  const listRef = useRef<HTMLUListElement>(null);

  useEffect(() => {
    if (selectedId == null) return;
    listRef.current
      ?.querySelector(`[data-id="${selectedId}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  const now = Date.now();
  return (
    <ul className="vault-list" ref={listRef}>
      {items.map((item) => (
        <li
          key={item.id}
          data-id={item.id}
          className={[
            "vault-row",
            item.id === selectedId && "selected",
            item.status === "archived" && "archived",
          ]
            .filter(Boolean)
            .join(" ")}
          onClick={() => onSelect(item.id)}
        >
          <div className="vault-row-top">
            <span
              className="vault-kind"
              title={item.kind === "url" ? "Link" : item.kind === "outline" ? "Outline doc" : "Text"}
            >
              {item.kind === "url" ? "url" : item.kind === "outline" ? "doc" : "txt"}
            </span>
            <span className="vault-row-title">{item.title}</span>
          </div>
          <div className="vault-row-meta small">
            {item.status === "archived" ? (
              <span className="muted">archived</span>
            ) : (
              <span className={isDue(item, now) ? "vault-due" : "muted"}>
                due {localDate(item.due_at)}
              </span>
            )}
            {!item.enriched_at && <span className="vault-flag">unenriched</span>}
            {item.tags.map((t) => (
              <button
                key={t}
                className="vault-tag"
                onClick={(e) => {
                  e.stopPropagation();
                  onTag(t);
                }}
              >
                #{t}
              </button>
            ))}
          </div>
        </li>
      ))}
    </ul>
  );
}
