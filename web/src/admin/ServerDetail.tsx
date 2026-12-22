import { useEffect, useState } from "react";
import { api, errorMessage, nodePath, type MetricPoint, type Node } from "../api";
import { ago, bytes, load, percent, rate, ratio } from "../format";
import { Button, ConfirmButton, Meter, Notice, Skeleton, Status } from "../ui";
import { Chart, RANGES, type Range } from "./Chart";
import { navigate } from "./route";
import { ServiceGroups } from "./Services";
import type { ServiceView } from "./store";

const REFRESH_MS = { "1h": 10_000, "24h": 60_000, "7d": 300_000 };

interface Props {
  node: Node;
  services: ServiceView[];
  reload: () => Promise<void>;
}

export function ServerDetail({ node, services, reload }: Props) {
  const system = node.latest?.system;
  const [error, setError] = useState<string>();

  const remove = async () => {
    try {
      await api("DELETE", nodePath(node.id));
      navigate("/admin");
      await reload();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="min-w-0">
          <a href="/admin" className="text-sm text-ink-2 underline underline-offset-4 hover:text-ink">
            All servers
          </a>
          <h1 className="mt-2 break-words text-2xl">{node.name}</h1>
          <p className="text-sm text-ink-2">
            {node.hostname}, {node.os_info}
          </p>
        </div>
        <div className="space-y-2 text-right">
          <Status state={node.status} />
          {node.status === "offline" && (
            <p className="text-sm text-ink-2">Last seen {ago(node.last_seen_at)}</p>
          )}
        </div>
      </div>

      {system && (
        <section className="grid gap-x-10 gap-y-6 rounded-lg border border-line bg-surface p-4 sm:p-5 md:grid-cols-2">
          <div className="space-y-4">
            <h2>Processor and memory</h2>
            <Meter label="CPU" value={system.cpu_percent} text={percent(system.cpu_percent)} />
            <Meter
              label="RAM"
              value={ratio(system.ram_used, system.ram_total)}
              text={`${bytes(system.ram_used)} of ${bytes(system.ram_total)}`}
            />
            {system.swap_total > 0 && (
              <Meter
                label="Swap"
                value={ratio(system.swap_used, system.swap_total)}
                text={`${bytes(system.swap_used)} of ${bytes(system.swap_total)}`}
              />
            )}
            <Cores values={system.cpu_per_core} />
          </div>
          <div className="space-y-4">
            <h2>Disks and network</h2>
            {system.disks.map((disk) => (
              <Meter
                key={disk.mount}
                label={disk.mount}
                value={ratio(disk.used, disk.total)}
                text={`${bytes(disk.used)} of ${bytes(disk.total)}`}
              />
            ))}
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
              <dt className="text-ink-2">Network received</dt>
              <dd className="text-right tabular-nums">{rate(system.net_rx)}</dd>
              <dt className="text-ink-2">Network sent</dt>
              <dd className="text-right tabular-nums">{rate(system.net_tx)}</dd>
              <dt className="text-ink-2">Load 1 / 5 / 15 min</dt>
              <dd className="text-right tabular-nums">{load(system.load_avg)}</dd>
            </dl>
          </div>
        </section>
      )}

      <History node={node.id} />

      <section>
        <h2 className="mb-3 text-lg">Services</h2>
        <ServiceGroups services={services} reload={reload} showNode={false} />
      </section>

      {node.status === "offline" && (
        <section className="space-y-3 border-t border-line pt-6">
          <h2 className="text-lg">Delete this server</h2>
          <p className="max-w-prose text-sm text-ink-2">
            Permanently erases its history, services and incidents. If its agent
            reconnects, it will reappear empty.
          </p>
          {error && <Notice tone="critical">{error}</Notice>}
          <ConfirmButton label="Delete" confirm="Confirm deletion" onConfirm={remove} />
        </section>
      )}
    </>
  );
}

function Cores({ values }: { values: number[] }) {
  return (
    <div>
      <p className="mb-1.5 text-sm text-ink-2">
        {values.length} core{values.length > 1 ? "s" : ""}
      </p>
      <ul className="flex h-10 items-end gap-0.5">
        {values.map((value, i) => (
          <li
            key={i}
            title={`Core ${i + 1}: ${percent(value)}`}
            className="flex h-full max-w-6 flex-1 items-end rounded-t-xs bg-raised"
          >
            <span className="sr-only">
              Core {i + 1}: {percent(value)}
            </span>
            <span
              className="w-full rounded-t-xs bg-accent transition-[height] duration-200"
              style={{ height: `${Math.max(3, value)}%` }}
            />
          </li>
        ))}
      </ul>
    </div>
  );
}

function History({ node }: { node: string }) {
  const [range, setRange] = useState<Range>("1h");
  const [asTable, setAsTable] = useState(false);
  const [data, setData] = useState<{ range: Range; points: MetricPoint[]; now: number }>();
  const [error, setError] = useState<string>();

  useEffect(() => {
    let stale = false;
    const refresh = async () => {
      try {
        const points = await api<MetricPoint[]>("GET", `${nodePath(node)}/metrics?range=${range}`);
        if (stale) return;
        setData({ range, points, now: Date.now() / 1000 });
        setError(undefined);
      } catch (e) {
        if (!stale) setError(errorMessage(e));
      }
    };
    void refresh();
    const timer = setInterval(refresh, REFRESH_MS[range]);
    return () => {
      stale = true;
      clearInterval(timer);
    };
  }, [node, range]);

  const last = data?.points.at(-1);
  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-lg">History</h2>
        <div className="flex gap-3">
          <div role="group" aria-label="Time range" className="flex rounded-md border border-line bg-surface p-0.5">
            {RANGES.map(({ id, label }) => (
              <button
                key={id}
                type="button"
                aria-pressed={range === id}
                onClick={() => setRange(id)}
                className="min-h-8 rounded px-3 text-sm text-ink-2 hover:text-ink aria-pressed:bg-raised aria-pressed:font-medium aria-pressed:text-ink"
              >
                {label}
              </button>
            ))}
          </div>
          <Button aria-pressed={asTable} onClick={() => setAsTable(!asTable)}>
            {asTable ? "Charts" : "Table"}
          </Button>
        </div>
      </div>
      {error && <Notice tone="critical">{error}</Notice>}
      {!data ? (
        !error && (
          // Same height as the charts, so that nothing moves when they arrive.
          <div className="grid gap-4 lg:grid-cols-2">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} rows={1} height="h-58" />
            ))}
          </div>
        )
      ) : data.points.length === 0 ? (
        <p className="text-sm text-ink-2">No measurements in this period.</p>
      ) : asTable ? (
        <MetricsTable points={data.points} />
      ) : (
        <div className={`grid gap-4 lg:grid-cols-2 ${data.range === range ? "" : "opacity-60"}`}>
          <Chart
            {...data}
            title="Processor"
            max={100}
            format={percent}
            series={[{ name: "CPU", color: "var(--series-1)", value: (p) => p.cpu_percent }]}
          />
          <Chart
            {...data}
            title="Memory"
            max={last?.ram_total_bytes}
            format={bytes}
            series={[{ name: "RAM", color: "var(--series-1)", value: (p) => p.ram_used_bytes }]}
          />
          <Chart
            {...data}
            title="Disk"
            max={last?.disk_total_bytes}
            format={bytes}
            series={[{ name: "Disk", color: "var(--series-1)", value: (p) => p.disk_used_bytes }]}
          />
          <Chart
            {...data}
            title="Network"
            format={rate}
            series={[
              { name: "Received", color: "var(--series-1)", value: (p) => p.net_rx_bytes },
              { name: "Sent", color: "var(--series-2)", value: (p) => p.net_tx_bytes },
            ]}
          />
        </div>
      )}
    </section>
  );
}

function MetricsTable({ points }: { points: MetricPoint[] }) {
  return (
    <div className="max-h-96 overflow-auto rounded-lg border border-line bg-surface" tabIndex={0}>
      <table className="w-full text-right text-sm tabular-nums">
        <thead className="sticky top-0 bg-raised">
          <tr>
            {["Time", "CPU", "RAM", "Disk", "Received", "Sent"].map((title) => (
              <th key={title} scope="col" className="px-3 py-2 font-medium first:text-left">
                {title}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {points.toReversed().map((p) => (
            <tr key={p.ts} className="whitespace-nowrap *:px-3 *:py-1.5">
              <td className="text-left">{new Date(p.ts * 1000).toLocaleString("en-GB")}</td>
              <td>{percent(p.cpu_percent)}</td>
              <td>{bytes(p.ram_used_bytes)}</td>
              <td>{bytes(p.disk_used_bytes)}</td>
              <td>{rate(p.net_rx_bytes)}</td>
              <td>{rate(p.net_tx_bytes)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
