import { useState } from "react";
import AddBox from "./components/AddBox";
import { useVault } from "./useVault";
import Review from "./views/Review";
import Settings from "./views/Settings";
import Vault from "./views/Vault";

type Tab = "review" | "vault" | "settings";

export default function App() {
  const { due, all, loading, error, setError, refresh } = useVault();
  const [tab, setTab] = useState<Tab>("review");
  const onError = (e: string) => setError(e);

  const activeCount = all.filter((i) => i.status === "active").length;
  const archivedCount = all.length - activeCount;

  return (
    <main>
      <header>
        <div className="brand">
          <h1>Roost</h1>
          <nav className="tabs">
            <TabButton tab="review" current={tab} onSelect={setTab}>
              Review{due.length > 0 && <span className="badge">{due.length}</span>}
            </TabButton>
            <TabButton tab="vault" current={tab} onSelect={setTab}>
              Vault
            </TabButton>
            <TabButton tab="settings" current={tab} onSelect={setTab}>
              Settings
            </TabButton>
          </nav>
        </div>
        <div className="stats">
          <span>
            <strong>{due.length}</strong> due
          </span>
          <span>
            <strong>{activeCount}</strong> active
          </span>
          <span className="muted">
            <strong>{archivedCount}</strong> archived
          </span>
        </div>
      </header>

      {tab !== "settings" && <AddBox onAdded={refresh} onError={onError} />}

      {error && (
        <p className="error" onClick={() => setError(null)} title="Dismiss">
          {error}
        </p>
      )}

      {tab === "review" && (
        <Review due={due} all={all} loading={loading} refresh={refresh} onError={onError} />
      )}
      {tab === "vault" && <Vault items={all} refresh={refresh} onError={onError} />}
      {tab === "settings" && <Settings onError={onError} />}
    </main>
  );
}

function TabButton({
  tab,
  current,
  onSelect,
  children,
}: {
  tab: Tab;
  current: Tab;
  onSelect: (t: Tab) => void;
  children: React.ReactNode;
}) {
  return (
    <button
      className={`tab ${tab === current ? "active" : ""}`}
      onClick={() => onSelect(tab)}
    >
      {children}
    </button>
  );
}
