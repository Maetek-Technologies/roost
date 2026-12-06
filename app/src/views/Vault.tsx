import { useEffect, useMemo, useRef, useState } from "react";
import type { Item } from "../api";
import DuplicatesPanel from "../components/vault/DuplicatesPanel";
import VaultDetail from "../components/vault/VaultDetail";
import VaultList from "../components/vault/VaultList";
import VaultToolbar from "../components/vault/VaultToolbar";
import { DEFAULT_FILTERS, filterItems, type VaultFilters } from "../components/vault/filter";
import "./vault.css";

/** Browse, search, filter, edit, archive/restore/delete, re-enrich. */
export type VaultProps = {
  /** Every item (content is a 500-char preview; use getItem for full text). */
  items: Item[];
  refresh: () => Promise<void>;
  onError: (e: string) => void;
};

export default function Vault({ items, refresh, onError }: VaultProps) {
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<VaultFilters>(DEFAULT_FILTERS);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [showDupes, setShowDupes] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);

  const shown = useMemo(() => filterItems(items, query, filters), [items, query, filters]);
  // Looked up in all items, so an item stays open after archiving it out of view.
  const selected = items.find((i) => i.id === selectedId);

  // Deleted (or otherwise gone) — drop the selection.
  useEffect(() => {
    if (selectedId != null && !selected) setSelectedId(null);
  }, [selectedId, selected]);

  // Picking an item closes the duplicates panel so the detail shows.
  const select = (id: number | null) => {
    setShowDupes(false);
    setSelectedId(id);
  };

  useVaultKeys({ shown, selectedId, setSelectedId: select, query, setQuery, searchRef });

  return (
    <div className={`vault ${selected || showDupes ? "has-selection" : ""}`}>
      <section className="vault-master">
        <VaultToolbar
          query={query}
          onQuery={setQuery}
          filters={filters}
          onFilters={setFilters}
          shown={shown.length}
          total={items.length}
          searchRef={searchRef}
          dupesOpen={showDupes}
          onDuplicates={() => setShowDupes(!showDupes)}
        />
        {items.length === 0 ? (
          <div className="empty">
            <p className="big">The vault is empty.</p>
            <p>Save a link or a snippet with the box above and it will show up here.</p>
          </div>
        ) : shown.length === 0 ? (
          <p className="muted vault-nomatch">
            Nothing matches.{" "}
            <button
              className="link"
              onClick={() => {
                setQuery("");
                setFilters(DEFAULT_FILTERS);
              }}
            >
              Clear search and filters
            </button>
          </p>
        ) : (
          <VaultList
            items={shown}
            selectedId={selectedId}
            onSelect={select}
            onTag={(tag) => setFilters({ ...filters, tag })}
          />
        )}
      </section>

      <section className="vault-pane">
        {showDupes ? (
          <DuplicatesPanel
            refresh={refresh}
            onError={onError}
            onClose={() => setShowDupes(false)}
            onOpen={select}
          />
        ) : selected ? (
          <VaultDetail
            key={selected.id}
            item={selected}
            refresh={refresh}
            onError={onError}
            onClose={() => setSelectedId(null)}
          />
        ) : (
          items.length > 0 && <p className="muted small vault-hint">Select an item to see it in full.</p>
        )}
      </section>
    </div>
  );
}

/** `/` focuses search, ↑/↓ move through the filtered list, Esc clears. */
function useVaultKeys({
  shown,
  selectedId,
  setSelectedId,
  query,
  setQuery,
  searchRef,
}: {
  shown: Item[];
  selectedId: number | null;
  setSelectedId: (id: number | null) => void;
  query: string;
  setQuery: (q: string) => void;
  searchRef: React.RefObject<HTMLInputElement>;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const target = e.target as HTMLElement;
      const inSearch = target === searchRef.current;
      const typing =
        !inSearch && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
      if (typing) return;

      if (e.key === "/" && !inSearch) {
        e.preventDefault();
        searchRef.current?.focus();
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        if (shown.length === 0) return;
        e.preventDefault();
        const at = shown.findIndex((i) => i.id === selectedId);
        const next =
          at === -1
            ? 0
            : Math.min(shown.length - 1, Math.max(0, at + (e.key === "ArrowDown" ? 1 : -1)));
        setSelectedId(shown[next].id);
      } else if (e.key === "Escape") {
        if (inSearch && query) setQuery("");
        else if (selectedId != null) setSelectedId(null);
        else searchRef.current?.blur();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [shown, selectedId, setSelectedId, query, setQuery, searchRef]);
}
