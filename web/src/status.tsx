import { type ReactNode, useCallback, useEffect, useState } from "react";
import { api, errorMessage, type StatusPage } from "./api";
import { ago, uptime } from "./format";
import { Button, Notice, Skeleton, Status, StatusIcon } from "./ui";

const REFRESH_MS = 30_000;

const HEADLINES = {
  operational: ["ok", "good", "All services are operational"],
  degraded: ["warning", "warning", "Some services are disrupted"],
  offline: ["down", "critical", "Services are offline"],
} as const;

/** Reads a status page again every 30 seconds. */
export function useStatusPage(path: string) {
  const [data, setData] = useState<StatusPage>();
  const [error, setError] = useState<string>();

  const load = useCallback(async () => {
    try {
      setData(await api<StatusPage>("GET", path));
      setError(undefined);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [path]);

  useEffect(() => {
    void load();
    const timer = setInterval(load, REFRESH_MS);
    return () => clearInterval(timer);
  }, [load]);

  return { data, error, load };
}

/** `empty`: shown when the page has no service. */
export function StatusContent({
  page: { data, error, load },
  empty,
}: {
  page: ReturnType<typeof useStatusPage>;
  empty: ReactNode;
}) {
  return (
    <>
      {error && (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <Notice tone="critical">
            {error}
            {data && " The information below dates from the last update."}
          </Notice>
          <Button onClick={load}>Retry</Button>
        </div>
      )}
      {data ? data.services.length > 0 ? <Services data={data} /> : empty : !error && <Skeleton rows={4} />}
    </>
  );
}

function Services({ data }: { data: StatusPage }) {
  const [icon, tone, headline] = HEADLINES[data.status];
  return (
    <>
      <h1 className="flex items-center gap-4 text-3xl leading-tight tracking-tight sm:text-4xl">
        <StatusIcon icon={icon} tone={tone} size={44} />
        {headline}
      </h1>
      {data.maintenance && <Maintenance message={data.maintenance} />}
      {data.incidents.length > 0 && (
        <section>
          <h2 className="mb-3 text-lg">Ongoing incidents</h2>
          <ul className="space-y-3">
            {data.incidents.map((incident, i) => (
              <li key={i}>
                <Notice tone={incident.severity === "critical" ? "critical" : "warning"}>
                  <span className="font-medium">{incident.service}</span>: {incident.title.toLowerCase()},{" "}
                  {ago(incident.started_at)}
                </Notice>
              </li>
            ))}
          </ul>
        </section>
      )}
      <section>
        <h2 className="mb-3 text-lg">Services</h2>
        <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
          {data.services.map((service, i) => (
            <li key={i} className="space-y-3 p-4 sm:p-5">
              <div className="flex items-center justify-between gap-4">
                <h3 className="min-w-0 break-words">{service.name}</h3>
                <Status state={service.status} />
              </div>
              <History days={service.days} total={service.uptime} />
            </li>
          ))}
        </ul>
      </section>
    </>
  );
}

export function Maintenance({ message }: { message: string }) {
  return (
    <section className="rounded-lg border border-line bg-raised p-4 sm:p-5">
      <h2 className="mb-1">Maintenance</h2>
      <p className="max-w-prose whitespace-pre-line break-words text-sm">{message}</p>
    </section>
  );
}

function dayColor(value: number | null) {
  if (value === null) return "bg-line";
  if (value >= 0.999) return "bg-fill-good";
  return value >= 0.95 ? "bg-fill-warning" : "bg-fill-critical";
}

function History({ days, total }: { days: (number | null)[]; total: number }) {
  const [selected, setSelected] = useState<number>();

  const describe = (index: number) => {
    // UTC days, like the hub's computation.
    const date = new Date(Date.now() - (days.length - 1 - index) * 86_400_000);
    const label = date.toLocaleDateString("en-GB", { day: "numeric", month: "long", timeZone: "UTC" });
    const value = days[index];
    return `${label}: ${value == null ? "not monitored yet" : `${uptime(value)} available`}`;
  };
  const move = (delta: number) =>
    setSelected((i) => Math.min(days.length - 1, Math.max(0, (i ?? days.length - 1) + delta)));

  return (
    <div>
      <div
        role="img"
        tabIndex={0}
        aria-label={
          selected === undefined
            ? `30-day availability: ${uptime(total)}. Use the arrow keys to browse days.`
            : describe(selected)
        }
        className="flex h-8 gap-0.5"
        onPointerLeave={() => setSelected(undefined)}
        onBlur={() => setSelected(undefined)}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") move(-1);
          if (e.key === "ArrowRight") move(1);
        }}
      >
        {days.map((value, i) => (
          <div
            key={i}
            onPointerEnter={() => setSelected(i)}
            onPointerDown={() => setSelected(i)}
            className={`flex-1 rounded-xs ${dayColor(value)} ${selected === i ? "brightness-75" : ""}`}
          />
        ))}
      </div>
      <div className="mt-2 flex justify-between gap-4 text-sm text-ink-2">
        <span>{selected === undefined ? "Last 30 days" : describe(selected)}</span>
        <span className="whitespace-nowrap tabular-nums">{uptime(total)}</span>
      </div>
    </div>
  );
}
