const number = (digits: number) => new Intl.NumberFormat("en-GB", { maximumFractionDigits: digits });
const integer = number(0);
const decimal = number(1);
const precise = number(2);

const UNITS = ["B", "KB", "MB", "GB", "TB"];

export function bytes(value: number): string {
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${(value < 10 && unit > 0 ? decimal : integer).format(value)} ${UNITS[unit]}`;
}

export const rate = (value: number) => `${bytes(value)}/s`;
export const percent = (value: number) => `${integer.format(value)}%`;
/** One decimal below 10%, where most services are. */
export const share = (value: number) => `${(value < 10 ? decimal : integer).format(value)}%`;
/** Rounded down: 99.999% must not be shown as "100%". */
export const uptime = (ratio: number) => `${precise.format(Math.floor(ratio * 10000) / 100)}%`;
export const count = (value: number) => integer.format(value);
export const load = (values: number[]) => values.map((v) => precise.format(v)).join(" / ");

export function duration(seconds: number): string {
  if (seconds < 60) return `${Math.max(0, Math.floor(seconds))} s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h`;
  return `${Math.floor(seconds / 86400)} d`;
}

/** With the smaller unit: "5 h 50 min". */
export function preciseDuration(seconds: number): string {
  const unit = [86400, 3600, 60].find((size) => seconds >= size);
  const rest = unit ? seconds % unit : 0;
  const smaller = unit === 86400 ? 3600 : unit === 3600 ? 60 : 1;
  return rest >= smaller ? `${duration(seconds)} ${duration(rest)}` : duration(seconds);
}

export const ago = (timestamp: number) => `${duration(Date.now() / 1000 - timestamp)} ago`;

export function dateTime(timestamp: number): string {
  return new Date(timestamp * 1000).toLocaleString("en-GB", {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export const ratio = (used: number, total: number) => (total > 0 ? (used / total) * 100 : 0);
