import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useState } from "react";
import { type Item, listAll, listDue, onItemEnriched, onVaultChanged } from "./api";

/**
 * The vault as the UI sees it. Reloads on mount, when the window regains
 * focus (things fall due; the CLI writes), when background enrichment
 * finishes, and when the backend reports a change (hotkey capture).
 */
export function useVault() {
  const [due, setDue] = useState<Item[]>([]);
  const [all, setAll] = useState<Item[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [d, a] = await Promise.all([listDue(), listAll()]);
      setDue(d);
      setAll(a);
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    refresh();
    const subs = [
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) refresh();
      }),
      onItemEnriched(() => refresh()),
      onVaultChanged(() => refresh()),
    ];
    return () => {
      subs.forEach((p) => p.then((unlisten) => unlisten()));
    };
  }, [refresh]);

  return { due, all, loading, error, setError, refresh };
}
