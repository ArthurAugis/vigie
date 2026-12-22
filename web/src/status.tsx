import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type StatusPage } from "./api";
import { ago } from "./format";
import { History } from "./History";
import { PeriodPicker } from "./PeriodPicker";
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

  /** `undefined`: the default period of the page. */
  const [days, setDays] = useState<number>();
  const latest = useRef(0);

  const load = useCallback(async () => {
    // An older answer must not replace the period just picked.
    const request = ++latest.current;
    try {
      const page = await api<StatusPage>("GET", days ? `${path}?days=${days}` : path);
      if (request !== latest.current) return;
      setData(page);
      setError(undefined);
    } catch (e) {
      if (request === latest.current) setError(errorMessage(e));
    }
  }, [path, days]);

  useEffect(() => {
    void load();
    const timer = setInterval(load, REFRESH_MS);
    return () => clearInterval(timer);
  }, [load]);

  return { data, error, load, setDays };
}

/** `empty`: shown when the page has no service. */
export function StatusContent({
  page: { data, error, load, setDays },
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
      {data ? (
        data.services.length > 0 ? (
          <Services data={data} setDays={setDays} />
        ) : (
          empty
        )
      ) : (
        !error && <Skeleton rows={4} />
      )}
    </>
  );
}

function Services({ data, setDays }: { data: StatusPage; setDays: (days: number) => void }) {
  const categories: [string, StatusPage["services"]][] = [];
  for (const service of data.services) {
    const last = categories.at(-1);
    if (last?.[0] === service.category) last[1].push(service);
    else categories.push([service.category, [service]]);
  }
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
      {categories.map(([category, services], i) => (
        <section key={i}>
          <div className="mb-3 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <h2 className="min-w-0 break-words text-lg">
              {category || (categories.length > 1 ? "Other services" : "Services")}
            </h2>
            {i === 0 && <PeriodPicker days={data.days} onChange={setDays} />}
          </div>
          <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
            {services.map((service, j) => (
              <li key={j} className="space-y-3 p-4 sm:p-5">
                <div className="flex items-center justify-between gap-4">
                  <h3 className="min-w-0 break-words">{service.name}</h3>
                  <Status state={service.status} />
                </div>
                <History key={data.days} days={data.days} since={service.monitored_since} outages={service.outages} />
              </li>
            ))}
          </ul>
        </section>
      ))}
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
