import { type ReactNode, useEffect } from "react";
import { api } from "../api";
import { Button, Logo, Notice, Skeleton } from "../ui";
import { Errors } from "./Errors";
import { Login } from "./Login";
import { MyStatus } from "./MyStatus";
import { useRoute } from "./route";
import { ServerDetail } from "./ServerDetail";
import { Servers } from "./Servers";
import { Services } from "./services/Services";
import { Settings } from "./settings/Settings";
import { serviceViews, useOverview } from "./store";

const TABS = [
  ["/admin", "Servers"],
  ["/admin/services", "Services"],
  ["/admin/status", "My status"],
  ["/admin/errors", "Errors"],
  ["/admin/settings", "Settings"],
] as const;

export default function Admin() {
  const { overview, error, signedOut, connected, reload } = useOverview();
  const [page = "", id = ""] = useRoute();

  useEffect(() => {
    document.title = "Vigie: administration";
  }, []);

  if (signedOut) return <Login onSuccess={reload} />;

  // Nothing else on screen yet: the login form may be what comes next.
  if (!overview && !error) {
    return (
      <main className="mx-auto max-w-6xl px-4 py-24 sm:px-6">
        <Skeleton rows={5} />
      </main>
    );
  }

  const logout = async () => {
    await api("POST", "/api/auth/logout").catch(() => undefined);
    location.reload();
  };

  let content: ReactNode;
  if (!overview) {
    content = <Button onClick={reload}>Retry</Button>;
  } else {
    const services = serviceViews(overview);
    // Online servers first: the first one is offered to check new websites.
    const nodes = overview.nodes
      .toSorted((a, b) => Number(a.status === "offline") - Number(b.status === "offline"))
      .map((node) => node.id);
    const node = page === "servers" ? overview.nodes.find((n) => n.id === decodeURIComponent(id)) : undefined;
    if (node) {
      content = (
        <ServerDetail
          key={node.id}
          node={node}
          services={services.filter((s) => s.node_id === node.id)}
          reload={reload}
        />
      );
    } else if (page === "services") content = <Services services={services} nodes={nodes} reload={reload} />;
    else if (page === "status") content = <MyStatus services={services} nodes={nodes} reload={reload} />;
    else if (page === "errors") content = <Errors errors={overview.recent_errors} />;
    else if (page === "settings") content = <Settings overview={overview} services={services} reload={reload} />;
    else content = <Servers overview={overview} services={services} />;
  }
  const tab = TABS.find(([path]) => path === `/admin/${page}`)?.[0] ?? "/admin";

  return (
    <div className="min-h-dvh">
      <header className="border-b border-line bg-surface">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center gap-x-6 px-4 sm:px-6">
          <a href="/admin" className="py-3">
            <Logo />
          </a>
          <nav
            aria-label="Sections"
            className="order-last -mx-4 flex w-screen overflow-x-auto px-2 sm:order-none sm:mx-0 sm:w-auto sm:px-0"
          >
            {TABS.map(([path, label]) => (
              <a
                key={path}
                href={path}
                aria-current={tab === path ? "page" : undefined}
                className="whitespace-nowrap border-b-2 border-transparent px-3 py-3.5 text-sm text-ink-2 hover:text-ink aria-[current]:border-accent aria-[current]:text-ink"
              >
                {label}
              </a>
            ))}
          </nav>
          <div className="ml-auto flex items-center gap-4 text-sm">
            <span role="status" className="text-ink-2">
              {!connected && <span className="appear-late">Reconnecting…</span>}
            </span>
            <button type="button" onClick={logout} className="py-3 text-ink-2 hover:text-ink">
              Log out
            </button>
          </div>
        </div>
      </header>
      <main className="mx-auto max-w-6xl space-y-6 px-4 py-6 sm:px-6 sm:py-8">
        {error && <Notice tone="critical">{error}</Notice>}
        {content}
      </main>
    </div>
  );
}
