import { useEffect, useState } from "react";
import { type Item, localDate, reviewItem, type Verdict } from "../api";
import { CardBody, ItemLink, Tags } from "../components/ItemBits";

const VERDICT_LABEL: Record<Verdict, string> = {
  useful: "useful — interval grows",
  hard: "hard — interval shortens",
  snooze: "snoozed until tomorrow",
  dead: "archived — summary kept",
};

type Props = {
  due: Item[];
  all: Item[];
  loading: boolean;
  refresh: () => Promise<void>;
  onError: (e: string) => void;
};

export default function Review({ due, all, loading, refresh, onError }: Props) {
  const [index, setIndex] = useState(0);
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    if (index >= due.length && index !== 0) setIndex(0);
  }, [due, index]);

  const item: Item | undefined = due[index] ?? due[0];

  const review = async (verdict: Verdict) => {
    if (!item) return;
    try {
      await reviewItem(item.id, verdict);
      setStatus(`#${item.id} marked ${VERDICT_LABEL[verdict]}`);
      // Every verdict moves the item out of the due list, so the next card
      // slides into the current index — don't advance, just keep it in range.
      await refresh();
    } catch (e) {
      onError(String(e));
    }
  };

  const upcoming = all
    .filter((i) => i.status === "active")
    .sort((a, b) => a.due_at.localeCompare(b.due_at))
    .slice(0, 12);

  return (
    <div className="columns">
      <section className="deck">
        {loading && <p className="muted">Loading vault…</p>}

        {!loading && due.length === 0 && (
          <div className="empty">
            <p className="big">The roost is quiet.</p>
            <p>
              Nothing is due for review right now. Save something with the box
              above, or with your capture hotkey — it will come back on a schedule.
            </p>
            <p className="muted small">
              Review verdicts reschedule items: “useful” pushes the next review
              further out, “dead” archives the item.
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
                seen {item.repetitions}× · interval {item.interval_days.toFixed(1)}d
              </span>
            </div>
            <h2>{item.title}</h2>
            {item.url && <ItemLink url={item.url} onError={onError} />}
            <CardBody item={item} onError={onError} />
            <Tags tags={item.tags} />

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
        {upcoming.length === 0 && <p className="muted small">Nothing scheduled yet.</p>}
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
  );
}
