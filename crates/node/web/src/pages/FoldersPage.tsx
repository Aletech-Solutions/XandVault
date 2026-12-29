import { useEffect, useState } from "react";
import { FolderOpen, Plus, Trash2, RefreshCw } from "lucide-react";
import { api, type FolderKind, type WatchedFolder } from "../api";
import { Badge, Button, Card, EmptyState, Input } from "../ui";
import { Header } from "./GamesPage";

export default function FoldersPage() {
  const [folders, setFolders] = useState<WatchedFolder[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [path, setPath] = useState("");
  const [kind, setKind] = useState<FolderKind>("games");
  const [scanning, setScanning] = useState(false);

  async function load() {
    try {
      setFolders(await api.folders());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    load();
  }, []);

  async function add() {
    if (!path.trim()) return;
    setError(null);
    try {
      await api.addFolder(path.trim(), kind);
      setPath("");
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  async function remove(id: string) {
    try {
      await api.deleteFolder(id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  async function scan() {
    setScanning(true);
    setError(null);
    try {
      const r = await api.scan();
      alert(`Scan complete. ${r.added} new game(s) added.`);
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
    }
  }

  return (
    <div>
      <Header
        title="Watched Folders"
        subtitle="Directories scanned for games and installers"
        actions={
          <Button onClick={scan} disabled={scanning || folders.length === 0}>
            <RefreshCw size={16} className={scanning ? "animate-spin" : ""} />
            {scanning ? "Scanning…" : "Scan now"}
          </Button>
        }
      />

      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}

      <Card className="mb-4 flex gap-2 p-3">
        <Input
          value={path}
          onChange={(e) => setPath(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="D:\\Games or /mnt/games"
        />
        <select
          aria-label="What the folder holds"
          value={kind}
          onChange={(e) => setKind(e.target.value as FolderKind)}
          className="rounded-lg border border-vault-border bg-vault-panel2 px-3 py-2 text-sm text-vault-text outline-none focus:border-vault-accent"
        >
          <option value="games">Installed games</option>
          <option value="installers">Installers</option>
        </select>
        <Button variant="primary" onClick={add} disabled={!path.trim()}>
          <Plus size={16} /> Add
        </Button>
      </Card>

      {loading ? (
        <div className="py-16 text-center text-vault-muted">Loading…</div>
      ) : folders.length === 0 ? (
        <EmptyState
          icon={<FolderOpen size={40} className="text-vault-border" />}
          title="No watched folders"
          hint="Add a folder containing your game folders to start scanning."
        />
      ) : (
        <div className="space-y-2">
          {folders.map((f) => (
            <Card
              key={f.id}
              className="flex items-center justify-between p-3"
            >
              <div className="flex items-center gap-3">
                <FolderOpen size={18} className="text-vault-accent" />
                <span className="text-sm">{f.path}</span>
                <Badge tone="blue">
                  {f.kind === "installers" ? "Installers" : "Games"}
                </Badge>
                {f.enabled ? (
                  <Badge tone="green">Enabled</Badge>
                ) : (
                  <Badge>Disabled</Badge>
                )}
              </div>
              <Button
                variant="ghost"
                className="text-red-400"
                onClick={() => remove(f.id)}
              >
                <Trash2 size={16} />
              </Button>
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
