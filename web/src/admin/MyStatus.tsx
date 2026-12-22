import { StatusContent, useStatusPage } from "../status";
import { PageEditor } from "./PageEditor";
import { AddWebsite } from "./services/AddWebsite";
import type { ServiceView } from "./store";
import type { Reload } from "./useRequest";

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
        {services.length > 0 && <PageEditor page="personal" services={services} reload={reloadAll} />}
      </section>
    </div>
  );
}
