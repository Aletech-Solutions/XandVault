import { useEffect, useRef, useState } from "react";
import {
  HardDrive,
  RefreshCw,
  Sparkles,
  Search,
  Archive,
  DownloadCloud,
  Trash2,
  Cloud,
  ImagePlus,
  GalleryHorizontal,
  Pencil,
  Images,
  ExternalLink,
} from "lucide-react";
import { api, formatBytes, googleCoverSearchUrl, type Game, type Peer } from "../api";
import { Badge, Button, Card, EmptyState, Progress } from "../ui";
import { MetadataSearchModal } from "../MetadataSearchModal";
import { EditGameModal } from "../EditGameModal";
import { CoverScanModal } from "../CoverScanModal";

export default function GamesPage() {
  const [games, setGames] = useState<Game[]>([]);
  const [peers, setPeers] = useState<Peer[]>([]);
  const [loading, setLoading] = useState(true);
  const [scanning, setScanning] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [metaGame, setMetaGame] = useState<Game | null>(null);
  const [editGame, setEditGame] = useState<Game | null>(null);
  const [coverScanOpen, setCoverScanOpen] = useState(false);

  async function load() {
    try {
      const [g, p] = await Promise.all([api.games(), api.peers()]);
      setGames(g);
      setPeers(p);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    load();
    const t = setInterval(load, 4000);
    return () => clearInterval(t);
  }, []);

  async function doScan() {
    setScanning(true);
    setError(null);
    try {
      const r = await api.scan();
      await load();
      alert(`Scan complete. ${r.added} new game(s) added.`);
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
    }
  }

  async function action(fn: () => Promise<unknown>, id: string) {
    setBusyId(id);
    setError(null);
    try {
      await fn();
      await load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div>
      <Header
        title="Games"
        subtitle={`${games.length} in catalog`}
        actions={
          <div className="flex gap-2">
            <Button
              onClick={() => setCoverScanOpen(true)}
              disabled={games.length === 0}
              title="Find covers for all games: Steam first, Google Images for the rest"
            >
              <Images size={16} />
              Scan covers
            </Button>
            <Button onClick={doScan} disabled={scanning}>
              <RefreshCw size={16} className={scanning ? "animate-spin" : ""} />
              {scanning ? "Scanning…" : "Scan folders"}
            </Button>
          </div>
        }
      />

      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}

      {loading ? (
        <div className="py-16 text-center text-vault-muted">Loading…</div>
      ) : games.length === 0 ? (
        <EmptyState
          icon={<HardDrive size={40} className="text-vault-border" />}
          title="No games yet"
          hint="Add watched folders and run a scan to populate your catalog."
        />
      ) : (
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-4">
          {games.map((g) => (
            <GameCard
              key={g.id}
              game={g}
              peers={peers}
              busy={busyId === g.id}
              onSearchMetadata={() => setMetaGame(g)}
              onEdit={() => setEditGame(g)}
              onEnrich={(force) => action(() => api.enrichGame(g.id, force), g.id)}
              onUploadImage={(kind, file) =>
                action(() => api.uploadGameImage(g.id, kind, file), g.id)
              }
              onArchive={(peerId) =>
                action(() => api.archiveGame(g.id, peerId), g.id)
              }
              onRestore={() => action(() => api.restoreGame(g.id), g.id)}
              onDelete={() => {
                if (confirm(`Remove "${g.title}" from the catalog?`))
                  action(() => api.deleteGame(g.id), g.id);
              }}
            />
          ))}
        </div>
      )}

      {metaGame && (
        <MetadataSearchModal
          game={metaGame}
          onClose={() => setMetaGame(null)}
          onApplied={load}
        />
      )}

      {coverScanOpen && (
        <CoverScanModal onClose={() => setCoverScanOpen(false)} onChanged={load} />
      )}

      {editGame && (
        <EditGameModal
          game={editGame}
          onClose={() => setEditGame(null)}
          onSaved={load}
        />
      )}
    </div>
  );
}

function GameCard({
  game,
  peers,
  busy,
  onSearchMetadata,
  onEdit,
  onEnrich,
  onUploadImage,
  onArchive,
  onRestore,
  onDelete,
}: {
  game: Game;
  peers: Peer[];
  busy: boolean;
  onSearchMetadata: () => void;
  onEdit: () => void;
  onEnrich: (force: boolean) => void;
  onUploadImage: (kind: "cover" | "hero", file: File) => void;
  onArchive: (peerId: string) => void;
  onRestore: () => void;
  onDelete: () => void;
}) {
  const [pickPeer, setPickPeer] = useState(false);
  const coverInputRef = useRef<HTMLInputElement>(null);
  const heroInputRef = useRef<HTMLInputElement>(null);
  const transferring =
    game.location === "transferring_in" || game.location === "transferring_out";

  return (
    <Card className="overflow-hidden">
      <div className="relative aspect-[3/4] bg-vault-panel2">
        {game.cover_image_path ? (
          <img
            src={game.cover_image_path}
            alt={game.title}
            className="h-full w-full object-cover"
          />
        ) : (
          <div className="flex h-full w-full flex-col items-center justify-center gap-3 text-vault-border">
            <HardDrive size={40} />
            <a
              href={googleCoverSearchUrl(game.title)}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 rounded-md bg-vault-panel px-2 py-1 text-xs text-vault-muted hover:text-vault-text"
              title="Search Google Images for a cover, then add it with the cover upload button"
            >
              <ExternalLink size={12} /> Google Images
            </a>
          </div>
        )}
        <div className="absolute left-2 top-2">
          <LocationBadge location={game.location} />
        </div>
      </div>
      <div className="p-3">
        <div className="truncate text-sm font-semibold" title={game.title}>
          {game.title}
        </div>
        <div className="mt-0.5 text-xs text-vault-muted">
          {formatBytes(game.size_bytes)} · {game.file_count} files
        </div>

        {transferring && (
          <div className="mt-2">
            <Progress value={0} />
          </div>
        )}

        <div className="mt-3 flex flex-wrap gap-1.5">
          <Button
            variant="ghost"
            className="!px-2 !py-1"
            onClick={onEdit}
            disabled={busy}
            title="Edit details by hand (title, description, genres, developers, publishers, year)"
          >
            <Pencil size={14} />
          </Button>

          <Button
            variant="ghost"
            className="!px-2 !py-1"
            onClick={onSearchMetadata}
            disabled={busy}
            title="Search & pick metadata (choose exactly which result to apply)"
          >
            <Search size={14} />
          </Button>

          <Button
            variant="ghost"
            className="!px-2 !py-1"
            onClick={(e) => onEnrich(e.shiftKey)}
            disabled={busy}
            title="Auto-fetch metadata by title (keeps any cover/hero you already set — shift-click to overwrite them too)"
          >
            <Sparkles size={14} />
          </Button>

          <Button
            variant="ghost"
            className="!px-2 !py-1"
            onClick={() => coverInputRef.current?.click()}
            disabled={busy}
            title="Use your own cover image instead of enriching"
          >
            <ImagePlus size={14} />
          </Button>
          <input
            ref={coverInputRef}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) onUploadImage("cover", file);
            }}
          />

          <Button
            variant="ghost"
            className="!px-2 !py-1"
            onClick={() => heroInputRef.current?.click()}
            disabled={busy}
            title="Use your own hero/background image instead of enriching"
          >
            <GalleryHorizontal size={14} />
          </Button>
          <input
            ref={heroInputRef}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) onUploadImage("hero", file);
            }}
          />

          {game.location === "local" && !pickPeer && (
            <Button
              variant="ghost"
              className="!px-2 !py-1"
              onClick={() => setPickPeer(true)}
              disabled={busy || peers.length === 0}
              title={peers.length === 0 ? "Add a peer first" : "Archive"}
            >
              <Archive size={14} />
            </Button>
          )}

          {game.location === "remote" && (
            <Button
              variant="ghost"
              className="!px-2 !py-1"
              onClick={onRestore}
              disabled={busy}
              title="Restore"
            >
              <DownloadCloud size={14} />
            </Button>
          )}

          <Button
            variant="ghost"
            className="!px-2 !py-1 text-red-400"
            onClick={onDelete}
            disabled={busy}
            title="Remove from catalog"
          >
            <Trash2 size={14} />
          </Button>
        </div>

        {pickPeer && (
          <div className="mt-2 space-y-1.5">
            <div className="text-xs text-vault-muted">Archive to:</div>
            {peers.map((p) => (
              <button
                key={p.id}
                onClick={() => {
                  setPickPeer(false);
                  onArchive(p.id);
                }}
                className="flex w-full items-center gap-2 rounded-md bg-vault-panel2 px-2 py-1.5 text-left text-xs hover:bg-vault-border"
              >
                <Cloud size={12} /> {p.name}
              </button>
            ))}
            <button
              onClick={() => setPickPeer(false)}
              className="text-xs text-vault-muted hover:text-vault-text"
            >
              Cancel
            </button>
          </div>
        )}
      </div>
    </Card>
  );
}

function LocationBadge({ location }: { location: Game["location"] }) {
  switch (location) {
    case "local":
      return <Badge tone="green">Local</Badge>;
    case "remote":
      return <Badge tone="blue">Archived</Badge>;
    case "transferring_out":
      return <Badge tone="amber">Archiving…</Badge>;
    case "transferring_in":
      return <Badge tone="amber">Restoring…</Badge>;
  }
}

export function Header({
  title,
  subtitle,
  actions,
}: {
  title: string;
  subtitle?: string;
  actions?: React.ReactNode;
}) {
  return (
    <div className="mb-5 flex flex-wrap items-end justify-between gap-3">
      <div>
        <h1 className="text-2xl font-semibold">{title}</h1>
        {subtitle && (
          <div className="mt-0.5 text-sm text-vault-muted">{subtitle}</div>
        )}
      </div>
      {actions}
    </div>
  );
}
