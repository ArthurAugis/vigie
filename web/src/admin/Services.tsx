import { useEffect, useState, type FormEvent } from "react";
import { api, errorMessage, servicePath, type Action } from "../api";
import { bytes, count, duration, percent } from "../format";
import { Button, Field, inputClass, Notice, Status } from "../ui";
import type { ServiceView } from "./store";

const KINDS = { docker: "Docker", pterodactyl: "Pterodactyl", pm2: "PM2", http: "Probe" };

interface Props {
  services: ServiceView[];
  reload: () => Promise<void>;
}

export function Services({ services, reload }: Props) {
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState("");
  const [state, setState] = useState("");
  const needle = search.trim().toLowerCase();
  const shown = services.filter(
    (s) =>
      (!kind || s.kind === kind) &&
      (!state || s.state === state) &&
      `${s.name} ${s.node_id} ${s.public_label ?? ""}`.toLowerCase().includes(needle),
  );
  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="mr-auto text-lg">Services</h1>
        <input
          type="search"
          aria-label="Search for a service"
          placeholder="Name or server"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          className={`${inputClass} sm:max-w-52`}
        />
        <select aria-label="Type" value={kind} onChange={(e) => setKind(e.target.value)} className={`${inputClass} max-w-44 flex-1`}>
          <option value="">All types</option>
          {Object.entries(KINDS).map(([id, label]) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
        <select aria-label="Status" value={state} onChange={(e) => setState(e.target.value)} className={`${inputClass} max-w-44 flex-1`}>
          <option value="">All statuses</option>
          <option value="running">Running</option>
          <option value="errored">Failed</option>
          <option value="stopped">Stopped</option>
          <option value="unknown">Unknown</option>
        </select>
      </div>
      {services.length > 0 && shown.length === 0 ? (
        <p className="text-sm text-ink-2">No service matches these filters.</p>
      ) : (
        <ServiceList services={shown} reload={reload} showNode />
      )}
    </section>
  );
}

export function ServiceList({ services, reload, showNode }: Props & { showNode: boolean }) {
  if (services.length === 0) {
    return (
      <p className="max-w-prose text-sm text-ink-2">
        No service detected. Containers and PM2 applications appear on their own; websites are
        declared under <code>[[http_checks]]</code> in <code>agent.toml</code>.
      </p>
    );
  }
  return (
    <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
      {services.map((service) => (
        <ServiceRow key={service.id} service={service} reload={reload} showNode={showNode} />
      ))}
    </ul>
  );
}

const restarts = (n: number) => `${count(n)} restart${n === 1 ? "" : "s"}`;

function measures({ live, http }: ServiceView): string[] {
  if (http) {
    return [
      http.status_code === null ? "" : `Status ${http.status_code}`,
      http.ok ? `${count(http.latency_ms)} ms` : "",
      http.ssl_days_left === null
        ? ""
        : http.ssl_days_left < 0
          ? "Certificate expired"
          : `Certificate ${http.ssl_days_left} d`,
    ];
  }
  if (!live || live.status !== "running") return [live && live.restarts > 0 ? restarts(live.restarts) : ""];
  return [
    `CPU ${percent(live.cpu)}`,
    `RAM ${bytes(live.ram)}${live.ram_limit ? ` of ${bytes(live.ram_limit)}` : ""}`,
    live.uptime_sec === null ? "" : `Up ${duration(live.uptime_sec)}`,
    live.restarts > 0 ? restarts(live.restarts) : "",
  ];
}

const PROGRESS = { restart: "Restarting…", stop: "Stopping…", start: "Starting…" };
const DONE = { restart: "Service restarted.", stop: "Service stopped.", start: "Service started." };

function ServiceRow({ service, reload, showNode }: { service: ServiceView; reload: Props["reload"]; showNode: boolean }) {
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState<Action>();
  const [result, setResult] = useState<{ ok: boolean; text: string }>();
  const panel = `panel-${service.id}`;

  const run = async (action: Action) => {
    setPending(action);
    setResult(undefined);
    try {
      const reply = await api<{ success: boolean; message: string }>("POST", `${servicePath(service.id)}/action`, { action });
      setResult({ ok: reply.success, text: reply.success ? DONE[action] : reply.message });
    } catch (e) {
      setResult({ ok: false, text: errorMessage(e) });
    } finally {
      setPending(undefined);
    }
  };

  const controllable = service.kind !== "http";
  const reachable = service.state !== "unknown";
  return (
    <li className="p-4">
      <div className="grid items-center gap-x-6 gap-y-2 md:grid-cols-[minmax(0,1.2fr)_7.5rem_minmax(0,1.6fr)_13rem]">
        <div className="min-w-0">
          <p className="truncate font-medium" title={service.name}>
            {service.name}
          </p>
          <p className="truncate text-sm text-ink-2">
            {KINDS[service.kind]}
            {showNode && ` on ${service.node_id}`}
            {service.is_public && ", public"}
          </p>
        </div>
        <Status state={service.state} />
        <p className="flex flex-wrap gap-x-4 text-sm tabular-nums text-ink-2">
          {measures(service)
            .filter(Boolean)
            .map((text) => (
              <span key={text}>{text}</span>
            ))}
        </p>
        <div className="flex gap-2 md:justify-end">
          {controllable && (
            <Button busy={pending !== undefined} disabled={!reachable} onClick={() => run("restart")}>
              {pending ? PROGRESS[pending] : "Restart"}
            </Button>
          )}
          <Button aria-expanded={open} aria-controls={panel} onClick={() => setOpen(!open)}>
            {open ? "Close" : "Manage"}
          </Button>
        </div>
      </div>
      {service.http?.error && <p className="mt-2 break-words text-sm text-critical">{service.http.error}</p>}
      {service.live?.oom_killed && <p className="mt-2 text-sm text-critical">Killed: out of memory.</p>}
      {result && (
        <div className="mt-3">
          <Notice tone={result.ok ? "good" : "critical"}>{result.text}</Notice>
        </div>
      )}
      {open && (
        <div id={panel} className="mt-4 grid gap-6 border-t border-line pt-4 md:grid-cols-2">
          <PublicSettings service={service} reload={reload} />
          {controllable ? (
            <div className="space-y-3">
              <h3 className="text-sm">Control</h3>
              <div className="flex flex-wrap gap-2">
                <Button disabled={!reachable || pending !== undefined || service.state === "running"} onClick={() => run("start")}>
                  Start
                </Button>
                <ConfirmButton
                  label="Stop"
                  confirm="Confirm stop"
                  disabled={!reachable || pending !== undefined || service.state === "stopped"}
                  onConfirm={() => run("stop")}
                />
              </div>
              {!reachable && <p className="text-sm text-ink-2">Server offline: no action possible.</p>}
              {service.kind === "pterodactyl" && (
                <p className="text-sm text-ink-2">
                  Wings may restart a server stopped from here by itself. For a lasting stop, use the
                  Pterodactyl panel.
                </p>
              )}
            </div>
          ) : (
            service.http && (
              <div className="space-y-1 text-sm">
                <h3>Probed address</h3>
                <p className="break-all text-ink-2">{service.http.url}</p>
              </div>
            )
          )}
        </div>
      )}
    </li>
  );
}

function PublicSettings({ service, reload }: { service: ServiceView; reload: Props["reload"] }) {
  const [isPublic, setIsPublic] = useState(service.is_public);
  const [label, setLabel] = useState(service.public_label ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const changed = isPublic !== service.is_public || label.trim() !== (service.public_label ?? "");

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      await api("PATCH", servicePath(service.id), { is_public: isPublic, public_label: label });
      await reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={save} className="space-y-3">
      <h3 className="text-sm">Public page</h3>
      <label className="flex min-h-9 items-center gap-2 text-sm">
        <input type="checkbox" checked={isPublic} onChange={(e) => setIsPublic(e.target.checked)} className="size-4" />
        Show this service to visitors
      </label>
      <Field label="Display name">
        <input className={inputClass} value={label} maxLength={100} placeholder={service.name} onChange={(e) => setLabel(e.target.value)} />
      </Field>
      {error && <Notice tone="critical">{error}</Notice>}
      <Button type="submit" variant="primary" busy={busy} disabled={!changed}>
        Save
      </Button>
    </form>
  );
}

/** Two clicks, without a modal; the request cancels itself after 5 s. */
export function ConfirmButton({
  label,
  confirm,
  disabled,
  onConfirm,
}: {
  label: string;
  confirm: string;
  disabled?: boolean;
  onConfirm: () => void;
}) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(false), 5000);
    return () => clearTimeout(timer);
  }, [armed]);
  return (
    <Button
      variant={armed ? "danger" : "quiet"}
      disabled={disabled}
      onClick={() => {
        if (armed) onConfirm();
        setArmed(!armed);
      }}
    >
      {armed ? confirm : label}
    </Button>
  );
}
