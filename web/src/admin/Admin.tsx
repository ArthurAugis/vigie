import { useEffect, useState } from "react";
import { api } from "../api";
import { Button, Logo, Notice, Skeleton } from "../ui";
import { Errors } from "./Errors";
import { Login } from "./Login";
import { ServerDetail } from "./ServerDetail";
import { Servers } from "./Servers";
import { Services } from "./Services";
import { Settings } from "./Settings";
import { serviceViews, useOverview } from "./store";

const TABS = [
  ["", "Servers"],
  ["services", "Services"],
  ["errors", "Errors"],
  ["settings", "Settings"],
] as const;

function useRoute(): string[] {
  const read = () => location.hash.replace(/^#\/?/, "");
  const [route, setRoute] = useState(read);
  useEffect(() => {
    const update = () => {
      setRoute(read());
      scrollTo(0, 0);
    };
    addEventListener("hashchange", update);
    return () => removeEventListener("hashchange", update);
  }, []);
  return route.split("/");
}

export default function Admin() {
  const { overview, error, signedOut, connected, reload } = useOverview();
  const [page = "", id = ""] = useRoute();

  useEffect(() => {
    document.title = "Vigie: administration";
  }, []);

  if (signedOut) return <Login onSuccess={reload} />;

  const logout = async () => {
    await api("POST", "/api/auth/logout").catch(() => undefined);
    location.reload();
  };

  let content;
  if (!overview) {
    content = error ? <Button onClick={reload}>Retry</Button> : <Skeleton rows={5} />;
  } else {
    const services = serviceViews(overview);
    const node = page === "server" ? overview.nodes.find((n) => n.id === decodeURIComponent(id)) : undefined;
    if (node) {
      content = (
        <ServerDetail
          key={node.id}
          node={node}
          services={services.filter((s) => s.node_id === node.id)}
          reload={reload}
        />
      );
    } else if (page === "services") content = <Services services={services} reload={reload} />;
    else if (page === "errors") content = <Errors errors={overview.recent_errors} />;
    else if (page === "settings") content = <Settings overview={overview} reload={reload} />;
    else content = <Servers overview={overview} services={services} />;
  }
  const tab = page === "server" ? "" : page;

  return (
    <div className="min-h-dvh">
      <header className="border-b border-line bg-surface">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center gap-x-6 px-4 sm:px-6">
          <a href="#/" className="py-3">
            <Logo />
          </a>
          <nav aria-label="Sections" className="order-last -mx-4 flex w-screen overflow-x-auto px-2 sm:order-none sm:mx-0 sm:w-auto sm:px-0">
            {TABS.map(([path, label]) => (
              <a
                key={path}
                href={`#/${path}`}
                aria-current={tab === path ? "page" : undefined}
                className="border-b-2 border-transparent px-3 py-3.5 text-sm text-ink-2 hover:text-ink aria-[current]:border-accent aria-[current]:font-medium aria-[current]:text-ink"
              >
                {label}
              </a>
            ))}
          </nav>
          <div className="ml-auto flex items-center gap-4 text-sm">
            <span className="hidden text-ink-2 sm:inline" role="status">
              {connected ? "Live" : "Connecting…"}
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
