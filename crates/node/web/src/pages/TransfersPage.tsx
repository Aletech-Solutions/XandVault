import { useEffect, useState } from "react";
import {
  ArrowLeftRight,
  X,
  ArrowUpFromLine,
  ArrowDownToLine,
  Trash2,
  Eraser,
} from "lucide-react";
import { api, formatBytes, type Transfer } from "../api";
import { Badge, Button, Card, EmptyState, Progress } from "../ui";
import { Header } from "./GamesPage";

const TERMINAL_STATUSES = ["completed", "failed", "cancelled"];

export default function TransfersPage() {
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [clearing, setClearing] = useState(false);

  async function load() {
    try {
      setTransfers(await api.transfers());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    load();
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, []);

  async function cancel(id: string) {
    try {
      await api.cancelTransfer(id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  async function remove(id: string) {
    try {
      await api.deleteTransfer(id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  }

  async function clearFinished() {
    if (!confirm("Clear all completed/failed/cancelled transfer history? Active transfers are left untouched.")) {
      return;
    }
    setClearing(true);
    try {
      await api.clearFinishedTransfers();
      await load();
    } catch (e) {
      setError(String(e));
    } finally {
      setClearing(false);
    }
  }

  const hasFinished = transfers.some((t) => TERMINAL_STATUSES.includes(t.status));

  return (
    <div>
      <Header
        title="Transfers"
        subtitle={`${transfers.length} total`}
        actions={
          hasFinished ? (
            <Button variant="ghost" onClick={clearFinished} disabled={clearing}>
              <Eraser size={16} /> Clear finished
            </Button>
          ) : undefined
        }
      />
      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}
      {loading ? (
        <div className="py-16 text-center text-vault-muted">Loading…</div>
      ) : transfers.length === 0 ? (
        <EmptyState
          icon={<ArrowLeftRight size={40} className="text-vault-border" />}
          title="No transfers yet"
          hint="Archive or restore a game to see live progress here."
        />
      ) : (
        <div className="space-y-3">
          {transfers.map((t) => (
            <TransferRow
              key={t.id}
              t={t}
              onCancel={() => cancel(t.id)}
              onRemove={() => remove(t.id)}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function TransferRow({
  t,
  onCancel,
  onRemove,
}: {
  t: Transfer;
  onCancel: () => void;
  onRemove: () => void;
}) {
  const pct =
    t.bytes_total > 0 ? Math.round((t.bytes_done / t.bytes_total) * 100) : 0;
  const active = !TERMINAL_STATUSES.includes(t.status);

  return (
    <Card className="p-4">
      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          {t.direction === "outbound" ? (
            <ArrowUpFromLine size={16} className="text-amber-300" />
          ) : (
            <ArrowDownToLine size={16} className="text-blue-300" />
          )}
          <span className="font-medium">{t.game_title}</span>
          <StatusBadge status={t.status} />
        </div>
        {active ? (
          <Button variant="ghost" className="!px-2 !py-1" onClick={onCancel}>
            <X size={14} /> Cancel
          </Button>
        ) : (
          <Button
            variant="ghost"
            className="!px-2 !py-1 text-red-400"
            onClick={onRemove}
            title="Remove from history"
          >
            <Trash2 size={14} />
          </Button>
        )}
      </div>

      <div className="mt-3">
        <Progress value={pct} />
        <div className="mt-1 flex justify-between text-xs text-vault-muted">
          <span>
            {formatBytes(t.bytes_done)} / {formatBytes(t.bytes_total)}
          </span>
          <span>{pct}%</span>
        </div>
      </div>

      {t.error_message && (
        <div className="mt-2 text-xs text-red-400">{t.error_message}</div>
      )}
    </Card>
  );
}

function StatusBadge({ status }: { status: Transfer["status"] }) {
  const map: Record<
    Transfer["status"],
    { tone: "green" | "blue" | "amber" | "red" | "default" | "purple"; label: string }
  > = {
    pending: { tone: "default", label: "Pending" },
    building_manifest: { tone: "purple", label: "Hashing" },
    copying: { tone: "amber", label: "Copying" },
    verifying: { tone: "purple", label: "Verifying" },
    committing: { tone: "blue", label: "Committing" },
    completed: { tone: "green", label: "Completed" },
    failed: { tone: "red", label: "Failed" },
    cancelled: { tone: "red", label: "Cancelled" },
  };
  const m = map[status];
  return <Badge tone={m.tone}>{m.label}</Badge>;
}
