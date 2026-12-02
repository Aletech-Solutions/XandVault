import { useEffect, useState } from "react";
import { Copy, CheckCircle2, XCircle, Save, HardDrive } from "lucide-react";
import { api, formatBytes, type DiskUsageInfo, type Settings } from "../api";
import { Badge, Button, Card, Input } from "../ui";
import { Header } from "./GamesPage";

export default function SettingsPage() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [copied, setCopied] = useState(false);
  const [drives, setDrives] = useState<DiskUsageInfo[] | null>(null);

  // Editable fields
  const [nodeName, setNodeName] = useState("");
  const [advertisedHost, setAdvertisedHost] = useState("");
  const [webdavPort, setWebdavPort] = useState(8788);
  const [storageRoot, setStorageRoot] = useState("");
  const [rclonePath, setRclonePath] = useState("");
  const [sgdbKey, setSgdbKey] = useState("");

  async function load() {
    try {
      const s = await api.settings();
      setSettings(s);
      setNodeName(s.node_name);
      setAdvertisedHost(s.advertised_host);
      setWebdavPort(s.webdav_port);
      setStorageRoot(s.storage_root);
      setRclonePath(s.rclone_path);
      setSgdbKey(s.sgdb_api_key ?? "");
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => {
    load();
    api.storage().then(setDrives).catch(() => setDrives([]));
  }, []);

  async function save() {
    setSaving(true);
    setError(null);
    try {
      const s = await api.updateSettings({
        node_name: nodeName,
        advertised_host: advertisedHost,
        webdav_port: webdavPort,
        storage_root: storageRoot,
        rclone_path: rclonePath,
        sgdb_api_key: sgdbKey,
      });
      setSettings(s);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  if (!settings) {
    return <div className="py-16 text-center text-vault-muted">Loading…</div>;
  }

  return (
    <div>
      <Header title="Settings" subtitle="Node configuration" />

      {error && (
        <div className="mb-4 rounded-lg border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-300">
          {error}
        </div>
      )}

      <div className="space-y-4">
        <Card className="p-5">
          <h2 className="mb-4 text-sm font-semibold uppercase tracking-wide text-vault-muted">
            Identity & Network
          </h2>
          <div className="grid grid-cols-2 gap-4">
            <Field label="Node name">
              <Input
                value={nodeName}
                onChange={(e) => setNodeName(e.target.value)}
              />
            </Field>
            <Field label="Bind address (restart required)">
              <Input value={settings.bind_addr} disabled />
            </Field>
            <Field label="Advertised host (peers reach this node)">
              <Input
                value={advertisedHost}
                onChange={(e) => setAdvertisedHost(e.target.value)}
              />
            </Field>
            <Field label="WebDAV port">
              <Input
                type="number"
                value={webdavPort}
                onChange={(e) => setWebdavPort(Number(e.target.value))}
              />
            </Field>
          </div>
        </Card>

        <Card className="p-5">
          <h2 className="mb-4 text-sm font-semibold uppercase tracking-wide text-vault-muted">
            Storage & Transfer
          </h2>
          <div className="space-y-4">
            <Field label="Storage root (inbound games land here)">
              <Input
                value={storageRoot}
                onChange={(e) => setStorageRoot(e.target.value)}
              />
            </Field>
            <Field label="rclone binary path">
              <div className="flex items-center gap-2">
                <Input
                  value={rclonePath}
                  onChange={(e) => setRclonePath(e.target.value)}
                />
                {settings.rclone_ok ? (
                  <Badge tone="green">
                    <CheckCircle2 size={12} />{" "}
                    {settings.rclone_version ?? "ok"}
                  </Badge>
                ) : (
                  <Badge tone="red">
                    <XCircle size={12} /> not found
                  </Badge>
                )}
              </div>
            </Field>
          </div>
        </Card>

        <Card className="p-5">
          <h2 className="mb-4 flex items-center gap-2 text-sm font-semibold uppercase tracking-wide text-vault-muted">
            <HardDrive size={14} /> Drives
          </h2>
          {drives === null ? (
            <div className="text-sm text-vault-muted">Reading drives…</div>
          ) : drives.length === 0 ? (
            <div className="text-sm text-vault-muted">No local drives detected.</div>
          ) : (
            <div className="space-y-4">
              {drives.map((d) => (
                <DriveUsageBar key={d.path} drive={d} />
              ))}
            </div>
          )}
        </Card>

        <Card className="p-5">
          <h2 className="mb-4 text-sm font-semibold uppercase tracking-wide text-vault-muted">
            Metadata
          </h2>
          <Field label="SteamGridDB API key (optional, for cover art)">
            <Input
              type="password"
              value={sgdbKey}
              onChange={(e) => setSgdbKey(e.target.value)}
              placeholder="Leave blank to use Wikipedia/Steam only"
            />
          </Field>
        </Card>

        <Card className="p-5">
          <h2 className="mb-4 text-sm font-semibold uppercase tracking-wide text-vault-muted">
            Pairing
          </h2>
          <Field label="This node's API token (give to peers)">
            <div className="flex items-center gap-2">
              <Input value={settings.api_token} readOnly />
              <Button
                onClick={() => {
                  navigator.clipboard.writeText(settings.api_token);
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1500);
                }}
              >
                <Copy size={14} /> {copied ? "Copied" : "Copy"}
              </Button>
            </div>
          </Field>
        </Card>

        <div>
          <Button variant="primary" onClick={save} disabled={saving}>
            <Save size={16} /> {saving ? "Saving…" : "Save changes"}
          </Button>
        </div>
      </div>
    </div>
  );
}

function Field({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div>
      <label className="mb-1 block text-xs text-vault-muted">{label}</label>
      {children}
    </div>
  );
}

function DriveUsageBar({ drive }: { drive: DiskUsageInfo }) {
  const pct = Math.min(100, Math.max(0, drive.used_percent));
  // Green under 75%, amber up to 90%, red beyond — a quick "am I running
  // out of room" cue.
  const barColor =
    pct >= 90 ? "bg-red-500" : pct >= 75 ? "bg-amber-500" : "bg-emerald-500";
  return (
    <div>
      <div className="mb-1 flex items-center justify-between text-xs">
        <span className="font-medium text-vault-text">{drive.path}</span>
        <span className="text-vault-muted">
          {formatBytes(drive.used_bytes)} / {formatBytes(drive.total_bytes)} (
          {pct.toFixed(0)}%)
        </span>
      </div>
      <div className="h-2 w-full overflow-hidden rounded-full bg-black/30">
        <div
          className={`h-full rounded-full ${barColor} transition-all`}
          style={{ width: `${pct}%` }}
        />
      </div>
      <div className="mt-1 text-[11px] text-vault-muted">
        {formatBytes(drive.available_bytes)} free
      </div>
    </div>
  );
}
