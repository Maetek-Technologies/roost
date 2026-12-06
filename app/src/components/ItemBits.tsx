import { openUrl } from "@tauri-apps/plugin-opener";
import { useState } from "react";
import { enrichItem, type Item } from "../api";

/** A URL that opens in the default browser (webview links go nowhere). */
export function ItemLink({ url, onError }: { url: string; onError: (e: string) => void }) {
  return (
    <a
      className="url"
      href={url}
      onClick={(e) => {
        e.preventDefault();
        openUrl(url).catch((err) => onError(String(err)));
      }}
    >
      {url}
    </a>
  );
}

/**
 * Summary if there is one; enriched short snippets show their own text;
 * otherwise the text plus a way to (re)run enrichment.
 */
export function CardBody({ item, onError }: { item: Item; onError: (e: string) => void }) {
  const [enriching, setEnriching] = useState(false);
  if (item.summary) return <p className="summary">{item.summary}</p>;
  if (item.enriched_at && item.content)
    return <p className="summary snippet">{item.content}</p>;
  return (
    <>
      {item.content && <p className="summary snippet">{item.content}</p>}
      <p className="muted small">
        Not enriched yet.{" "}
        <button
          className="link"
          disabled={enriching}
          onClick={() => {
            setEnriching(true);
            enrichItem(item.id).catch((e) => {
              setEnriching(false);
              onError(String(e));
            });
          }}
        >
          {enriching ? "Enriching…" : "Enrich now"}
        </button>
      </p>
    </>
  );
}

export function Tags({ tags }: { tags: string[] }) {
  if (tags.length === 0) return null;
  return <p className="tags">{tags.map((t) => `#${t}`).join(" ")}</p>;
}
