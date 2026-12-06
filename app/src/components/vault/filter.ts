import type { Item } from "../../api";

export type StatusFilter = "active" | "archived" | "all";

export type VaultFilters = {
  status: StatusFilter;
  dueNow: boolean;
  unenriched: boolean;
  tag: string | null;
};

export const DEFAULT_FILTERS: VaultFilters = {
  status: "active",
  dueNow: false,
  unenriched: false,
  tag: null,
};

/** Active and due at or before `now`. */
export function isDue(item: Item, now: number): boolean {
  if (item.status !== "active") return false;
  const due = Date.parse(item.due_at);
  return !Number.isNaN(due) && due <= now;
}

/**
 * Items passing every filter whose searchable text contains every word of
 * `query` (case-insensitive). Order is preserved.
 */
export function filterItems(
  items: Item[],
  query: string,
  filters: VaultFilters,
  now: number = Date.now(),
): Item[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return items.filter((item) => {
    if (filters.status !== "all" && item.status !== filters.status) return false;
    if (filters.dueNow && !isDue(item, now)) return false;
    if (filters.unenriched && item.enriched_at) return false;
    if (filters.tag && !item.tags.includes(filters.tag)) return false;
    if (words.length === 0) return true;
    const haystack = [item.title, item.summary, item.url, item.content, item.tags.join(" ")]
      .filter(Boolean)
      .join("\n")
      .toLowerCase();
    return words.every((w) => haystack.includes(w));
  });
}

/** "Rust, #async, rust ,," → ["rust", "async"]. */
export function parseTags(input: string): string[] {
  const tags = input
    .split(",")
    .map((t) => t.trim().replace(/^#+/, "").toLowerCase())
    .filter(Boolean);
  return [...new Set(tags)];
}
