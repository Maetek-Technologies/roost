import type { RefObject } from "react";
import type { StatusFilter, VaultFilters } from "./filter";

type Props = {
  query: string;
  onQuery: (q: string) => void;
  filters: VaultFilters;
  onFilters: (f: VaultFilters) => void;
  shown: number;
  total: number;
  searchRef: RefObject<HTMLInputElement>;
  dupesOpen: boolean;
  onDuplicates: () => void;
};

/** Search box, status/due/unenriched filters, active tag chip, and count. */
export default function VaultToolbar({
  query,
  onQuery,
  filters,
  onFilters,
  shown,
  total,
  searchRef,
  dupesOpen,
  onDuplicates,
}: Props) {
  const set = (patch: Partial<VaultFilters>) => onFilters({ ...filters, ...patch });

  return (
    <div className="vault-toolbar">
      <div className="field vault-search">
        <input
          ref={searchRef}
          type="search"
          placeholder="Search title, summary, tags, text…  ( / )"
          value={query}
          onChange={(e) => onQuery(e.target.value)}
        />
      </div>
      <div className="vault-filters">
        <div className="field">
          <select
            value={filters.status}
            onChange={(e) => set({ status: e.target.value as StatusFilter })}
            aria-label="Status"
          >
            <option value="active">Active</option>
            <option value="archived">Archived</option>
            <option value="all">All</option>
          </select>
        </div>
        <Toggle on={filters.dueNow} onClick={() => set({ dueNow: !filters.dueNow })}>
          Due now
        </Toggle>
        <Toggle on={filters.unenriched} onClick={() => set({ unenriched: !filters.unenriched })}>
          Unenriched
        </Toggle>
        {filters.tag && (
          <button className="vault-chip" onClick={() => set({ tag: null })} title="Remove tag filter">
            #{filters.tag} <span aria-hidden>×</span>
          </button>
        )}
        <Toggle on={dupesOpen} onClick={onDuplicates}>
          Duplicates
        </Toggle>
        <span className="muted small vault-count">
          {shown} of {total}
        </span>
      </div>
    </div>
  );
}

function Toggle({
  on,
  onClick,
  children,
}: {
  on: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button className={`vault-toggle ${on ? "on" : ""}`} aria-pressed={on} onClick={onClick}>
      {children}
    </button>
  );
}
