import { api, servicePath } from "../api";
import { StatusContent, useStatusPage } from "../status";
import { AddWebsite } from "./services/AddWebsite";
import { KINDS, KindIcon } from "./services/kinds";
import type { ServiceView } from "./store";
import { type Reload, useRequest } from "./useRequest";

/** Status page of the reader alone: each account chooses what it follows. */
export function MyStatus({ services, nodes, reload }: { services: ServiceView[]; nodes: string[]; reload: Reload }) {
  const page = useStatusPage("/api/admin/status");
  const reloadAll = async () => {
    await Promise.all([reload(), page.load()]);
  };
  return (
    <div className="mx-auto max-w-3xl space-y-10">
      <StatusContent
        page={page}
        empty={
          <>
            <h1 className="text-3xl">My status</h1>
            <p className="max-w-prose text-ink-2">
              This page is yours: nobody else sees it. Add a website below, or choose among the services already
              monitored.
            </p>
          </>
        }
      />
      <section className="space-y-4">
        <h2 className="text-lg">Customize this page</h2>
        <AddWebsite nodes={nodes} reload={reloadAll} privateByDefault />
        {services.length > 0 && <Choice services={services} reload={reloadAll} />}
      </section>
    </div>
  );
}

function Choice({ services, reload }: { services: ServiceView[]; reload: Reload }) {
  const { busy, notice, run } = useRequest(reload);
  const sorted = services.toSorted((a, b) => a.title.localeCompare(b.title));
  return (
    <details className="rounded-lg border border-line bg-surface">
      <summary className="p-4 text-sm font-medium">Choose the services to follow</summary>
      <ul className="max-h-96 divide-y divide-line overflow-y-auto border-t border-line">
        {sorted.map((service) => (
          <li key={service.id}>
            <label className="flex min-h-11 items-center gap-3 px-4 py-2 text-sm hover:bg-raised/60">
              <input
                type="checkbox"
                className="size-4 shrink-0"
                checked={service.is_followed}
                disabled={busy}
                onChange={(e) => {
                  const is_followed = e.target.checked;
                  void run(() => api("PATCH", servicePath(service.id), { is_followed }));
                }}
              />
              <KindIcon kind={service.kind} />
              <span className="min-w-0 flex-1 truncate">{service.title}</span>
              <span className="truncate text-ink-2">
                {service.is_private ? "Only you" : `${KINDS[service.kind].name} on ${service.node_id}`}
              </span>
            </label>
          </li>
        ))}
      </ul>
      {notice && <div className="border-t border-line p-4">{notice}</div>}
    </details>
  );
}
