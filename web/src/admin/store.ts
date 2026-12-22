import { useCallback, useEffect, useRef, useState } from "react";
import {
  ApiError,
  api,
  errorMessage,
  type HttpResult,
  type LiveEvent,
  type ManagedService,
  type Overview,
  type Service,
} from "../api";
import type { State } from "../ui";

const MAX_ERRORS = 200;

const httpId = (node: string, name: string) => `${node}:http:${name}`;
const managedId = (node: string, s: ManagedService) => `${node}:${s.kind}:${s.id}`;

function apply(overview: Overview, event: LiveEvent): Overview {
  if (event.type === "incident") return overview;
  const nodes = overview.nodes.map((node) => {
    if (node.id !== event.node_id) return node;
    if (event.type === "node_status") {
      const latest = event.status === "offline" ? null : node.latest;
      const last_seen_at = Math.floor(Date.now() / 1000);
      return { ...node, status: event.status, latest, last_seen_at };
    }
    const { timestamp, system, services, http_results } = event;
    return { ...node, status: event.status, latest: { timestamp, system, services, http_results } };
  });
  if (event.type === "node_status" || event.recent_errors.length === 0) {
    return { ...overview, nodes };
  }
  const added = event.recent_errors.map((e) => ({ ...e, node_id: event.node_id })).reverse();
  return { ...overview, nodes, recent_errors: [...added, ...overview.recent_errors].slice(0, MAX_ERRORS) };
}

/** A server or service not seen before requires reading the inventory again. */
function needsReload(overview: Overview, event: LiveEvent): boolean {
  if (event.type === "incident") return true;
  if (!overview.nodes.some((node) => node.id === event.node_id)) return true;
  if (event.type === "node_status") return false;
  const known = new Set(overview.services.map((s) => s.id));
  return (
    event.services.some((s) => !known.has(managedId(event.node_id, s))) ||
    event.http_results.some((h) => !known.has(httpId(event.node_id, h.name)))
  );
}

export function useOverview() {
  const [overview, setOverview] = useState<Overview>();
  const [error, setError] = useState<string>();
  const [signedOut, setSignedOut] = useState(false);
  const [connected, setConnected] = useState(false);
  const current = useRef(overview);
  current.current = overview;

  const reload = useCallback(async () => {
    try {
      setOverview(await api<Overview>("GET", "/api/admin/overview"));
      setError(undefined);
      setSignedOut(false);
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) setSignedOut(true);
      else setError(errorMessage(e));
    }
  }, []);

  useEffect(() => void reload(), [reload]);

  const ready = overview !== undefined && !signedOut;
  useEffect(() => {
    if (!ready) return;
    let socket: WebSocket;
    let retry: ReturnType<typeof setTimeout>;
    let reloadTimer: ReturnType<typeof setTimeout> | undefined;
    let delay = 1000;
    let closed = false;

    const connect = () => {
      socket = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws/admin`);
      socket.onopen = () => {
        delay = 1000;
        setConnected(true);
        void reload();
      };
      socket.onmessage = (message) => {
        const event = JSON.parse(message.data as string) as LiveEvent;
        setOverview((o) => o && apply(o, event));
        if (current.current && needsReload(current.current, event) && !reloadTimer) {
          reloadTimer = setTimeout(() => {
            reloadTimer = undefined;
            void reload();
          }, 500);
        }
      };
      socket.onclose = () => {
        if (closed) return;
        setConnected(false);
        // Reading the inventory again also reveals an expired session.
        retry = setTimeout(() => {
          void reload();
          connect();
        }, delay);
        delay = Math.min(delay * 2, 30_000);
      };
    };
    connect();
    return () => {
      closed = true;
      clearTimeout(retry);
      clearTimeout(reloadTimer);
      socket.close();
    };
  }, [ready, reload]);

  return { overview, error, signedOut, connected, reload };
}

export interface ServiceView extends Service {
  state: State;
  /** Name to display: the chosen one, otherwise the detected one. */
  title: string;
  /** Capacity of the server, to put the usage in proportion. */
  host?: { cores: number; ram: number };
  live?: ManagedService;
  http?: HttpResult;
}

/** Combines the stored configuration with the latest reading. */
export function serviceViews(overview: Overview): ServiceView[] {
  const live = new Map<string, ManagedService>();
  const http = new Map<string, HttpResult>();
  const hosts = new Map<string, ServiceView["host"]>();
  const online = new Set<string>();
  for (const node of overview.nodes) {
    if (node.status !== "offline") online.add(node.id);
    const system = node.latest?.system;
    if (system) hosts.set(node.id, { cores: system.cpu_per_core.length, ram: system.ram_total });
    for (const s of node.latest?.services ?? []) live.set(managedId(node.id, s), s);
    for (const h of node.latest?.http_results ?? []) http.set(httpId(node.id, h.name), h);
  }
  return overview.services.map((service) => {
    const managed = live.get(service.id);
    const check = http.get(service.id);
    const status = managed?.status ?? (check && (check.ok ? "running" : "errored")) ?? service.status;
    return {
      ...service,
      title: service.public_label ?? managed?.name ?? service.name,
      host: hosts.get(service.node_id),
      state: online.has(service.node_id) ? status : "unknown",
      live: managed,
      http: check,
    };
  });
}
