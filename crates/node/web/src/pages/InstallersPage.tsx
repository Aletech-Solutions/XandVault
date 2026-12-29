import { useEffect, useMemo, useRef, useState } from "react";
import {
  Building2,
  Check,
  Code2,
  Download,
  ExternalLink,
  FolderOpen,
  HardDrive,
  ImagePlus,
  Loader2,
  Monitor,
  Package,
  Pencil,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  api,
  formatBytes,
  googleCoverSearchUrl,
  type CoverScanStatus,
  type Game,
  type InstallerState,
} from "../api";
import { Badge, Button, Card, EmptyState, Input, Progress } from "../ui";
import { EditGameModal } from "../EditGameModal";
import { MetadataSearchModal } from "../MetadataSearchModal";
import { Header } from "./GamesPage";

type Filter = "all" | "todo" | "installed" | "attention";
type Sort = "title" | "size" | "year" | "added";

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** "Assassin's Creed III: Deluxe" and "Assassins Creed III Deluxe" are one game. */
const titleKey = (t: string) =>
  t
    .toLowerCase()
    .normalize("NFKD")
    .replace(/['’™®©\u0300-\u036f]/g, "")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();

const SORTS: Record<Sort, (a: Game, b: Game) => number> = {
  title: (a, b) => a.title.localeCompare(b.title),
  size: (a, b) => b.size_bytes - a.size_bytes,
  year: (a, b) => (b.release_year ?? 0) - (a.release_year ?? 0),
  added: (a, b) => b.added_at.localeCompare(a.added_at),
};

/** Repacks, setups and archives waiting to be installed on the vault PC. */
export default function InstallersPage() {
  const [items, setItems] = useState<Game[]>([]);
  const [installedKeys, setInstalledKeys] = useState<Set<string>>(new Set());
  const [states, setStates] = useState<Record<string, InstallerState>>({});
  const [hasFolder, setHasFolder] = useState(true);
  const [nodeName, setNodeName] = useState("the vault PC");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [meta, setMeta] = useState<CoverScanStatus | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [sort, setSort] = useState<Sort>("title");
  const [openId, setOpenId] = useState<string | null>(null);

  async function load() {
    try {
      const [installers, games] = await Promise.all([
        api.installers(),
        api.games(),
      ]);
      setItems(installers);
      setInstalledKeys(new Set(games.map((g) => titleKey(g.title))));
      setError(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadStates() {
    try {
      const list = await api.installerStates();
      setStates(Object.fromEntries(list.map((s) => [s.id, s])));
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function loadFolders() {
    try {
      const folders = await api.folders();
      setHasFolder(folders.some((f) => f.kind === "installers" && f.enabled));
    } catch (e) {
      setError(errorText(e));
    }
  }

  useEffect(() => {
    load();
    loadStates();
    loadFolders();
    api.settings().then((s) => setNodeName(s.node_name)).catch(() => {});
    const t = setInterval(load, 10_000);
    return () => clearInterval(t);
  }, []);

  // Follow a metadata scan, including one that was started earlier.
  const metaRunning = !!meta?.running && meta.details;
  const lastDone = useRef(-1);
  useEffect(() => {
    let alive = true;
    async function poll() {
      try {
        const s = await api.coverScanStatus();
        if (!alive) return;
        setMeta(s);
        if (s.details && s.done !== lastDone.current) {
          if (lastDone.current >= 0) load();
          lastDone.current = s.done;
        }
      } catch {
        /* the page's own load reports connection problems */
      }
    }
    poll();
    const t = setInterval(poll, metaRunning ? 2000 : 15_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [metaRunning]);

  async function rescan() {
    setScanning(true);
    setNotice(null);
    try {
      const { added } = await api.scan();
      await Promise.all([load(), loadStates()]);
      setNotice(added === 0 ? "Nothing new in the folders." : `${added} new entries found.`);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setScanning(false);
    }
  }

  async function fetchMetadata() {
    setNotice(null);
    try {
      lastDone.current = 0;
      setMeta(await api.startInstallerMetadataScan());
    } catch (e) {
      setError(errorText(e));
    }
  }

  const isInstalled = (g: Game) => installedKeys.has(titleKey(g.title));
  const problemOf = (g: Game) => states[g.id]?.problem ?? null;

  const matches: Record<Filter, (g: Game) => boolean> = {
    all: () => true,
    todo: (g) => !isInstalled(g),
    installed: isInstalled,
    attention: (g) => !!problemOf(g) || !g.cover_image_path || !g.description,
  };
  const filters: { id: Filter; label: string }[] = [
    { id: "all", label: "All" },
    { id: "todo", label: "Not installed" },
    { id: "installed", label: "Installed" },
    { id: "attention", label: "Needs attention" },
  ];

  const shown = useMemo(() => {
    const q = titleKey(query);
    return items
      .filter(matches[filter])
      .filter(
        (g) =>
          !q ||
          titleKey(
            [g.title, ...g.genres, ...g.developers, ...g.publishers].join(" "),
          ).includes(q),
      )
      .sort(SORTS[sort]);
  }, [items, states, installedKeys, query, filter, sort]);

  const totalBytes = items.reduce((n, g) => n + g.size_bytes, 0);
  const open = items.find((g) => g.id === openId) ?? null;
  const incomplete = items.filter((g) => !g.cover_image_path || !g.description).length;

  return (
    <div>
      <Header
        title="Installers"
        subtitle={`${items.length} on ${nodeName} · ${formatBytes(totalBytes)}`}
        actions={
          <div className="flex flex-wrap justify-end gap-2">
            <Button
              onClick={fetchMetadata}
              disabled={!!meta?.running || incomplete === 0}
              title="Find cover, description, genres and year for the entries that lack them"
            >
              <Sparkles size={16} />
              {metaRunning ? "Fetching metadata…" : "Fetch metadata"}
            </Button>
            <Button onClick={rescan} disabled={scanning || !hasFolder}>
              <RefreshCw size={16} className={scanning ? "animate-spin" : ""} />
              {scanning ? "Scanning…" : "Scan folder"}
            </Button>
          </div>
        }
      />

      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}
      {notice && (
        <div className="mb-4 rounded-lg border border-vault-border bg-vault-panel px-4 py-2 text-sm text-vault-muted">
          {notice}
        </div>
      )}

      {metaRunning && meta && (
        <Card className="mb-4 space-y-2 p-3">
          <div className="flex justify-between gap-4 text-sm">
            <span className="truncate text-vault-muted">
              {meta.current ? `Looking up ${meta.current}…` : "Starting…"}
            </span>
            <span className="tabular-nums">
              {meta.done} / {meta.total}
            </span>
          </div>
          <Progress value={meta.total ? (meta.done / meta.total) * 100 : 0} />
        </Card>
      )}
      {meta && !meta.running && meta.details && meta.missing.length + meta.failed.length > 0 && (
        <div className="mb-4 text-sm text-vault-muted">
          Last metadata scan: {meta.found.length} matched, {meta.missing.length} unknown to
          Steam and SteamGridDB, {meta.failed.length} failed. See “Needs attention”.
        </div>
      )}

      {!loading && !hasFolder && (
        <AddFolder
          onAdded={async () => {
            await loadFolders();
            await rescan();
          }}
        />
      )}

      {items.length > 0 && (
        <div className="mb-4 flex flex-wrap items-center gap-2">
          <div className="relative min-w-[14rem] flex-1">
            <Search
              size={16}
              className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-vault-muted"
            />
            <Input
              className="pl-9"
              aria-label="Search installers"
              placeholder="Search title, genre or studio"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <div className="flex flex-wrap gap-1.5" role="group" aria-label="Filter">
            {filters.map((f) => (
              <button
                key={f.id}
                onClick={() => setFilter(f.id)}
                aria-pressed={filter === f.id}
                className={`rounded-lg border px-3 py-2 text-sm transition-colors ${
                  filter === f.id
                    ? "border-vault-accent bg-vault-accent/15 text-vault-text"
                    : "border-vault-border bg-vault-panel2 text-vault-muted hover:text-vault-text"
                }`}
              >
                {f.label}{" "}
                <span className="tabular-nums opacity-70">
                  {items.filter(matches[f.id]).length}
                </span>
              </button>
            ))}
          </div>
          <select
            aria-label="Sort by"
            value={sort}
            onChange={(e) => setSort(e.target.value as Sort)}
            className="rounded-lg border border-vault-border bg-vault-panel2 px-3 py-2 text-sm text-vault-text outline-none focus:border-vault-accent"
          >
            <option value="title">Title</option>
            <option value="added">Recently added</option>
            <option value="year">Release year</option>
            <option value="size">Largest first</option>
          </select>
        </div>
      )}

      {loading ? (
        <div className="py-16 text-center text-vault-muted">Loading…</div>
      ) : items.length === 0 ? (
        hasFolder && (
          <EmptyState
            icon={<Package size={40} className="text-vault-border" />}
            title="No installers yet"
            hint="Put repacks, setups or archives in the installers folder and scan it."
          />
        )
      ) : shown.length === 0 ? (
        <EmptyState title="Nothing matches" hint="Try another search or filter." />
      ) : (
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
          {shown.map((g) => (
            <InstallerCard
              key={g.id}
              game={g}
              installed={isInstalled(g)}
              problem={problemOf(g)}
              onOpen={() => setOpenId(g.id)}
            />
          ))}
        </div>
      )}

      {open && (
        <InstallerModal
          key={open.id}
          game={open}
          state={states[open.id]}
          installed={isInstalled(open)}
          nodeName={nodeName}
          onClose={() => setOpenId(null)}
          onChanged={load}
        />
      )}
    </div>
  );
}

function AddFolder({ onAdded }: { onAdded: () => Promise<void> }) {
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function add() {
    setBusy(true);
    setError("");
    try {
      await api.addFolder(path.trim(), "installers");
      await onAdded();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card className="mb-4 p-4">
      <div className="mb-1 text-sm font-semibold">Choose the installers folder</div>
      <div className="mb-3 text-sm text-vault-muted">
        Every folder in it, and every loose setup or archive, becomes one entry.
      </div>
      <div className="flex gap-2">
        <Input
          aria-label="Installers folder path"
          placeholder="E:\Downloads\Game installers\Games Repacks"
          value={path}
          onChange={(e) => setPath(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && path.trim() && add()}
        />
        <Button variant="primary" onClick={add} disabled={busy || !path.trim()}>
          {busy ? <Loader2 size={16} className="animate-spin" /> : <FolderOpen size={16} />}
          Add
        </Button>
      </div>
      {error && <div className="mt-2 text-sm text-red-400">{error}</div>}
    </Card>
  );
}

function Cover({ game, className = "" }: { game: Game; className?: string }) {
  const [broken, setBroken] = useState<string | null>(null);
  const src = game.cover_image_path;
  if (src && broken !== src) {
    return (
      <img
        src={src}
        alt=""
        loading="lazy"
        onError={() => setBroken(src)}
        className={`h-full w-full object-cover ${className}`}
      />
    );
  }
  return (
    <div className="flex h-full w-full flex-col items-center justify-center gap-3 p-4 text-center text-vault-muted">
      <Package size={32} className="text-vault-border" />
      <span className="line-clamp-4 text-sm font-medium">{game.title}</span>
    </div>
  );
}

function InstallerCard({
  game,
  installed,
  problem,
  onOpen,
}: {
  game: Game;
  installed: boolean;
  problem: string | null;
  onOpen: () => void;
}) {
  return (
    <button
      onClick={onOpen}
      className="group overflow-hidden rounded-xl border border-vault-border bg-vault-panel text-left outline-none transition-colors hover:border-vault-accent focus-visible:border-vault-accent focus-visible:ring-2 focus-visible:ring-vault-accent/50"
    >
      <div className="relative aspect-[2/3] overflow-hidden bg-vault-panel2">
        <Cover game={game} />
        <div className="absolute left-2 top-2 flex flex-col items-start gap-1">
          {installed && (
            <span className="inline-flex items-center gap-1 rounded-full bg-emerald-950/90 px-2 py-0.5 text-xs font-medium text-emerald-300">
              <Check size={12} /> Installed
            </span>
          )}
          {problem && (
            <span
              title={problem}
              className="inline-flex items-center gap-1 rounded-full bg-amber-950/90 px-2 py-0.5 text-xs font-medium text-amber-300"
            >
              <TriangleAlert size={12} /> Can't start
            </span>
          )}
        </div>
      </div>
      <div className="p-3">
        <div className="truncate text-sm font-semibold" title={game.title}>
          {game.title}
        </div>
        <div className="mt-0.5 truncate text-xs text-vault-muted">
          {[game.release_year, game.genres[0], formatBytes(game.size_bytes)]
            .filter(Boolean)
            .join(" · ")}
        </div>
      </div>
    </button>
  );
}

function InstallerModal({
  game,
  state,
  installed,
  nodeName,
  onClose,
  onChanged,
}: {
  game: Game;
  state: InstallerState | undefined;
  installed: boolean;
  nodeName: string;
  onClose: () => void;
  onChanged: () => void;
}) {
  const [step, setStep] = useState<"idle" | "install" | "remove">("idle");
  const [busy, setBusy] = useState(false);
  const [launched, setLaunched] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [sub, setSub] = useState<"edit" | "search" | null>(null);
  const coverInput = useRef<HTMLInputElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    closeButton.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && sub === null) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, sub]);

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
      setStep("idle");
    }
  }

  const facts = [
    { icon: <Code2 size={14} />, label: "Developer", value: game.developers.join(", ") },
    { icon: <Building2 size={14} />, label: "Publisher", value: game.publishers.join(", ") },
    {
      icon: <HardDrive size={14} />,
      label: "Size",
      value: `${formatBytes(game.size_bytes)} in ${game.file_count} ${game.file_count === 1 ? "file" : "files"}`,
    },
    { icon: <Package size={14} />, label: "Setup", value: state?.setup ?? "" },
    { icon: <FolderOpen size={14} />, label: "Location", value: game.folder_path },
  ].filter((f) => f.value);

  return (
    <>
      <div
        className="fixed inset-0 z-40 flex items-start justify-center overflow-y-auto bg-black/70 p-4 sm:p-8"
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) onClose();
        }}
      >
        <div role="dialog" aria-modal="true" aria-label={game.title} className="w-full max-w-3xl">
          <Card className="overflow-hidden">
            <div className="relative h-44 bg-vault-panel2 sm:h-56">
              {game.hero_image_path && (
                <img
                  src={game.hero_image_path}
                  alt=""
                  className="h-full w-full object-cover"
                  onError={(e) => (e.currentTarget.style.display = "none")}
                />
              )}
              <div className="absolute inset-0 bg-gradient-to-t from-vault-panel to-transparent" />
              <button
                ref={closeButton}
                onClick={onClose}
                aria-label="Close"
                className="absolute right-3 top-3 rounded-lg bg-black/60 p-2 text-vault-text hover:bg-black/80"
              >
                <X size={16} />
              </button>
            </div>

            <div className="relative -mt-20 flex flex-col gap-5 p-5 sm:flex-row">
              <div className="aspect-[2/3] w-36 shrink-0 self-start overflow-hidden rounded-lg border border-vault-border bg-vault-panel2 sm:w-44">
                <Cover game={game} />
              </div>

              <div className="min-w-0 flex-1 sm:pt-16">
                <h2 className="text-xl font-semibold">
                  {game.title}
                  {game.release_year && (
                    <span className="ml-2 font-normal text-vault-muted">{game.release_year}</span>
                  )}
                </h2>
                <div className="mt-2 flex flex-wrap gap-1.5">
                  {installed && (
                    <Badge tone="green">
                      <Check size={12} /> Installed
                    </Badge>
                  )}
                  {game.genres.map((g) => (
                    <Badge key={g}>{g}</Badge>
                  ))}
                </div>
                <p className="mt-3 text-sm leading-relaxed text-vault-text/90">
                  {game.description ?? "No description yet. Search for metadata, or write one by hand."}
                </p>

                <dl className="mt-4 space-y-1.5 text-sm">
                  {facts.map((f) => (
                    <div key={f.label} className="flex gap-2">
                      <dt className="flex w-28 shrink-0 items-center gap-1.5 self-start text-vault-muted">
                        {f.icon} {f.label}
                      </dt>
                      <dd className="min-w-0 break-words">{f.value}</dd>
                    </div>
                  ))}
                </dl>

                <div className="mt-5" aria-live="polite">
                  {launched ? (
                    <div className="rounded-lg border border-emerald-500/30 bg-emerald-500/10 p-3 text-sm text-emerald-200">
                      <div className="flex items-center gap-2 font-medium">
                        <Monitor size={16} /> {launched} was started on {nodeName}
                      </div>
                      <div className="mt-1">
                        Finish on that PC's screen: Windows asks for permission first, then the
                        setup window opens.
                      </div>
                    </div>
                  ) : step === "install" ? (
                    <div className="rounded-lg border border-vault-accent/40 bg-vault-accent/10 p-3 text-sm">
                      <div>
                        This opens {state?.setup} on {nodeName}'s screen, not on this device. You
                        choose the folder and finish the setup there.
                      </div>
                      <div className="mt-3 flex gap-2">
                        <Button
                          variant="primary"
                          disabled={busy}
                          onClick={() =>
                            run(async () => setLaunched((await api.installGame(game.id)).launched))
                          }
                        >
                          {busy && <Loader2 size={14} className="animate-spin" />}
                          Start setup on {nodeName}
                        </Button>
                        <Button onClick={() => setStep("idle")} disabled={busy}>
                          Cancel
                        </Button>
                      </div>
                    </div>
                  ) : step === "remove" ? (
                    <div className="rounded-lg border border-red-500/30 bg-red-500/10 p-3 text-sm">
                      <div>
                        Remove this entry from the list? The files stay on the disk, and the next
                        folder scan adds it again without its metadata.
                      </div>
                      <div className="mt-3 flex gap-2">
                        <Button
                          variant="danger"
                          disabled={busy}
                          onClick={() =>
                            run(async () => {
                              await api.deleteGame(game.id);
                              onChanged();
                              onClose();
                            })
                          }
                        >
                          Remove entry
                        </Button>
                        <Button onClick={() => setStep("idle")} disabled={busy}>
                          Cancel
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <>
                      {state?.problem && (
                        <div className="mb-3 flex gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 p-3 text-sm text-amber-200">
                          <TriangleAlert size={16} className="mt-0.5 shrink-0" />
                          <span>Can't start this one: {state.problem}</span>
                        </div>
                      )}
                      <div className="flex flex-wrap gap-2">
                        <Button
                          variant="primary"
                          onClick={() => setStep("install")}
                          disabled={!state?.setup}
                        >
                          <Download size={16} /> {installed ? "Install again" : "Install"}
                        </Button>
                        <Button onClick={() => setSub("search")}>
                          <Search size={16} /> Find metadata
                        </Button>
                        <Button onClick={() => setSub("edit")}>
                          <Pencil size={16} /> Edit
                        </Button>
                        <Button onClick={() => coverInput.current?.click()} disabled={busy}>
                          <ImagePlus size={16} /> Upload cover
                        </Button>
                        {!game.cover_image_path && (
                          <a
                            href={googleCoverSearchUrl(game.title)}
                            target="_blank"
                            rel="noopener noreferrer"
                            className="inline-flex items-center gap-2 rounded-lg px-3 py-2 text-sm font-medium text-vault-muted hover:bg-vault-panel2 hover:text-vault-text"
                          >
                            <ExternalLink size={16} /> Google Images
                          </a>
                        )}
                        <Button
                          variant="ghost"
                          className="!text-red-400"
                          onClick={() => setStep("remove")}
                        >
                          <Trash2 size={16} /> Remove
                        </Button>
                      </div>
                    </>
                  )}
                  {error && <div className="mt-3 text-sm text-red-400">{error}</div>}
                </div>
                <input
                  ref={coverInput}
                  type="file"
                  accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
                  className="hidden"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (file)
                      run(async () => {
                        await api.uploadGameImage(game.id, "cover", file);
                        onChanged();
                      });
                  }}
                />
              </div>
            </div>
          </Card>
        </div>
      </div>

      {sub === "search" && (
        <MetadataSearchModal game={game} onClose={() => setSub(null)} onApplied={onChanged} />
      )}
      {sub === "edit" && (
        <EditGameModal game={game} onClose={() => setSub(null)} onSaved={onChanged} />
      )}
    </>
  );
}
