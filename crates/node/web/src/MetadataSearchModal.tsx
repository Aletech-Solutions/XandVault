import { useEffect, useState } from "react";
import { Check, Loader2, Search, X } from "lucide-react";
import {
  api,
  type Game,
  type MetadataSearchResult,
} from "./api";
import { Button, Card, Input } from "./ui";

const PROVIDERS: { id: string; label: string; needsKey?: boolean }[] = [
  { id: "steam", label: "Steam Store" },
  { id: "wikipedia", label: "Wikipedia" },
  { id: "steamgriddb", label: "SteamGridDB", needsKey: true },
];

/**
 * Search-and-pick metadata modal, mirroring XandStation's flow: search a
 * provider, preview candidates, and apply exactly the one you want to a game.
 * Applying keeps any cover/hero you already set unless you force-overwrite.
 */
export function MetadataSearchModal({
  game,
  onClose,
  onApplied,
}: {
  game: Game;
  onClose: () => void;
  onApplied: () => void;
}) {
  const [provider, setProvider] = useState("steam");
  const [query, setQuery] = useState(game.title);
  const [results, setResults] = useState<MetadataSearchResult[]>([]);
  const [searching, setSearching] = useState(false);
  const [applying, setApplying] = useState<string | null>(null);
  const [applied, setApplied] = useState<string | null>(null);
  const [force, setForce] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function handleSearch() {
    if (!query.trim()) return;
    setError("");
    setApplied(null);
    setSearching(true);
    try {
      const res = await api.searchMetadata(query, provider);
      setResults(res);
      if (res.length === 0) setError("No results found");
    } catch (e) {
      setResults([]);
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSearching(false);
    }
  }

  async function handleApply(r: MetadataSearchResult) {
    setApplying(r.external_id);
    setError("");
    try {
      await api.applyMetadata(game.id, r.provider, r.external_id, force);
      setApplied(r.external_id);
      onApplied();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setApplying(null);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/70 p-4 sm:p-8"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <Card className="mt-8 w-full max-w-xl p-5">
        <div className="mb-4 flex items-start justify-between gap-3">
          <div>
            <h2 className="text-lg font-semibold">Fetch metadata</h2>
            <div className="mt-0.5 truncate text-sm text-vault-muted">
              {game.title}
            </div>
          </div>
          <Button variant="ghost" className="!px-2 !py-1" onClick={onClose}>
            <X size={16} />
          </Button>
        </div>

        <div className="mb-3">
          <label className="mb-1 block text-xs font-medium text-vault-muted">
            Provider
          </label>
          <div className="flex flex-wrap gap-1.5">
            {PROVIDERS.map((p) => (
              <button
                key={p.id}
                onClick={() => setProvider(p.id)}
                className={`rounded-lg border px-3 py-1.5 text-sm transition-colors ${
                  provider === p.id
                    ? "border-vault-accent bg-vault-accent/15 text-vault-text"
                    : "border-vault-border bg-vault-panel2 text-vault-muted hover:text-vault-text"
                }`}
              >
                {p.label}
                {p.needsKey && (
                  <span className="ml-1 text-[10px] text-vault-muted">key</span>
                )}
              </button>
            ))}
          </div>
        </div>

        <div className="flex gap-2">
          <Input
            placeholder={
              provider === "steam"
                ? "Game title or Steam app id…"
                : "Search game title…"
            }
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && handleSearch()}
          />
          <Button variant="primary" onClick={handleSearch} disabled={searching}>
            {searching ? (
              <Loader2 size={16} className="animate-spin" />
            ) : (
              <Search size={16} />
            )}
            Search
          </Button>
        </div>

        <label className="mt-2 flex items-center gap-2 text-xs text-vault-muted">
          <input
            type="checkbox"
            checked={force}
            onChange={(e) => setForce(e.target.checked)}
          />
          Overwrite existing cover / hero image
        </label>

        {error && (
          <div className="mt-3 rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-sm text-red-300">
            {error}
          </div>
        )}

        {results.length > 0 && (
          <ul className="mt-4 max-h-[50vh] space-y-2 overflow-y-auto pr-1">
            {results.map((r) => (
              <li
                key={`${r.provider}:${r.external_id}`}
                className="flex items-center gap-3 rounded-lg border border-vault-border bg-vault-panel2 p-2"
              >
                <CoverThumb
                  src={r.cover_url}
                  fallbacks={r.cover_url_fallbacks}
                  title={r.title}
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-semibold" title={r.title}>
                    {r.title}
                  </div>
                  <div className="text-xs text-vault-muted">
                    {r.release_year ?? "Unknown year"} ·{" "}
                    {r.provider.toUpperCase()}
                  </div>
                </div>
                <Button
                  variant={applied === r.external_id ? "default" : "primary"}
                  className="!px-3 !py-1.5"
                  onClick={() => handleApply(r)}
                  disabled={applying !== null}
                >
                  {applying === r.external_id ? (
                    <Loader2 size={14} className="animate-spin" />
                  ) : applied === r.external_id ? (
                    <>
                      <Check size={14} /> Applied
                    </>
                  ) : (
                    "Apply"
                  )}
                </Button>
              </li>
            ))}
          </ul>
        )}
      </Card>
    </div>
  );
}

function CoverThumb({
  src,
  fallbacks,
  title,
}: {
  src: string | null;
  fallbacks: string[];
  title: string;
}) {
  const chain = [src, ...(fallbacks ?? [])].filter(Boolean) as string[];
  const [idx, setIdx] = useState(0);
  const current = chain[idx];

  if (!current) {
    return (
      <div className="flex h-14 w-10 shrink-0 items-center justify-center rounded-md bg-vault-panel text-[10px] text-vault-border">
        {title.slice(0, 2).toUpperCase()}
      </div>
    );
  }
  return (
    <img
      src={current}
      alt={title}
      className="h-14 w-10 shrink-0 rounded-md object-cover"
      onError={() => setIdx((i) => i + 1)}
    />
  );
}
