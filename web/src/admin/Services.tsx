import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { api, errorMessage, servicePath, type Action, type Service } from "../api";
import { bytes, count, duration, percent, ratio, share } from "../format";
import { Button, ConfirmButton, Field, inputClass, Meter, Notice, Status } from "../ui";
import type { ServiceView } from "./store";

type Kind = Service["kind"];

/** In display order. */
const KINDS: Record<Kind, { title: string; name: string; icon: string }> = {
  http: {
    title: "Websites",
    name: "Website",
    icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18",
  },
  pterodactyl: {
    title: "Game servers",
    name: "Pterodactyl",
    icon: "M7 7h10a5 5 0 0 1 4.800 6.300l-.7 2.600a2.500 2.500 0 0 1-4.300 1L15 15H9l-1.800 1.900a2.500 2.500 0 0 1-4.300-1l-.7-2.600A5 5 0 0 1 7 7M8 9.500v3M6.500 11h3M15.500 10v.01M17.500 12v.01",
  },
  pm2: {
    title: "PM2",
    name: "PM2",
    icon: "M4 5h16v14H4zM8 10l2.500 2.500L8 15M13 15h3",
  },
  docker: {
    title: "Docker",
    name: "Docker",
    icon: "M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.500 8-4.500M12 12v9",
  },
};
const ORDER = Object.keys(KINDS) as Kind[];

function KindIcon({ kind }: { kind: Kind }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={20}
      height={20}
      className="shrink-0 text-accent"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d={KINDS[kind].icon} />
    </svg>
  );
}

interface Props {
  services: ServiceView[];
  reload: () => Promise<void>;
}

export function Services({ services, nodes, reload }: Props & { nodes: string[] }) {
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState<Kind>();
  const needle = search.trim().toLowerCase();
  const shown = services.filter(
    (s) =>
      (!kind || s.kind === kind) && `${s.title} ${s.name} ${s.node_id}`.toLowerCase().includes(needle),
  );
  return (
    <section className="space-y-6">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="mr-auto text-lg">Services</h1>
        <input
          type="search"
          aria-label="Search for a service"
          placeholder="Name or server"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          className={`${inputClass} sm:max-w-60`}
        />
      </div>
      <div role="group" aria-label="Type" className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {ORDER.map((id) => (
          <KindTile
            key={id}
            kind={id}
            services={services.filter((s) => s.kind === id)}
            selected={kind === id}
            onClick={() => setKind(kind === id ? undefined : id)}
          />
        ))}
      </div>
      {(!kind || kind === "http") && !needle && <AddWebsite nodes={nodes} reload={reload} />}
      {shown.length === 0 ? (
        <p className="max-w-prose text-sm text-ink-2">
          {needle
            ? "No service matches this search."
            : kind === "http"
              ? "No website yet."
              : "Nothing detected. Containers, game servers and PM2 applications appear on their own."}
        </p>
      ) : (
        <ServiceGroups services={shown} reload={reload} showNode={nodes.length > 1} expanded={needle !== ""} />
      )}
    </section>
  );
}

const isIdle = (s: ServiceView) => s.state === "stopped" || s.state === "unknown";
const failures = (services: ServiceView[]) => services.filter((s) => s.state === "errored").length;

function KindTile({
  kind,
  services,
  selected,
  onClick,
}: {
  kind: Kind;
  services: ServiceView[];
  selected: boolean;
  onClick: () => void;
}) {
  const failed = failures(services);
  const running = services.filter((s) => s.state === "running").length;
  return (
    <button
      type="button"
      aria-pressed={selected}
      onClick={onClick}
      className="rounded-lg border border-line bg-surface p-4 text-left transition-colors hover:bg-raised aria-pressed:border-accent aria-pressed:bg-raised"
    >
      <span className="flex items-center gap-2 text-sm font-medium">
        <KindIcon kind={kind} />
        <span className="truncate">{KINDS[kind].title}</span>
      </span>
      <span className="mt-2 block text-2xl font-semibold tabular-nums">
        {count(running)}
        <span className="text-base font-normal text-ink-2"> / {count(services.length)} running</span>
      </span>
      <span className={`block text-sm ${failed > 0 ? "text-critical" : "text-ink-2"}`}>
        {failed > 0 ? `${count(failed)} failed` : services.length > 0 ? "No failure" : "None"}
      </span>
    </button>
  );
}

/** One group per type: failures first, stopped services folded away. */
export function ServiceGroups({
  services,
  reload,
  showNode,
  expanded = false,
}: Props & { showNode: boolean; expanded?: boolean }) {
  const [openId, setOpenId] = useState<string>();
  const open = services.find((s) => s.id === openId);
  const grid = (items: ServiceView[]) => (
    <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {items.map((service) => (
        <ServiceCard key={service.id} service={service} showNode={showNode} onOpen={() => setOpenId(service.id)} />
      ))}
    </ul>
  );
  if (services.length === 0) return <p className="text-sm text-ink-2">No service detected on this server.</p>;
  return (
    <div className="space-y-8">
      {ORDER.map((kind) => {
        const all = services.filter((s) => s.kind === kind).sort((a, b) => a.title.localeCompare(b.title));
        if (all.length === 0) return null;
        const active = [
          ...all.filter((s) => s.state === "errored"),
          ...all.filter((s) => s.state !== "errored" && !isIdle(s)),
        ];
        const idle = all.filter(isIdle);
        return (
          <section key={kind} className="space-y-3">
            <h2 className="flex items-center gap-2">
              <KindIcon kind={kind} />
              {KINDS[kind].title}
              <span className="font-normal text-ink-2">{count(all.length)}</span>
            </h2>
            {active.length > 0 && grid(active)}
            {idle.length > 0 && (
              <details open={expanded || active.length === 0}>
                <summary className="w-fit py-1 text-sm text-ink-2 hover:text-ink">
                  {count(idle.length)} not running
                </summary>
                <div className="pt-2">{grid(idle)}</div>
              </details>
            )}
          </section>
        );
      })}
      {open && <ServiceDialog key={open.id} service={open} reload={reload} onClose={() => setOpenId(undefined)} />}
    </div>
  );
}

function ServiceCard({ service, showNode, onOpen }: { service: ServiceView; showNode: boolean; onOpen: () => void }) {
  return (
    <li>
      <button
        type="button"
        aria-haspopup="dialog"
        onClick={onOpen}
        className="flex h-full w-full flex-col gap-3 rounded-lg border border-line bg-surface p-4 text-left transition-colors hover:bg-raised/60"
      >
        <span className="flex w-full items-start justify-between gap-3">
          <span className="min-w-0">
            <span className="block truncate font-medium" title={service.title}>
              {service.title}
            </span>
            {(showNode || service.is_public) && (
              <span className="block truncate text-sm text-ink-2">
                {[showNode && service.node_id, service.is_public && "Public"].filter(Boolean).join(", ")}
              </span>
            )}
          </span>
          <Status state={service.state} />
        </span>
        <Summary service={service} />
      </button>
    </li>
  );
}

function Summary({ service: { live, http, host, state } }: { service: ServiceView }) {
  if (http) {
    return http.error ? (
      <span className="break-words text-sm text-critical">{http.error}</span>
    ) : (
      <span className="flex w-full justify-between gap-3 text-sm tabular-nums text-ink-2">
        <span>{count(http.latency_ms)} ms</span>
        <Certificate days={http.ssl_days_left} />
      </span>
    );
  }
  if (!live || state === "unknown") return null;
  if (live.status !== "running") {
    return live.oom_killed ? <span className="text-sm text-critical">Killed: out of memory</span> : null;
  }
  const limit = live.ram_limit ?? host?.ram ?? 0;
  const cpu = live.cpu / (host?.cores ?? 1);
  return (
    <span className="grid w-full grid-cols-2 gap-4">
      <Meter label="CPU" value={cpu} text={share(cpu)} />
      <Meter label="RAM" value={ratio(live.ram, limit)} text={bytes(live.ram)} />
    </span>
  );
}

function Certificate({ days }: { days: number | null }) {
  if (days === null) return null;
  if (days < 0) return <span className="text-critical">Certificate expired</span>;
  return <span className={days < 14 ? "text-warning" : ""}>Certificate: {count(days)} d left</span>;
}

const PROGRESS = { restart: "Restarting…", stop: "Stopping…", start: "Starting…" };
const DONE = { restart: "Service restarted.", stop: "Service stopped.", start: "Service started." };

function ServiceDialog({ service, reload, onClose }: { service: ServiceView; reload: Props["reload"]; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState<Action>();
  const [result, setResult] = useState<{ ok: boolean; text: string }>();
  useEffect(() => dialog.current!.showModal(), []);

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
  const remove = async () => {
    try {
      await api("DELETE", `/api/admin/websites/${encodeURIComponent(service.id)}`);
      await reload();
    } catch (e) {
      setResult({ ok: false, text: errorMessage(e) });
    }
  };

  const reachable = service.state !== "unknown";
  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      // The padding belongs to the content: a click on the dialog itself is on the backdrop.
      onClick={(e) => e.target === dialog.current && dialog.current.close()}
      aria-labelledby="service-title"
      className="m-auto w-[min(34rem,calc(100vw-2rem))] rounded-lg border border-line bg-surface text-ink backdrop:bg-black/50"
    >
      <div className="space-y-6 p-5 sm:p-6">
        <header className="flex items-start gap-3">
          <KindIcon kind={service.kind} />
          <div className="min-w-0 flex-1">
            <h2 id="service-title" className="break-words">
              {service.title}
            </h2>
            <p className="text-sm text-ink-2">
              {KINDS[service.kind].name} on {service.node_id}
            </p>
          </div>
          <Status state={service.state} />
        </header>

        <Details service={service} />

        {service.kind === "http" ? (
          service.is_removable ? (
            <ConfirmButton label="Remove this website" confirm="Confirm removal" onConfirm={() => void remove()} />
          ) : (
            <p className="text-sm text-ink-2">
              Declared in <code>agent.toml</code> on {service.node_id}: remove it there.
            </p>
          )
        ) : (
          <div className="space-y-3">
            <div className="flex flex-wrap gap-2">
              {service.state === "stopped" ? (
                <Button variant="primary" busy={pending !== undefined} onClick={() => run("start")}>
                  Start
                </Button>
              ) : (
                <Button variant="primary" busy={pending !== undefined} disabled={!reachable} onClick={() => run("restart")}>
                  Restart
                </Button>
              )}
              {service.state !== "stopped" && (
                <ConfirmButton
                  label="Stop"
                  confirm="Confirm stop"
                  disabled={!reachable || pending !== undefined}
                  onConfirm={() => void run("stop")}
                />
              )}
            </div>
            {pending && (
              <p role="status" className="text-sm text-ink-2">
                {PROGRESS[pending]}
              </p>
            )}
            {!reachable && <p className="text-sm text-ink-2">Server offline: no action possible.</p>}
            {service.kind === "pterodactyl" && (
              <p className="text-sm text-ink-2">
                Wings may restart a server stopped from here by itself. For a lasting stop, use the Pterodactyl panel.
              </p>
            )}
          </div>
        )}
        {result && <Notice tone={result.ok ? "good" : "critical"}>{result.text}</Notice>}

        <Display service={service} reload={reload} />
        <div className="flex justify-end border-t border-line pt-4">
          <Button onClick={() => dialog.current!.close()}>Close</Button>
        </div>
      </div>
    </dialog>
  );
}

function Details({ service: { live, http, host, name, title } }: { service: ServiceView }) {
  const rows: [string, ReactNode][] = [];
  if (http) {
    rows.push(["Address", http.url], ["Response", http.status_code ?? (http.ok ? "Port open" : "None")]);
    if (http.ok) rows.push(["Response time", `${count(http.latency_ms)} ms`]);
    if (http.ssl_days_left !== null) rows.push(["Certificate", <Certificate days={http.ssl_days_left} />]);
    if (http.error) rows.push(["Error", <span className="text-critical">{http.error}</span>]);
  }
  if (live) {
    if (title !== live.id) rows.push(["Identifier", live.id]);
    if (live.status === "running") {
      const cores = host ? `, ${share(live.cpu / host.cores)} of the server` : "";
      rows.push(["Processor", `${percent(live.cpu)} of a core${cores}`]);
      rows.push(["Memory", bytes(live.ram) + (live.ram_limit ? ` of ${bytes(live.ram_limit)}` : "")]);
    }
    if (live.uptime_sec !== null) rows.push(["Running for", duration(live.uptime_sec)]);
    rows.push(["Restarts", count(live.restarts)]);
    if (live.oom_killed) rows.push(["Last stop", <span className="text-critical">Out of memory</span>]);
  }
  if (rows.length === 0) rows.push(["Identifier", name]);
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-1.5 text-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-ink-2">{label}</dt>
          <dd className="break-words text-right tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function Display({ service, reload }: { service: ServiceView; reload: Props["reload"] }) {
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
    <form onSubmit={save} className="space-y-3 border-t border-line pt-5">
      <Field label="Display name" hint="Used here, in Discord alerts and on the public page.">
        <input
          className={inputClass}
          value={label}
          maxLength={100}
          placeholder={service.live?.name ?? service.name}
          onChange={(e) => setLabel(e.target.value)}
        />
      </Field>
      <label className="flex min-h-9 items-center gap-2 text-sm">
        <input type="checkbox" checked={isPublic} onChange={(e) => setIsPublic(e.target.checked)} className="size-4" />
        Show on the public page
      </label>
      {error && <Notice tone="critical">{error}</Notice>}
      <Button type="submit" busy={busy} disabled={!changed}>
        Save
      </Button>
    </form>
  );
}

function AddWebsite({ nodes, reload }: { nodes: string[]; reload: Props["reload"] }) {
  const [url, setUrl] = useState("");
  const [node, setNode] = useState(nodes[0] ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  if (nodes.length === 0) return null;

  const add = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      await api("POST", "/api/admin/websites", { node_id: node, url });
      setUrl("");
      await reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={add} className="space-y-3 rounded-lg border border-line bg-surface p-4">
      <div className="flex flex-wrap items-end gap-3">
        <div className="min-w-56 flex-1">
          <Field label="Monitor a website">
            <input
              className={inputClass}
              value={url}
              maxLength={500}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="example.com"
              inputMode="url"
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
              required
            />
          </Field>
        </div>
        {nodes.length > 1 && (
          <Field label="Checked from">
            <select className={inputClass} value={node} onChange={(e) => setNode(e.target.value)}>
              {nodes.map((id) => (
                <option key={id}>{id}</option>
              ))}
            </select>
          </Field>
        )}
        <Button type="submit" variant="primary" busy={busy} disabled={!url.trim()}>
          Add
        </Button>
      </div>
      {error && <Notice tone="critical">{error}</Notice>}
    </form>
  );
}
