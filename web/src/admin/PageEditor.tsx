import { type DragEvent, useEffect, useState } from "react";
import { api, errorMessage, servicePath } from "../api";
import { PeriodPicker } from "../PeriodPicker";
import { Button, inputClass, Notice, Skeleton } from "../ui";
import { arrange, type Group, type Layout, place, shift, step } from "./layout";
import { KINDS, KindIcon } from "./services/kinds";
import type { ServiceView } from "./store";
import { type Reload, useRequest } from "./useRequest";

const PAGES = {
  personal: "is_followed",
  public: "is_public",
} as const;

type Page = keyof typeof PAGES;

/** Services, categories, order and default period of a status page. */
export function PageEditor({ page, services, reload }: { page: Page; services: ServiceView[]; reload: Reload }) {
  const path = `/api/admin/layouts/${page}`;
  const [saved, setSaved] = useState<Layout>();
  const [draft, setDraft] = useState<Layout>();
  const [error, setError] = useState<string>();
  const { busy, notice, run } = useRequest(reload);

  useEffect(() => {
    api<Layout>("GET", path).then(
      (layout) => {
        setSaved(layout);
        setDraft(layout);
      },
      (e) => setError(errorMessage(e)),
    );
  }, [path]);

  if (error) return <Notice tone="critical">{error}</Notice>;
  if (!draft || !saved) return <Skeleton rows={2} />;

  const shown = new Map(services.filter((s) => s[PAGES[page]]).map((s) => [s.id, s]));
  const normalize = (layout: Layout) => ({ ...layout, groups: arrange(layout.groups, [...shown.keys()]) });
  const current = normalize(draft);
  const changed = JSON.stringify(current) !== JSON.stringify(normalize(saved));
  const hasBlank = current.groups.filter((group) => !group.name.trim()).length > 1;

  const save = async () => {
    if (await run(() => api("PUT", path, current), "Page saved.")) {
      setSaved(current);
      setDraft(current);
    }
  };

  return (
    <div className="space-y-4">
      <Choice page={page} services={services} reload={reload} />
      <div className="space-y-2">
        <h3 className="text-sm">Period shown by default</h3>
        <PeriodPicker days={current.days} onChange={(days) => setDraft({ ...current, days })} />
      </div>
      {shown.size > 0 && (
        <Groups groups={current.groups} services={shown} onChange={(groups) => setDraft({ ...current, groups })} />
      )}
      <div className="flex flex-wrap items-center gap-3">
        <Button variant="primary" busy={busy} disabled={!changed || hasBlank} onClick={save}>
          Save
        </Button>
        {changed && (
          <Button disabled={busy} onClick={() => setDraft(saved)}>
            Undo changes
          </Button>
        )}
        {hasBlank && <span className="text-sm text-ink-2">Give every category a name.</span>}
        {!changed && notice}
      </div>
      {changed && notice}
    </div>
  );
}

function Groups({
  groups,
  services,
  onChange,
}: {
  groups: Group[];
  services: Map<string, ServiceView>;
  onChange: (groups: Group[]) => void;
}) {
  const [dragged, setDragged] = useState<string>();
  const [target, setTarget] = useState<string>();
  // The group without a category always exists: the hub creates it.
  const others = groups.findIndex((group) => !group.name);
  const label = (group: Group, i: number) =>
    i === others ? (groups.length > 1 ? "Other services" : "Services") : group.name;

  /** Handlers of a drop area; `before` missing: at the end of the group. */
  const drop = (group: number, before?: string) => ({
    onDragOver: (e: DragEvent) => {
      if (!dragged) return;
      e.preventDefault();
      e.stopPropagation();
      setTarget(before ?? `group ${group}`);
    },
    onDrop: (e: DragEvent) => {
      if (!dragged) return;
      e.preventDefault();
      e.stopPropagation();
      onChange(place(groups, dragged, group, before));
    },
  });

  return (
    <div className="space-y-4">
      {groups.map((group, i) => (
        <section
          key={i}
          aria-label={label(group, i) || "New category"}
          className={`rounded-lg border bg-surface ${target === `group ${i}` ? "border-accent" : "border-line"}`}
          {...drop(i)}
        >
          <div className="flex flex-wrap items-center gap-2 border-b border-line p-2 pl-4">
            {i === others ? (
              <h3 className="min-w-0 flex-1 text-sm">{label(group, i)}</h3>
            ) : (
              <input
                className={`${inputClass} min-w-32 flex-1`}
                aria-label="Category name"
                maxLength={80}
                value={group.name}
                onChange={(e) => onChange(groups.map((g, j) => (j === i ? { ...g, name: e.target.value } : g)))}
              />
            )}
            {groups.length > 1 && (
              <Arrows
                name={label(group, i) || "category"}
                isFirst={i === 0}
                isLast={i === groups.length - 1}
                onMove={(delta) => onChange(shift(groups, i, delta))}
              />
            )}
            {i !== others && (
              <Button
                onClick={() =>
                  onChange(
                    groups
                      .map((g, j) => (j === others ? { ...g, services: [...g.services, ...group.services] } : g))
                      .filter((_, j) => j !== i),
                  )
                }
              >
                Remove
              </Button>
            )}
          </div>
          {group.services.length === 0 && <p className="p-4 text-sm text-ink-2">Empty. Drop a service here.</p>}
          <ul className="divide-y divide-line">
            {group.services.map((id, position) => {
              const service = services.get(id);
              if (!service) return null;
              return (
                <li
                  key={id}
                  draggable
                  onDragStart={(e) => {
                    e.dataTransfer.effectAllowed = "move";
                    setDragged(id);
                  }}
                  onDragEnd={() => {
                    setDragged(undefined);
                    setTarget(undefined);
                  }}
                  {...drop(i, id)}
                  className={`flex cursor-grab flex-wrap items-center gap-x-3 gap-y-1 py-1.5 pl-4 pr-2 text-sm ${dragged === id ? "opacity-50" : ""} ${target === id && dragged !== id ? "shadow-[inset_0_2px_0_var(--accent)]" : ""}`}
                >
                  <KindIcon kind={service.kind} />
                  <span className="min-w-0 flex-1 basis-40 truncate">{service.title}</span>
                  {groups.length > 1 && (
                    <select
                      aria-label={`Category of ${service.title}`}
                      className="min-h-9 w-28 rounded-md border border-line bg-surface px-2 hover:border-ink-2 max-sm:ml-auto sm:w-40"
                      value={i}
                      onChange={(e) => onChange(place(groups, id, Number(e.target.value)))}
                    >
                      {groups.map((g, j) => (
                        <option key={j} value={j}>
                          {label(g, j) || "New category"}
                        </option>
                      ))}
                    </select>
                  )}
                  <Arrows
                    name={service.title}
                    isFirst={i === 0 && position === 0}
                    isLast={i === groups.length - 1 && position === group.services.length - 1}
                    onMove={(delta) => onChange(step(groups, id, delta))}
                  />
                </li>
              );
            })}
          </ul>
        </section>
      ))}
      <AddCategory
        names={groups.map((group) => group.name)}
        onAdd={(name) => onChange(groups.toSpliced(others, 0, { name, services: [] }))}
      />
    </div>
  );
}

function Arrows({
  name,
  isFirst,
  isLast,
  onMove,
}: {
  name: string;
  isFirst: boolean;
  isLast: boolean;
  onMove: (delta: -1 | 1) => void;
}) {
  return (
    <span className="flex shrink-0 gap-1">
      <Button aria-label={`Move ${name} up`} className="w-9 px-0" disabled={isFirst} onClick={() => onMove(-1)}>
        <Arrow path="M12 19V5M6 11l6-6 6 6" />
      </Button>
      <Button aria-label={`Move ${name} down`} className="w-9 px-0" disabled={isLast} onClick={() => onMove(1)}>
        <Arrow path="M12 5v14M6 13l6 6 6-6" />
      </Button>
    </span>
  );
}

function Arrow({ path }: { path: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={16}
      height={16}
      className="shrink-0"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d={path} />
    </svg>
  );
}

function AddCategory({ names, onAdd }: { names: string[]; onAdd: (name: string) => void }) {
  const [draft, setDraft] = useState("");
  const name = draft.trim();
  return (
    <form
      className="flex gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        onAdd(name);
        setDraft("");
      }}
    >
      <input
        className={inputClass}
        aria-label="New category"
        placeholder="New category"
        maxLength={80}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <Button type="submit" className="whitespace-nowrap" disabled={!name || names.includes(name)}>
        Add category
      </Button>
    </form>
  );
}

function Choice({ page, services, reload }: { page: Page; services: ServiceView[]; reload: Reload }) {
  const { busy, notice, run } = useRequest(reload);
  const sorted = services.toSorted((a, b) => a.title.localeCompare(b.title));
  return (
    <details className="rounded-lg border border-line bg-surface">
      <summary className="p-4 text-sm font-medium">Choose the services shown</summary>
      <ul className="max-h-96 divide-y divide-line overflow-y-auto border-t border-line">
        {sorted.map((service) => (
          <li key={service.id}>
            <label className="flex min-h-11 items-center gap-3 px-4 py-2 text-sm hover:bg-raised/60">
              <input
                type="checkbox"
                className="size-4 shrink-0"
                checked={service[PAGES[page]]}
                disabled={busy || (page === "public" && service.is_private)}
                onChange={(e) => {
                  const change = { [PAGES[page]]: e.target.checked };
                  void run(() => api("PATCH", servicePath(service.id), change));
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
