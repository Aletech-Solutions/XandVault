import { useEffect, useState } from "react";
import { Users, Plus, Trash2, Wifi } from "lucide-react";
import { api, type Peer } from "../api";
import { Button, Card, EmptyState, Input } from "../ui";
import { Header } from "./GamesPage";

export default function PeersPage() {
  const [peers, setPeers] = useState<Peer[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [token, setToken] = useState("");

  async function load() {
    try {
      setPeers(await api.peers());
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
    setError(null);
    try {
      await api.addPeer(name.trim(), baseUrl.trim(), token.trim());
      setName("");
      setBaseUrl("");
      setToken("");
      setAdding(false);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  async function remove(id: string) {
    if (!confirm("Remove this peer?")) return;
    try {
      await api.deletePeer(id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div>
      <Header
        title="Peers"
        subtitle={`${peers.length} paired node(s)`}
        actions={
          <Button variant="primary" onClick={() => setAdding((a) => !a)}>
            <Plus size={16} /> Add peer
          </Button>
        }
      />

      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}

      {adding && (
        <Card className="mb-4 space-y-3 p-4">
          <div>
            <label className="mb-1 block text-xs text-vault-muted">Name</label>
            <Input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Storage Server"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs text-vault-muted">
              Base URL
            </label>
            <Input
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              placeholder="http://192.168.1.50:8787"
            />
            <p className="mt-1 text-[11px] text-vault-muted">
              If you leave out the port, <code>:8787</code> is assumed automatically.
            </p>
          </div>
          <div>
            <label className="mb-1 block text-xs text-vault-muted">
              Peer API token
            </label>
            <Input
              value={token}
              onChange={(e) => setToken(e.target.value)}
              placeholder="Paste the peer's api_token"
            />
          </div>
          <div className="flex gap-2">
            <Button
              variant="primary"
              onClick={add}
              disabled={!name || !baseUrl || !token}
            >
              Save
            </Button>
            <Button variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
          </div>
        </Card>
      )}

      {loading ? (
        <div className="py-16 text-center text-vault-muted">Loading…</div>
      ) : peers.length === 0 ? (
        <EmptyState
          icon={<Users size={40} className="text-vault-border" />}
          title="No peers paired"
          hint="Add the other node's URL and API token to enable transfers."
        />
      ) : (
        <div className="space-y-3">
          {peers.map((p) => (
            <Card
              key={p.id}
              className="flex items-center justify-between p-4"
            >
              <div className="flex items-center gap-3">
                <Wifi size={18} className="text-vault-accent" />
                <div>
                  <div className="font-medium">{p.name}</div>
                  <div className="text-xs text-vault-muted">{p.base_url}</div>
                </div>
              </div>
              <Button
                variant="ghost"
                className="text-red-400"
                onClick={() => remove(p.id)}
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
