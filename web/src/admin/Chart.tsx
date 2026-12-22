import { type KeyboardEvent, type PointerEvent, useLayoutEffect, useRef, useState } from "react";
import type { MetricPoint } from "../api";

/** `step`: interval between two points, set by the hub. */
export const RANGES = [
  { id: "1h", label: "1 h", seconds: 3600, step: 10 },
  { id: "24h", label: "24 h", seconds: 86_400, step: 300 },
  { id: "7d", label: "7 d", seconds: 604_800, step: 1800 },
] as const;
export type Range = (typeof RANGES)[number]["id"];

const HEIGHT = 170;
const LEFT = 62;
const RIGHT = 10;
const TOP = 10;
const BOTTOM = 24;

interface Series {
  name: string;
  color: string;
  value: (point: MetricPoint) => number;
}

interface Props {
  title: string;
  points: MetricPoint[];
  range: Range;
  now: number;
  series: Series[];
  format: (value: number) => string;
  /** Without a value, the scale adapts to the data. */
  max?: number;
}

/** Smallest 1, 2 or 5 times a power of 10, expressed in B, KB, MB... */
function niceMax(value: number): number {
  let unit = 1;
  while (value / unit >= 1024) unit *= 1024;
  const power = 10 ** Math.floor(Math.log10(Math.max(1, value / unit)));
  const factor = [1, 2, 5, 10].find((f) => f * power * unit >= value) ?? 10;
  return factor * power * unit;
}

const TICK_STEPS = {
  "1h": [600, 1200],
  "24h": [14_400, 28_800],
  "7d": [86_400, 172_800],
} as const;

function timeTicks(range: Range, start: number, end: number, narrow: boolean): number[] {
  const step = TICK_STEPS[range][narrow ? 1 : 0];
  // Aligned with local time.
  const shift = new Date(end * 1000).getTimezoneOffset() * 60;
  const ticks = [];
  for (let t = Math.ceil((start - shift) / step) * step + shift; t < end; t += step) ticks.push(t);
  return ticks;
}

const clock = { hour: "2-digit", minute: "2-digit" } as const;

export function Chart({ title, points, range, now, series, format, max }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [selected, setSelected] = useState<number>();

  // Before the first paint: the chart never shows up empty.
  useLayoutEffect(() => {
    setWidth(container.current!.clientWidth);
    const observer = new ResizeObserver(([entry]) => setWidth(entry?.contentRect.width ?? 0));
    observer.observe(container.current!);
    return () => observer.disconnect();
  }, []);

  const { seconds, step } = RANGES.find((r) => r.id === range)!;
  const start = now - seconds;
  const top = max || niceMax(Math.max(1, ...points.flatMap((p) => series.map((s) => s.value(p)))));
  const x = (ts: number) => LEFT + ((Math.min(now, Math.max(start, ts)) - start) / seconds) * (width - LEFT - RIGHT);
  const y = (value: number) => TOP + (1 - Math.min(1, value / top)) * (HEIGHT - TOP - BOTTOM);

  // An agent outage stays a gap in the line.
  const line = (s: Series) =>
    points
      .map((p, i) => {
        const previous = points[i - 1];
        const gap = !previous || p.ts - previous.ts > step * 2.5;
        return `${gap ? "M" : "L"}${x(p.ts).toFixed(1)} ${y(s.value(p)).toFixed(1)}`;
      })
      .join("");

  const locate = (e: PointerEvent) => {
    const ts = start + ((e.nativeEvent.offsetX - LEFT) / (width - LEFT - RIGHT)) * seconds;
    let nearest = 0;
    points.forEach((p, i) => {
      if (Math.abs(p.ts - ts) < Math.abs(points[nearest]!.ts - ts)) nearest = i;
    });
    setSelected(nearest);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const delta = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (!delta) return;
    e.preventDefault();
    setSelected((i) => Math.min(points.length - 1, Math.max(0, (i ?? points.length) + delta)));
  };

  const point = selected === undefined ? undefined : points[selected];
  const last = points.at(-1);
  const summary = (p: MetricPoint) => series.map((s) => `${s.name} ${format(s.value(p))}`).join(", ");

  return (
    <figure className="min-w-0 rounded-lg border border-line bg-surface p-4">
      <figcaption className="mb-2 flex items-baseline justify-between gap-4">
        <h3 className="text-sm">{title}</h3>
        {series.length > 1 && (
          <ul className="flex gap-4 text-sm text-ink-2">
            {series.map((s) => (
              <li key={s.name} className="flex items-center gap-1.5">
                <span className="h-0.5 w-3.5 rounded-full" style={{ background: s.color }} />
                {s.name}
              </li>
            ))}
          </ul>
        )}
      </figcaption>
      <div ref={container} className="relative">
        <svg
          width={width}
          height={HEIGHT}
          role="img"
          tabIndex={0}
          aria-label={
            point
              ? `${new Date(point.ts * 1000).toLocaleString("en-GB")}: ${summary(point)}`
              : `${title}, latest value: ${last ? summary(last) : "none"}. Use the arrow keys to browse.`
          }
          className="block cursor-crosshair touch-pan-y"
          onPointerMove={locate}
          onPointerDown={locate}
          onPointerLeave={() => setSelected(undefined)}
          onBlur={() => setSelected(undefined)}
          onKeyDown={onKeyDown}
        >
          {width > 0 && (
            <>
              {[0, top / 2, top].map((value) => (
                <g key={value}>
                  <line x1={LEFT} x2={width - RIGHT} y1={y(value)} y2={y(value)} stroke="var(--line)" />
                  <text
                    x={LEFT - 8}
                    y={y(value)}
                    dy="0.32em"
                    textAnchor="end"
                    className="fill-ink-2 text-[11px] tabular-nums"
                  >
                    {format(value)}
                  </text>
                </g>
              ))}
              {timeTicks(range, start, now, width < 420)
                .filter((t) => x(t) > LEFT + 16 && x(t) < width - RIGHT - 16)
                .map((t) => (
                  <text
                    key={t}
                    x={x(t)}
                    y={HEIGHT - 6}
                    textAnchor="middle"
                    className="fill-ink-2 text-[11px] tabular-nums"
                  >
                    {range === "7d"
                      ? new Date(t * 1000).toLocaleDateString("en-GB", { weekday: "short", day: "numeric" })
                      : new Date(t * 1000).toLocaleTimeString("en-GB", clock)}
                  </text>
                ))}
              {point && <line x1={x(point.ts)} x2={x(point.ts)} y1={TOP} y2={HEIGHT - BOTTOM} stroke="var(--ink-2)" />}
              {series.map((s) => (
                <path
                  key={s.name}
                  d={line(s)}
                  fill="none"
                  stroke={s.color}
                  strokeWidth={2}
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              ))}
              {point &&
                series.map((s) => (
                  <circle
                    key={s.name}
                    cx={x(point.ts)}
                    cy={y(s.value(point))}
                    r={4}
                    fill={s.color}
                    stroke="var(--surface)"
                    strokeWidth={2}
                  />
                ))}
            </>
          )}
        </svg>
        {point && (
          <div
            className="pointer-events-none absolute top-0 z-10 rounded-md border border-line bg-surface px-3 py-2 text-sm shadow-md"
            style={x(point.ts) > width / 2 ? { right: width - x(point.ts) + 12 } : { left: x(point.ts) + 12 }}
          >
            <p className="whitespace-nowrap text-ink-2">
              {new Date(point.ts * 1000).toLocaleString("en-GB", { day: "numeric", month: "short", ...clock })}
            </p>
            {series.map((s) => (
              <p key={s.name} className="flex items-center gap-2 whitespace-nowrap">
                <span className="h-0.5 w-3 rounded-full" style={{ background: s.color }} />
                <strong className="font-semibold">{format(s.value(point))}</strong>
                <span className="text-ink-2">{s.name}</span>
              </p>
            ))}
          </div>
        )}
      </div>
    </figure>
  );
}
