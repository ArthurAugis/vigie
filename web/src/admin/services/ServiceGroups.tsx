import { useState } from "react";
import { bytes, count, ratio, share } from "../../format";
import { Meter, Status } from "../../ui";
import type { ServiceView } from "../store";
import type { Reload } from "../useRequest";
import { Certificate } from "./Certificate";
import { KINDS, KindIcon, ORDER } from "./kinds";
import { ServiceDialog } from "./ServiceDialog";

interface Props {
  services: ServiceView[];
  reload: Reload;
  showNode: boolean;
  /** Also unfolds the stopped services. */
  expanded?: boolean;
}

const isIdle = (s: ServiceView) => s.state === "stopped" || s.state === "unknown";

/** One group per type: failures first, stopped services folded away. */
export function ServiceGroups({ services, reload, showNode, expanded = false }: Props) {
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
            {(showNode || service.is_public || service.is_private) && (
              <span className="block truncate text-sm text-ink-2">
                {[showNode && service.node_id, service.is_public && "Public", service.is_private && "Only you"]
                  .filter(Boolean)
                  .join(", ")}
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
