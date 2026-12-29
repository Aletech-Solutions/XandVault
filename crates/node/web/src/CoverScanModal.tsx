import { useEffect, useRef, useState } from "react";
import { ExternalLink, ImagePlus, Loader2, X } from "lucide-react";
import {
  api,
  googleCoverSearchUrl,
  type CoverScanGame,
  type CoverScanStatus,
} from "./api";
import { Button, Card, Progress } from "./ui";

/**
 * Scan every game for a cover: Steam first (keyless, done by the node in
 * the background), then a Google Images search in your browser for the
 * games Steam doesn't know. Picked images go in with Upload or Ctrl+V.
 */
export function CoverScanModal({
  onClose,
  onChanged,
}: {
  onClose: () => void;
  onChanged: () => void;
}) {
  const [status, setStatus] = useState<CoverScanStatus | null>(null);
  const [replaceExisting, setReplaceExisting] = useState(false);
  const [error, setError] = useState("");
  const [starting, setStarting] = useState(false);
  const lastDone = useRef(-1);
  const onChangedRef = useRef(onChanged);
  onChangedRef.current = onChanged;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Poll while the modal is open; refresh the grid whenever covers landed.
  useEffect(() => {
    let alive = true;
    async function poll() {
      try {
        const s = await api.coverScanStatus();
        if (!alive) return;
        // A metadata scan of the installers shares this status: not ours.
        if (s.details) return;
        setStatus(s);
        if (s.done !== lastDone.current) {
          if (lastDone.current >= 0) onChangedRef.current();
          lastDone.current = s.done;
        }
      } catch (e) {
        if (alive) setError(e instanceof Error ? e.message : String(e));
      }
    }
    poll();
    const t = setInterval(poll, 1000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, []);

  async function start() {
    setError("");
    setStarting(true);
    try {
      setStatus(await api.startCoverScan(replaceExisting));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setStarting(false);
    }
  }

  const running = status?.running ?? false;
  const finished = !running && !!status?.finished_at;
  const pct = status && status.total > 0 ? (status.done / status.total) * 100 : 0;

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/70 p-4 sm:p-8"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <Card className="mt-8 w-full max-w-2xl p-5">
        <div className="mb-4 flex items-start justify-between gap-3">
          <div>
            <h2 className="text-lg font-semibold">Scan all covers</h2>
            <div className="mt-0.5 text-sm text-vault-muted">
              Steam first (no API key). Games Steam doesn't have get a Google Images search.
            </div>
          </div>
          <Button variant="ghost" className="!px-2 !py-1" onClick={onClose}>
            <X size={16} />
          </Button>
        </div>

        {!running && (
          <div className="flex flex-wrap items-center justify-between gap-3">
            <label className="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={replaceExisting}
                onChange={(e) => setReplaceExisting(e.target.checked)}
              />
              Also replace covers games already have
            </label>
            <Button variant="primary" onClick={start} disabled={starting}>
              {starting && <Loader2 size={14} className="animate-spin" />}
              {finished ? "Scan again" : "Start scan"}
            </Button>
          </div>
        )}

        {running && status && (
          <div className="space-y-2">
            <div className="flex justify-between text-sm">
              <span className="truncate text-vault-muted">
                {status.current ? `Looking up ${status.current}…` : "Starting…"}
              </span>
              <span>
                {status.done} / {status.total}
              </span>
            </div>
            <Progress value={pct} />
          </div>
        )}

        {status && (running || finished) && (
          <div className="mt-4 text-sm">
            <span className="text-green-400">{status.found.length} from Steam</span>
            {" · "}
            <span className="text-amber-300">{status.missing.length} not on Steam</span>
            {status.failed.length > 0 && (
              <>
                {" · "}
                <span className="text-red-400">{status.failed.length} failed</span>
              </>
            )}
            {finished && status.total === 0 && (
              <div className="mt-1 text-vault-muted">Every game already has a cover.</div>
            )}
          </div>
        )}

        {status && status.missing.length + status.failed.length > 0 && (
          <div className="mt-4">
            <div className="mb-2 text-xs text-vault-muted">
              Open Google Images, save or copy the cover you like, then Upload it — or click the
              row and press Ctrl+V to paste a copied image.
            </div>
            <div className="max-h-[50vh] space-y-1.5 overflow-y-auto pr-1">
              {[...status.missing, ...status.failed].map((g) => (
                <MissingRow
                  key={g.id}
                  game={g}
                  error={"error" in g ? (g as { error: string }).error : undefined}
                  onUploaded={onChanged}
                />
              ))}
            </div>
          </div>
        )}

        {error && <div className="mt-3 text-sm text-red-400">{error}</div>}
      </Card>
    </div>
  );
}

function MissingRow({
  game,
  error,
  onUploaded,
}: {
  game: CoverScanGame;
  error?: string;
  onUploaded: () => void;
}) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [state, setState] = useState<"idle" | "uploading" | "done" | "error">("idle");
  const [message, setMessage] = useState("");

  async function upload(file: File) {
    setState("uploading");
    setMessage("");
    try {
      await api.uploadGameImage(game.id, "cover", file);
      setState("done");
      onUploaded();
    } catch (e) {
      setState("error");
      setMessage(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div
      tabIndex={0}
      onPaste={(e) => {
        const file = Array.from(e.clipboardData.files).find((f) => f.type.startsWith("image/"));
        if (file) {
          e.preventDefault();
          upload(file);
        } else {
          setState("error");
          setMessage("No image in the clipboard: use “Copy image” on the picture first");
        }
      }}
      className="flex items-center gap-2 rounded-md bg-vault-panel2 px-3 py-2 outline-none focus:ring-1 focus:ring-vault-accent"
    >
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm" title={game.title}>
          {game.title}
        </div>
        {(message || error) && (
          <div className="truncate text-xs text-red-400" title={message || error}>
            {message || error}
          </div>
        )}
      </div>
      {state === "done" ? (
        <span className="text-xs text-green-400">Cover set</span>
      ) : (
        <>
          <a
            href={googleCoverSearchUrl(game.title)}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs hover:bg-vault-border"
            title="Search Google Images for this cover (opens a new tab)"
          >
            <ExternalLink size={12} /> Google Images
          </a>
          <Button
            variant="ghost"
            className="!px-2 !py-1 text-xs"
            onClick={() => fileRef.current?.click()}
            disabled={state === "uploading"}
            title="Upload the cover you picked"
          >
            {state === "uploading" ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <ImagePlus size={12} />
            )}
            Upload
          </Button>
          <input
            ref={fileRef}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) upload(file);
            }}
          />
        </>
      )}
    </div>
  );
}
