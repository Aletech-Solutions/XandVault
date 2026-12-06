import { useEffect, useState } from "react";
import { Loader2, X } from "lucide-react";
import { api, type Game } from "./api";
import { Button, Card, Input } from "./ui";

/** Comma-separated text <-> list ("RPG, Action" <-> ["RPG", "Action"]). */
const toText = (v: string[]) => v.join(", ");
const toList = (s: string) =>
  s
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);

/**
 * Edit a game's details by hand: for games no metadata provider knows
 * (your own builds, indie games, mods). Saves through PATCH /api/games/:id.
 */
export function EditGameModal({
  game,
  onClose,
  onSaved,
}: {
  game: Game;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [title, setTitle] = useState(game.title);
  const [description, setDescription] = useState(game.description ?? "");
  const [genres, setGenres] = useState(toText(game.genres));
  const [developers, setDevelopers] = useState(toText(game.developers));
  const [publishers, setPublishers] = useState(toText(game.publishers));
  const [year, setYear] = useState(game.release_year ? String(game.release_year) : "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function save() {
    setError("");
    if (!title.trim()) {
      setError("The title can't be empty");
      return;
    }
    const y = year.trim() === "" ? 0 : Number(year.trim());
    if (!Number.isInteger(y) || (y !== 0 && (y < 1950 || y > 2100))) {
      setError("The year must be between 1950 and 2100 (or empty)");
      return;
    }
    setSaving(true);
    try {
      await api.updateGame(game.id, {
        title: title.trim(),
        description: description.trim(),
        genres: toList(genres),
        developers: toList(developers),
        publishers: toList(publishers),
        release_year: y,
      });
      onSaved();
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  const label = "mb-1 block text-xs font-medium text-vault-muted";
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
            <h2 className="text-lg font-semibold">Edit details</h2>
            <div className="mt-0.5 truncate text-sm text-vault-muted">{game.folder_path}</div>
          </div>
          <Button variant="ghost" className="!px-2 !py-1" onClick={onClose}>
            <X size={16} />
          </Button>
        </div>

        <div className="space-y-3">
          <div>
            <label className={label}>Title</label>
            <Input value={title} onChange={(e) => setTitle(e.target.value)} />
          </div>
          <div>
            <label className={label}>Description</label>
            <textarea
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              rows={6}
              className="w-full rounded-lg border border-vault-border bg-vault-panel2 px-3 py-2 text-sm text-vault-text outline-none focus:border-vault-accent"
            />
          </div>
          <div>
            <label className={label}>Genres (comma-separated)</label>
            <Input value={genres} onChange={(e) => setGenres(e.target.value)} placeholder="RPG, Action" />
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <div>
              <label className={label}>Developers (comma-separated)</label>
              <Input value={developers} onChange={(e) => setDevelopers(e.target.value)} />
            </div>
            <div>
              <label className={label}>Publishers (comma-separated)</label>
              <Input value={publishers} onChange={(e) => setPublishers(e.target.value)} />
            </div>
          </div>
          <div className="w-32">
            <label className={label}>Release year</label>
            <Input value={year} inputMode="numeric" onChange={(e) => setYear(e.target.value)} placeholder="2026" />
          </div>
        </div>

        {error && <div className="mt-3 text-sm text-red-400">{error}</div>}

        <div className="mt-5 flex justify-end gap-2">
          <Button onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button variant="primary" onClick={save} disabled={saving}>
            {saving && <Loader2 size={14} className="animate-spin" />}
            Save
          </Button>
        </div>
      </Card>
    </div>
  );
}
