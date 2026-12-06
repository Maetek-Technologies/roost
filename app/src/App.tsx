import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useState } from "react";

type Item = {
  id: number;
  title: string;
  url: string | null;
  /** A preview (first 500 chars) in list results. */
  content: string | null;
  summary: string | null;
  enriched_at: string | null;
  tags: string[];
  status: string;
  due_at: string;
  interval_days: number;
  repetitions: number;
};

type Verdict = "useful" | "hard" | "snooze" | "dead";

const VERDICT_LABEL: Record<Verdict, string> = {
  useful: "useful — interval grows",
  hard: "hard — interval shortens",
  snooze: "snoozed until tomorrow",
  dead: "archived — summary kept",
};

export default function App() {
  const [due, setDue] = useState<Item[]>([]);
  const [vault, setVault] = useState<Item[]>([]);
  const [index, setIndex] = useState(0);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  const refresh = async () => {
    try {
      const [d, a] = await Promise.all([
        invoke<Item[]>("list_due"),
        invoke<Item[]>("list_all"),
      ]);
      setDue(d);
      setVault(a);
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    refresh();
    // Items fall due (and the CLI adds things) while the window sits idle;
    // reload whenever it comes back into focus.
    const unlisten = getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      if (focused) refresh();
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (index >= due.length && index !== 0) setIndex(0);
  }, [due, index]);

  const current: Item | undefined = due[index] ?? due[0];

  const review = async (verdict: Verdict) => {
    const item = current;
    if (!item) return;
    try {
      await invoke("review_item", { id: item.id, outcome: verdict });
      setStatus(`#${item.id} marked ${VERDICT_LABEL[verdict]}`);
      // Every verdict moves the item out of the due list, so the next card
      // slides into the current index — don't advance, just keep it in range.
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  const item = current;
  const activeCount = vault.filter((i) => i.status === "active").length;
  const archivedCount = vault.length - activeCount;
  const upcoming = vault
    .filter((i) => i.status === "active")
    .slice()
    .sort((a, b) => a.due_at.localeCompare(b.due_at))
    .slice(0, 12);

  return (
    <main>
      <header>
        <div className="brand">
          <h1>Roost</h1>
          <span className="tagline">your dev knowledge, coming back to you</span>
        </div>
        <div className="stats">
          <span>
            <strong>{due.length}</strong> due today
          </span>
          <span>
            <strong>{activeCount}</strong> in vault
          </span>
          <span className="muted">
            <strong>{archivedCount}</strong> archived
          </span>
        </div>
      </header>

      {error && <p className="error">{error}</p>}

      <div className="columns">
        <section className="deck">
          {loading && <p className="muted">Loading vault…</p>}

          {!loading && !error && due.length === 0 && (
            <div className="empty">
              <p className="big">The roost is quiet.</p>
              <p>
                Nothing is due for review right now. Save something with{" "}
                <code>roost add &lt;url&gt;</code> in your terminal — it will
                come back on a schedule.
              </p>
              <p className="muted small">
                Review verdicts reschedule items: “useful” pushes the next
                review further out, “dead” archives the item.
              </p>
            </div>
          )}

          {item && (
            <article className="card">
              <div className="card-top">
                <span className="counter">
                  card {due.indexOf(item) + 1} of {due.length}
                </span>
                <span className="muted small">
                  seen {item.repetitions}× · interval{" "}
                  {item.interval_days.toFixed(1)}d
                </span>
              </div>
              <h2>{item.title}</h2>
              {item.url && (
                <a
                  className="url"
                  href={item.url}
                  onClick={(e) => {
                    e.preventDefault();
                    openUrl(item.url!).catch((err) => setError(String(err)));
                  }}
                >
                  {item.url}
                </a>
              )}
              <CardBody item={item} />
              {item.tags.length > 0 && (
                <p className="tags">{item.tags.map((t) => `#${t}`).join(" ")}</p>
              )}

              <div className="verdicts">
                <button onClick={() => review("useful")}>
                  Useful <small>pushes out</small>
                </button>
                <button onClick={() => review("hard")}>
                  Hard <small>shortens</small>
                </button>
                <button onClick={() => review("snooze")}>
                  Snooze <small>tomorrow</small>
                </button>
                <button className="dead" onClick={() => review("dead")}>
                  Dead <small>archive</small>
                </button>
              </div>
            </article>
          )}

          {status && <p className="status">{status}</p>}
        </section>

        <aside className="upnext">
          <h3>Up next</h3>
          {upcoming.length === 0 && (
            <p className="muted small">Nothing scheduled yet.</p>
          )}
          <ul>
            {upcoming.map((i) => (
              <li key={i.id} title={i.url ?? undefined}>
                <span className="upnext-title">{i.title}</span>
                <span className="muted small">
                  {localDate(i.due_at)}
                  {i.interval_days > 0 && ` · every ${i.interval_days.toFixed(0)}d`}
                </span>
              </li>
            ))}
          </ul>
        </aside>
      </div>
    </main>
  );
}
/** Summary if there is one; short snippets show their own text; otherwise say why. */
function CardBody({ item }: { item: Item }) {
  if (item.summary) return <p className="summary">{item.summary}</p>;
  if (item.enriched_at && item.content)
    return <p className="summary snippet">{item.content}</p>;
  return (
    <>
      {item.content && <p className="summary snippet">{item.content}</p>}
      <p className="muted small">
        Not enriched yet — Ollama wasn’t reachable. Run <code>roost enrich</code> to
        retry.
      </p>
    </>
  );
}

/** Stored timestamps are UTC; show the local calendar date. */
function localDate(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso.slice(0, 10) : d.toLocaleDateString();
}
