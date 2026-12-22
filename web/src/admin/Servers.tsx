import type { Incident, Node, Overview } from "../api";
import { ago, bytes, count, percent, rate, ratio } from "../format";
import { Meter, Status, StatusIcon } from "../ui";
import type { ServiceView } from "./store";

export function Servers({ overview, services }: { overview: Overview; services: ServiceView[] }) {
  if (overview.nodes.length === 0) return <FirstServer />;
  return (
    <>
      {overview.incidents.length > 0 && (
        <section>
          <h2 className="mb-3 text-lg">Ongoing incidents</h2>
          <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
            {overview.incidents.map((incident) => (
              <IncidentRow key={incident.id} incident={incident} services={services} />
            ))}
          </ul>
        </section>
      )}
      <section>
        <h1 className="mb-3 text-lg">Servers</h1>
        <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
          {overview.nodes.map((node) => (
            <NodeRow key={node.id} node={node} services={services.filter((s) => s.node_id === node.id)} />
          ))}
        </ul>
      </section>
      <details className="max-w-prose space-y-4 text-sm">
        <summary className="w-fit text-ink-2 hover:text-ink">Add a server</summary>
        <Instructions />
      </details>
    </>
  );
}

function IncidentRow({ incident, services }: { incident: Incident; services: ServiceView[] }) {
  const service = services.find((s) => s.id === incident.service_id);
  const critical = incident.severity === "critical";
  return (
    <li className="flex items-start gap-3 p-4 text-sm">
      <StatusIcon icon={critical ? "down" : "warning"} tone={critical ? "critical" : "warning"} />
      <div className="min-w-0 flex-1 break-words">
        <p className="font-medium">
          {service ? `${service.name}: ` : ""}
          {incident.title}
        </p>
        {incident.details && <p className="text-ink-2">{incident.details}</p>}
      </div>
      <div className="text-right text-ink-2">
        <p>{incident.node_id}</p>
        <p className="whitespace-nowrap">{ago(incident.started_at)}</p>
      </div>
    </li>
  );
}

export const diskTotals = (node: Node) =>
  (node.latest?.system.disks ?? []).reduce(
    (sum, disk) => ({ used: sum.used + disk.used, total: sum.total + disk.total }),
    { used: 0, total: 0 },
  );

function NodeRow({ node, services }: { node: Node; services: ServiceView[] }) {
  const system = node.latest?.system;
  const disk = diskTotals(node);
  const failing = services.filter((s) => s.state === "errored").length;
  return (
    <li>
      <a
        href={`/admin/servers/${encodeURIComponent(node.id)}`}
        className="grid items-center gap-x-6 gap-y-4 p-4 hover:bg-raised/50 md:grid-cols-[minmax(0,1.3fr)_minmax(0,2.4fr)_9rem]"
      >
        <div className="flex min-w-0 items-start justify-between gap-4 md:block">
          <div className="min-w-0">
            <p className="truncate font-medium">{node.name}</p>
            <p className="truncate text-sm text-ink-2">{node.os_info}</p>
          </div>
          <Status state={node.status} />
        </div>
        {system ? (
          <div className="grid grid-cols-3 gap-4">
            <Meter label="CPU" value={system.cpu_percent} text={percent(system.cpu_percent)} />
            <Meter
              label="RAM"
              value={ratio(system.ram_used, system.ram_total)}
              text={percent(ratio(system.ram_used, system.ram_total))}
            />
            <Meter label="Disk" value={ratio(disk.used, disk.total)} text={percent(ratio(disk.used, disk.total))} />
          </div>
        ) : (
          <p className="text-sm text-ink-2">
            {node.status === "offline" ? `Last seen ${ago(node.last_seen_at)}` : "Waiting for the first reading"}
          </p>
        )}
        <div className="flex justify-between gap-4 text-sm text-ink-2 md:block md:text-right">
          <p>
            {count(services.length)} service{services.length > 1 ? "s" : ""}
            {failing > 0 && <span className="text-critical">, {failing} failed</span>}
          </p>
          {system && (
            <p className="tabular-nums" title={`Received ${rate(system.net_rx)}, sent ${rate(system.net_tx)}`}>
              {bytes(system.net_rx + system.net_tx)}/s
            </p>
          )}
        </div>
      </a>
    </li>
  );
}

/** Repository that published this binary; missing from a local build. */
const REPO = import.meta.env.VITE_REPO as string | undefined;

function FirstServer() {
  return (
    <section className="max-w-prose space-y-4">
      <h1 className="text-2xl">Connect a first server</h1>
      <Instructions />
    </section>
  );
}

function Instructions() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  if (REPO) {
    return (
      <>
        <p>
          Run this command on the machine to monitor. It will ask for the{" "}
          <code>agent_token</code> value from <code>/etc/vigie/hub.toml</code> on the hub, then the
          server will appear here on its own.
        </p>
        <pre className="overflow-x-auto rounded-lg border border-line bg-surface p-4 text-sm">
          {`curl -fsSL https://github.com/${REPO}/releases/latest/download/install.sh | sudo sh -s -- agent --hub ${scheme}://${location.host}`}
        </pre>
      </>
    );
  }
  return (
    <>
      <p>
        On the machine to monitor, create <code>/etc/vigie/agent.toml</code> with the hub's{" "}
        <code>agent_token</code> value, then run <code>vigie agent</code>. The server will appear
        here on its own.
      </p>
      <pre className="overflow-x-auto rounded-lg border border-line bg-surface p-4 text-sm">
        {`[agent]
server_name = "my-server"
hub_url = "${scheme}://${location.host}/ws/agent"
token = "..."`}
      </pre>
    </>
  );
}
