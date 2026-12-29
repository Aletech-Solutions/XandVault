// Typed client for the XandVault node REST API.

export type GameLocation =
  | "local"
  | "remote"
  | "transferring_out"
  | "transferring_in";

/** A ready-to-play folder, or a setup/repack/archive still to be installed. */
export type GameKind = "installed" | "installer";

export interface Game {
  id: string;
  title: string;
  folder_path: string;
  size_bytes: number;
  file_count: number;
  manifest_hash: string | null;
  location: GameLocation;
  remote_peer_id: string | null;
  cover_image_path: string | null;
  hero_image_path: string | null;
  description: string | null;
  genres: string[];
  developers: string[];
  publishers: string[];
  release_year: number | null;
  /** Missing from nodes older than the installers feature. */
  kind?: GameKind;
  added_at: string;
  updated_at: string;
}

export type TransferDirection = "outbound" | "inbound";
export type TransferStatus =
  | "pending"
  | "building_manifest"
  | "copying"
  | "verifying"
  | "committing"
  | "completed"
  | "failed"
  | "cancelled";

export interface Transfer {
  id: string;
  game_id: string;
  game_title: string;
  direction: TransferDirection;
  peer_id: string;
  status: TransferStatus;
  bytes_total: number;
  bytes_done: number;
  error_message: string | null;
  started_at: string;
  completed_at: string | null;
}

export interface Peer {
  id: string;
  name: string;
  base_url: string;
  last_seen_at: string | null;
}

export type FolderKind = "games" | "installers";

export interface WatchedFolder {
  id: string;
  path: string;
  enabled: boolean;
  kind: FolderKind;
}

/** Whether an installer can be started on the vault PC, and why not. */
export interface InstallerState {
  id: string;
  setup: string | null;
  problem: string | null;
}

export interface Settings {
  node_name: string;
  bind_addr: string;
  advertised_host: string;
  webdav_port: number;
  storage_root: string;
  rclone_path: string;
  api_token: string;
  sgdb_api_key: string | null;
  rclone_ok: boolean;
  rclone_version: string | null;
}

export interface MetadataSearchResult {
  external_id: string;
  title: string;
  provider: string;
  cover_url: string | null;
  cover_url_fallbacks: string[];
  release_year: number | null;
}

export interface DiskUsageInfo {
  path: string;
  total_bytes: number;
  available_bytes: number;
  used_bytes: number;
  used_percent: number;
}

const TOKEN_KEY = "xandvault_token";

export interface CoverScanGame {
  id: string;
  title: string;
}

export interface CoverScanStatus {
  running: boolean;
  replace_existing: boolean;
  kind: GameKind | null;
  /** True for a scan that also fills in text (the Installers page). */
  details: boolean;
  started_at: string | null;
  finished_at: string | null;
  total: number;
  done: number;
  current: string | null;
  found: CoverScanGame[];
  missing: CoverScanGame[];
  failed: (CoverScanGame & { error: string })[];
}

/** Google Images search for a game's cover, opened in the user's browser. */
export function googleCoverSearchUrl(title: string): string {
  return `https://www.google.com/search?udm=2&q=${encodeURIComponent(`${title} game cover art`)}`;
}

export function getToken(): string {
  return localStorage.getItem(TOKEN_KEY) ?? "";
}
export function setToken(t: string) {
  localStorage.setItem(TOKEN_KEY, t);
}

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function req<T>(
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${getToken()}`,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    let msg = res.statusText;
    try {
      const j = await res.json();
      msg = j.error ?? msg;
    } catch {
      /* ignore */
    }
    throw new ApiError(res.status, msg);
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

async function reqUpload<T>(path: string, file: File): Promise<T> {
  const form = new FormData();
  form.append("file", file);
  const res = await fetch(`/api${path}`, {
    method: "POST",
    headers: { Authorization: `Bearer ${getToken()}` },
    body: form,
  });
  if (!res.ok) {
    let msg = res.statusText;
    try {
      const j = await res.json();
      msg = j.error ?? msg;
    } catch {
      /* ignore */
    }
    throw new ApiError(res.status, msg);
  }
  return (await res.json()) as T;
}

export const api = {
  health: () => fetch("/api/health").then((r) => r.ok),

  games: () => req<Game[]>("GET", "/games"),
  installers: () => req<Game[]>("GET", "/games?kind=installer"),
  installerStates: () => req<InstallerState[]>("GET", "/installers/state"),
  /** Starts the setup program on the vault PC's own screen. */
  installGame: (id: string) =>
    req<{ ok: boolean; launched: string }>("POST", `/games/${id}/install`),
  game: (id: string) => req<Game>("GET", `/games/${id}`),
  deleteGame: (id: string) => req<void>("DELETE", `/games/${id}`),
  enrichGame: (id: string, force = false) =>
    req<Game>("POST", `/games/${id}/enrich`, { force }),
  searchMetadata: (query: string, provider = "steam") =>
    req<MetadataSearchResult[]>("POST", "/metadata/search", { query, provider }),
  applyMetadata: (
    id: string,
    provider: string,
    external_id: string,
    force = false,
  ) =>
    req<Game>("POST", `/games/${id}/apply-metadata`, {
      provider,
      external_id,
      force,
    }),
  updateGame: (
    id: string,
    patch: {
      title?: string;
      description?: string;
      genres?: string[];
      developers?: string[];
      publishers?: string[];
      release_year?: number;
    },
  ) => req<Game>("PATCH", `/games/${id}`, patch),
  uploadGameImage: (id: string, kind: "cover" | "hero", file: File) =>
    reqUpload<Game>(`/games/${id}/image/${kind}`, file),
  archiveGame: (id: string, peer_id: string, delete_after = true) =>
    req<Transfer>("POST", `/games/${id}/archive`, { peer_id, delete_after }),
  restoreGame: (id: string) => req<Transfer>("POST", `/games/${id}/restore`),

  coverScanStatus: () => req<CoverScanStatus>("GET", "/covers/scan"),
  startCoverScan: (replace_existing = false) =>
    req<CoverScanStatus>("POST", "/covers/scan", {
      replace_existing,
      kind: "installed",
    }),
  startInstallerMetadataScan: () =>
    req<CoverScanStatus>("POST", "/covers/scan", {
      kind: "installer",
      details: true,
    }),

  transfers: () => req<Transfer[]>("GET", "/transfers"),
  cancelTransfer: (id: string) =>
    req<void>("POST", `/transfers/${id}/cancel`),
  deleteTransfer: (id: string) => req<void>("DELETE", `/transfers/${id}`),
  clearFinishedTransfers: () =>
    req<{ ok: boolean; cleared: number }>("POST", "/transfers/clear"),

  peers: () => req<Peer[]>("GET", "/peers"),
  addPeer: (name: string, base_url: string, api_token: string) =>
    req<Peer>("POST", "/peers", { name, base_url, api_token }),
  deletePeer: (id: string) => req<void>("DELETE", `/peers/${id}`),

  folders: () => req<WatchedFolder[]>("GET", "/folders"),
  addFolder: (path: string, kind: FolderKind = "games") =>
    req<WatchedFolder>("POST", "/folders", { path, enabled: true, kind }),
  deleteFolder: (id: string) => req<void>("DELETE", `/folders/${id}`),
  scan: () => req<{ added: number }>("POST", "/scan"),

  settings: () => req<Settings>("GET", "/settings"),
  updateSettings: (patch: Partial<Settings>) =>
    req<Settings>("PUT", "/settings", patch),

  storage: () => req<DiskUsageInfo[]>("GET", "/storage"),
};

export function formatBytes(n: number): string {
  if (n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(Math.floor(Math.log(n) / Math.log(1024)), units.length - 1);
  return `${(n / Math.pow(1024, i)).toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}
