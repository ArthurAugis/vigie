/** Splits a period in slices, in the time zone of the visitor. All times are in seconds. */

export interface Outage {
  /** `null` when the whole server is down. */
  title: string | null;
  started_at: number;
  resolved_at: number | null;
}

export interface Slice {
  from: number;
  to: number;
}

const HOUR = 3600;
/** The longest day, when the clocks go back. */
const LONGEST_DAY = 25 * HOUR;

/** Midnight, `offset` days away from the day of `time`. */
function midnight(time: number, offset: number): number {
  const date = new Date(time * 1000);
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + offset).getTime() / 1000;
}

function between(bounds: number[]): Slice[] {
  return bounds.slice(1).map((to, i) => ({ from: bounds[i]!, to }));
}

/** The last `days` days, today included, in at most `limit` slices of whole days. */
export function lastDays(days: number, limit: number, now: number): Slice[] {
  const step = Math.ceil(days / limit);
  const bounds = [];
  for (let age = 0; age < days; age += step) bounds.unshift(midnight(now, 1 - age));
  return between([midnight(now, 1 - days), ...bounds]);
}

/** Several days into days, a day into hours, an hour into minutes. */
export function split({ from, to }: Slice): Slice[] {
  const bounds = [from];
  if (to - from > LONGEST_DAY) {
    for (let i = 1; bounds.at(-1)! < to; i++) bounds.push(midnight(from, i));
  } else {
    const step = to - from > HOUR ? HOUR : 60;
    while (bounds.at(-1)! < to) bounds.push(bounds.at(-1)! + step);
  }
  return between(bounds);
}

/** Outages that touch the slice, from the oldest. */
export function during(outages: Outage[], { from, to }: Slice, now: number): Outage[] {
  return outages
    .filter((outage) => outage.started_at < to && (outage.resolved_at ?? now) > from)
    .sort((a, b) => a.started_at - b.started_at);
}

/** Share of the slice outside of any outage, since outages can overlap. `null`: not monitored. */
export function availability(outages: Outage[], since: number, slice: Slice, now: number): number | null {
  const from = Math.max(slice.from, since);
  const to = Math.min(slice.to, now);
  if (to <= from) return null;
  let down = 0;
  let covered = from;
  for (const outage of during(outages, { from, to }, now)) {
    const end = Math.min(outage.resolved_at ?? now, to);
    down += Math.max(0, end - Math.max(outage.started_at, covered));
    covered = Math.max(covered, end);
  }
  return 1 - down / (to - from);
}
