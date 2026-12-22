import { type KeyboardEvent, useState } from "react";
import { preciseDuration, uptime } from "./format";
import { availability, during, lastDays, type Outage, type Slice, split } from "./timeline";
import { Button, StatusIcon } from "./ui";

const DAY = 86_400;

const format = (time: number, options: Intl.DateTimeFormatOptions) =>
  new Date(time * 1000).toLocaleString("en-GB", options);
const clock = (time: number) => format(time, { hour: "2-digit", minute: "2-digit" });
const date = (time: number) => {
  const isThisYear = new Date(time * 1000).getFullYear() === new Date().getFullYear();
  return format(time, { day: "numeric", month: "long", year: isThisYear ? undefined : "numeric" });
};

const isDays = ({ from, to }: Slice) => to - from > 3600;

/** `short`: without the day, when it is already on screen. */
function name(slice: Slice, short = false): string {
  const { from, to } = slice;
  const last = date(to - 1);
  if (isDays(slice)) return date(from) === last ? last : `${date(from)} to ${last}`;
  const time = to - from > 60 ? `${clock(from)} to ${clock(to)}` : clock(from);
  return short ? time : `${last}, ${time}`;
}

function color(value: number | null) {
  if (value === null) return "bg-line";
  // However short, an outage stays visible.
  if (value === 1) return "bg-fill-good";
  return value >= 0.95 ? "bg-fill-warning" : "bg-fill-critical";
}

/** Availability of a service. Each slice opens a more precise view, down to the minute. */
export function History({ days, since, outages }: { days: number; since: number; outages: Outage[] }) {
  const [path, setPath] = useState<Slice[]>([]);
  const now = Date.now() / 1000;
  // Slices stay wide enough for a finger.
  const slices = lastDays(days, matchMedia("(max-width: 640px)").matches ? 45 : 90, now);
  const period = { from: slices[0]!.from, to: slices.at(-1)!.to };
  const measure = (slice: Slice) => availability(outages, since, slice, now);
  const opened = path.at(-1);
  const siblings = path.length > 1 ? split(path.at(-2)!) : slices;
  const index = siblings.findIndex((slice) => slice.from === opened?.from);

  const neighbour = (delta: number, label: string) => {
    const slice = siblings[index + delta];
    return (
      <Button
        disabled={index < 0 || !slice || measure(slice) === null}
        onClick={() => setPath([...path.slice(0, -1), slice!])}
      >
        {label}
      </Button>
    );
  };

  return (
    <div className="space-y-4">
      <Bars
        slices={slices}
        measure={measure}
        caption={days === 1 ? "Today" : `Last ${days} days`}
        total={measure(period)}
        opened={path[0]}
        onOpen={(slice) => setPath(slice.from === path[0]?.from ? [] : [slice])}
      />
      {opened && (
        <section aria-label={name(opened)} className="space-y-4 rounded-md bg-raised/60 p-3 sm:p-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <nav aria-label="Period opened" className="flex flex-wrap items-center gap-2 text-sm">
              {path.map((slice, i) => (
                <span key={slice.from} className="flex items-center gap-2">
                  {i > 0 && <span aria-hidden>/</span>}
                  {slice === opened ? (
                    <strong className="font-medium">{name(slice, i > 0)}</strong>
                  ) : (
                    <button
                      type="button"
                      className="underline underline-offset-4 hover:text-accent"
                      onClick={() => setPath(path.slice(0, i + 1))}
                    >
                      {name(slice, i > 0)}
                    </button>
                  )}
                </span>
              ))}
            </nav>
            <div className="flex gap-2">
              {neighbour(-1, "Previous")}
              {neighbour(1, "Next")}
              <Button onClick={() => setPath([])}>Close</Button>
            </div>
          </div>
          <Bars
            key={opened.from}
            slices={split(opened)}
            measure={measure}
            caption={`By ${opened.to - opened.from > 25 * 3600 ? "day" : isDays(opened) ? "hour" : "minute"}`}
            total={measure(opened)}
            onOpen={isDays(opened) ? (slice) => setPath([...path, slice]) : undefined}
          />
          <Outages outages={during(outages, opened, now)} now={now} />
        </section>
      )}
    </div>
  );
}

function Bars({
  slices,
  measure,
  caption,
  total,
  opened,
  onOpen,
}: {
  slices: Slice[];
  measure: (slice: Slice) => number | null;
  caption: string;
  total: number | null;
  opened?: Slice;
  /** Missing at the most precise level. */
  onOpen?: (slice: Slice) => void;
}) {
  const [hovered, setHovered] = useState<number>();
  const describe = (slice: Slice) => {
    const value = measure(slice);
    return `${name(slice)}: ${value === null ? "not monitored" : `${uptime(value)} available`}`;
  };
  const available = total === null ? "Not monitored" : uptime(total);
  // A single tab stop: the arrow keys do the rest.
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const delta = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!delta) return;
    event.preventDefault();
    const bars = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled")];
    bars[bars.indexOf(document.activeElement as HTMLButtonElement) + delta]?.focus();
  };
  const first = slices.findLastIndex((slice) => measure(slice) !== null);
  const gap = slices.length > 60 ? "gap-px" : "gap-0.5";
  const shown = hovered === undefined ? undefined : slices[hovered];
  return (
    <div>
      <div
        role="group"
        aria-label={`${caption}: ${available}`}
        className={`flex h-8 ${gap}`}
        onPointerLeave={() => setHovered(undefined)}
        onKeyDown={move}
      >
        {slices.map((slice, i) => {
          const value = measure(slice);
          const isOpened = slice.from === opened?.from;
          const className = `min-w-0 flex-1 rounded-xs p-0 ${color(value)}`;
          if (!onOpen) return <span key={slice.from} className={className} onPointerEnter={() => setHovered(i)} />;
          return (
            <button
              key={slice.from}
              type="button"
              disabled={value === null}
              aria-label={describe(slice)}
              aria-expanded={isOpened}
              tabIndex={i === first ? 0 : -1}
              className={`${className} hover:brightness-75 disabled:cursor-default disabled:opacity-100 disabled:brightness-100 ${isOpened ? "outline-2 outline-offset-2 outline-ink" : ""}`}
              onClick={() => onOpen(slice)}
              onPointerEnter={() => setHovered(i)}
              onFocus={() => setHovered(i)}
              onBlur={() => setHovered(undefined)}
            />
          );
        })}
      </div>
      <div className="mt-2 flex justify-between gap-4 text-sm text-ink-2">
        <span>{shown ? describe(shown) : caption}</span>
        <span className="whitespace-nowrap tabular-nums">{available}</span>
      </div>
    </div>
  );
}

function Outages({ outages, now }: { outages: Outage[]; now: number }) {
  if (outages.length === 0) return <p className="text-sm text-ink-2">No outage.</p>;
  const exact = (time: number) =>
    format(time, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return (
    <ul className="max-h-72 space-y-2 overflow-y-auto text-sm">
      {outages.map((outage, i) => {
        const end = outage.resolved_at ?? now;
        const isSameDay = end - outage.started_at < DAY && date(end) === date(outage.started_at);
        const until = isSameDay ? format(end, { hour: "2-digit", minute: "2-digit", second: "2-digit" }) : exact(end);
        return (
          <li key={i} className="flex items-start gap-2">
            <StatusIcon icon="down" tone="critical" />
            <span className="min-w-0 break-words">
              <span className="font-medium">{outage.title ?? "Server unreachable"}</span>
              <span className="block tabular-nums text-ink-2">
                {exact(outage.started_at)} to {outage.resolved_at === null ? "now" : until} (
                {preciseDuration(end - outage.started_at)})
              </span>
            </span>
          </li>
        );
      })}
    </ul>
  );
}
