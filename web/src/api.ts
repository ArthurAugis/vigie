import type { Outage } from "./timeline";

export type NodeStatus = "online" | "degraded" | "offline";
export type ServiceStatus = "running" | "stopped" | "errored";
export type ManagedKind = "docker" | "pterodactyl" | "pm2";
export type Action = "restart" | "stop" | "start";

export interface SystemMetrics {
  cpu_percent: number;
  cpu_per_core: number[];
  load_avg: [number, number, number];
  ram_used: number;
  ram_total: number;
  swap_used: number;
  swap_total: number;
  disks: { mount: string; used: number; total: number }[];
  net_rx: number;
  net_tx: number;
}

export interface ManagedService {
  kind: ManagedKind;
  id: string;
  name: string;
  status: ServiceStatus;
  cpu: number;
  ram: number;
  ram_limit: number | null;
  restarts: number;
  uptime_sec: number | null;
  oom_killed: boolean;
}

export interface HttpResult {
  name: string;
  url: string;
  status_code: number | null;
  latency_ms: number;
  ssl_days_left: number | null;
  ok: boolean;
  error: string | null;
}

export interface Telemetry {
  timestamp: number;
  system: SystemMetrics;
  services: ManagedService[];
  http_results: HttpResult[];
}

export interface Node {
  id: string;
  name: string;
  hostname: string;
  os_info: string;
  last_seen_at: number;
  created_at: number;
  status: NodeStatus;
  latest: Telemetry | null;
}

export interface Service {
  id: string;
  node_id: string;
  kind: ManagedKind | "http";
  name: string;
  /** `pending`: website added a moment ago, not probed yet. */
  status: ServiceStatus | "pending";
  is_public: boolean;
  /** Name chosen by an administrator, shown everywhere. */
  public_label: string | null;
  updated_at: number;
  /** Website added in the panel. */
  is_removable: boolean;
  /** Only seen by the reader. */
  is_private: boolean;
  /** On the status page of the reader. */
  is_followed: boolean;
}

export interface Incident {
  id: number;
  service_id: string | null;
  node_id: string | null;
  severity: "warning" | "critical";
  title: string;
  details: string | null;
  started_at: number;
}

export interface ErrorLog {
  source: ManagedKind;
  service_name: string;
  message: string;
  timestamp: number;
}

export interface NodeError extends ErrorLog {
  node_id: string;
}

export interface User {
  id: number;
  username: string;
  totp_enabled: boolean;
  created_at: number;
}

export interface HubSettings {
  /** The address itself never leaves the hub. */
  webhook_set: boolean;
  grace_sec: number;
  cpu_percent: number;
  ram_percent: number;
  disk_percent: number;
  retention_days: number;
}

export interface Overview {
  nodes: Node[];
  services: Service[];
  incidents: Incident[];
  recent_errors: NodeError[];
  maintenance: string | null;
  settings: HubSettings;
  user_id: number;
  users: User[];
}

export interface MetricPoint {
  ts: number;
  cpu_percent: number;
  ram_used_bytes: number;
  ram_total_bytes: number;
  disk_used_bytes: number;
  disk_total_bytes: number;
  net_rx_bytes: number;
  net_tx_bytes: number;
}

export type LiveEvent =
  | ({ type: "telemetry"; node_id: string; status: NodeStatus; recent_errors: ErrorLog[] } & Telemetry)
  | { type: "node_status"; node_id: string; status: NodeStatus }
  | { type: "incident"; node_id: string; title: string; resolved: boolean };

export interface StatusPage {
  status: "operational" | "degraded" | "offline";
  maintenance: string | null;
  /** Period covered. */
  days: number;
  services: {
    name: string;
    status: "operational" | "offline" | "pending";
    /** Empty: none. Services of a category follow each other. */
    category: string;
    monitored_since: number;
    outages: Outage[];
  }[];
  incidents: { service: string; severity: string; title: string; started_at: number }[];
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly totpRequired = false,
  ) {
    super(message);
  }
}

export async function api<T = void>(method: string, path: string, body?: unknown): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, {
      method,
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError(0, "The hub is not responding. Check your connection.");
  }
  const data = await response.json().catch(() => undefined);
  if (!response.ok) {
    throw new ApiError(response.status, data?.error ?? `Error ${response.status}`, data?.totp_required === true);
  }
  return data as T;
}

export const servicePath = (id: string) => `/api/admin/services/${encodeURIComponent(id)}`;
export const nodePath = (id: string) => `/api/admin/nodes/${encodeURIComponent(id)}`;

export const errorMessage = (e: unknown) => (e instanceof Error ? e.message : String(e));
