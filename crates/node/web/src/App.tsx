import { useEffect, useState } from "react";
import {
  HardDrive,
  ArrowLeftRight,
  Users,
  FolderOpen,
  Settings as SettingsIcon,
  Shield,
  KeyRound,
} from "lucide-react";
import { getToken, setToken, api } from "./api";
import { Button, Card, Input } from "./ui";
import GamesPage from "./pages/GamesPage";
import TransfersPage from "./pages/TransfersPage";
import PeersPage from "./pages/PeersPage";
import FoldersPage from "./pages/FoldersPage";
import SettingsPage from "./pages/SettingsPage";

type Page = "games" | "transfers" | "peers" | "folders" | "settings";

const NAV: { id: Page; label: string; icon: React.ReactNode }[] = [
  { id: "games", label: "Games", icon: <HardDrive size={18} /> },
  { id: "transfers", label: "Transfers", icon: <ArrowLeftRight size={18} /> },
  { id: "peers", label: "Peers", icon: <Users size={18} /> },
  { id: "folders", label: "Folders", icon: <FolderOpen size={18} /> },
  { id: "settings", label: "Settings", icon: <SettingsIcon size={18} /> },
];

export default function App() {
  const [authed, setAuthed] = useState(false);
  const [page, setPage] = useState<Page>("games");

  useEffect(() => {
    if (!getToken()) return;
    api
      .settings()
      .then(() => setAuthed(true))
      .catch(() => setAuthed(false));
  }, []);

  if (!authed) {
    return <TokenGate onAuthed={() => setAuthed(true)} />;
  }

  return (
    <div className="flex h-full">
      <aside className="flex w-60 shrink-0 flex-col border-r border-vault-border bg-vault-panel">
        <div className="flex items-center gap-2 px-5 py-5">
          <Shield className="text-vault-accent" size={22} />
          <span className="text-lg font-semibold">XandVault</span>
        </div>
        <nav className="flex flex-col gap-1 px-3">
          {NAV.map((n) => (
            <button
              key={n.id}
              onClick={() => setPage(n.id)}
              className={`flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors ${
                page === n.id
                  ? "bg-vault-accent/15 text-vault-accent"
                  : "text-vault-muted hover:bg-vault-panel2 hover:text-vault-text"
              }`}
            >
              {n.icon}
              {n.label}
            </button>
          ))}
        </nav>
        <div className="mt-auto p-4 text-xs text-vault-muted">
          Distributed game storage
        </div>
      </aside>

      <main className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-6xl p-6">
          {page === "games" && <GamesPage />}
          {page === "transfers" && <TransfersPage />}
          {page === "peers" && <PeersPage />}
          {page === "folders" && <FoldersPage />}
          {page === "settings" && <SettingsPage />}
        </div>
      </main>
    </div>
  );
}

function TokenGate({ onAuthed }: { onAuthed: () => void }) {
  const [value, setValue] = useState(getToken());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit() {
    setBusy(true);
    setError(null);
    setToken(value.trim());
    try {
      await api.settings();
      onAuthed();
    } catch {
      setError("Invalid token. Check the node's config.json or startup logs.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-full items-center justify-center p-6">
      <Card className="w-full max-w-md p-6">
        <div className="mb-4 flex items-center gap-2">
          <KeyRound className="text-vault-accent" size={20} />
          <h1 className="text-lg font-semibold">Unlock XandVault</h1>
        </div>
        <p className="mb-4 text-sm text-vault-muted">
          Paste this node's API token. It is printed in the server logs on
          startup and stored in <code>config.json</code>.
        </p>
        <Input
          type="password"
          placeholder="API token"
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && submit()}
        />
        {error && <div className="mt-2 text-sm text-red-400">{error}</div>}
        <Button
          variant="primary"
          className="mt-4 w-full justify-center"
          onClick={submit}
          disabled={busy || !value.trim()}
        >
          {busy ? "Checking…" : "Unlock"}
        </Button>
      </Card>
    </div>
  );
}
