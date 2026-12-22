import { useState } from "react";
import { count } from "../../format";
import { inputClass } from "../../ui";
import type { ServiceView } from "../store";
import type { Reload } from "../useRequest";
import { AddWebsite } from "./AddWebsite";
import { KINDS, type Kind, KindIcon, ORDER } from "./kinds";
import { ServiceGroups } from "./ServiceGroups";

interface Props {
  services: ServiceView[];
  nodes: string[];
  reload: Reload;
}

export function Services({ services, nodes, reload }: Props) {
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState<Kind>();
  const needle = search.trim().toLowerCase();
  const shown = services.filter(
    (s) => (!kind || s.kind === kind) && `${s.title} ${s.name} ${s.node_id}`.toLowerCase().includes(needle),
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
  const failed = services.filter((s) => s.state === "errored").length;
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
