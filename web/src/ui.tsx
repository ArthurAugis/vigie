import { type ButtonHTMLAttributes, type ReactNode, useEffect, useState } from "react";

const PATHS = {
  ok: "M8 12.500l2.700 2.700L16 9.500",
  warning: "M12 8v4.500M12 16v.01",
  down: "M9 9l6 6M15 9l-6 6",
  stopped: "M9 9h6v6H9z",
  unknown: "M8.500 12h7",
};

export type Tone = "good" | "warning" | "critical" | "muted";

const TONES: Record<Tone, string> = {
  good: "text-good",
  warning: "text-warning",
  critical: "text-critical",
  muted: "text-ink-2",
};

export function StatusIcon({ icon, tone, size = 18 }: { icon: keyof typeof PATHS; tone: Tone; size?: number }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      className={`shrink-0 ${TONES[tone]}`}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {icon === "warning" ? <path d="M12 3.500 2.800 19.500h18.400z" /> : <circle cx="12" cy="12" r="9" />}
      <path d={PATHS[icon]} />
    </svg>
  );
}

const STATES = {
  online: ["ok", "good", "Online"],
  degraded: ["warning", "warning", "Degraded"],
  offline: ["down", "critical", "Offline"],
  operational: ["ok", "good", "Operational"],
  running: ["ok", "good", "Running"],
  stopped: ["stopped", "muted", "Stopped"],
  errored: ["down", "critical", "Failed"],
  unknown: ["unknown", "muted", "Unknown"],
  pending: ["unknown", "muted", "Checking…"],
} as const;

export type State = keyof typeof STATES;

export function Status({ state, label }: { state: State; label?: string }) {
  const [icon, tone, text] = STATES[state];
  return (
    <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-sm">
      <StatusIcon icon={icon} tone={tone} />
      {label ?? text}
    </span>
  );
}

const BUTTONS = {
  primary: "bg-accent text-on-accent hover:brightness-110 active:brightness-95",
  quiet: "border border-line bg-surface hover:bg-raised active:bg-line",
  danger: "border border-critical text-critical hover:bg-critical hover:text-surface",
};

export function Button({
  variant = "quiet",
  busy = false,
  className = "",
  children,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: keyof typeof BUTTONS; busy?: boolean }) {
  return (
    <button
      type="button"
      {...props}
      disabled={busy || props.disabled}
      aria-busy={busy}
      className={`inline-flex min-h-9 items-center justify-center rounded-md px-3 text-sm font-medium transition-colors ${BUTTONS[variant]} ${className}`}
    >
      {children}
    </button>
  );
}

export const inputClass =
  "min-h-9 w-full rounded-md border border-line bg-surface px-3 py-1.5 text-base sm:text-sm hover:border-ink-2";

export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="block space-y-1.5">
      <span className="text-sm font-medium">{label}</span>
      {children}
      {hint && <span className="block text-sm text-ink-2">{hint}</span>}
    </label>
  );
}

export function Checkbox({
  checked,
  disabled,
  onChange,
  children,
}: {
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  children: ReactNode;
}) {
  return (
    <label className="flex min-h-9 w-fit items-center gap-2 text-sm">
      <input
        type="checkbox"
        className="size-4 shrink-0"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      {children}
    </label>
  );
}

/** Usage level: the value is always written, color only supports it. */
export function Meter({ label, value, text }: { label: string; value: number; text: string }) {
  const fill = value >= 90 ? "bg-fill-critical" : value >= 75 ? "bg-fill-warning" : "bg-accent";
  return (
    <span className="block min-w-0">
      <span className="flex justify-between gap-2 text-sm">
        <span className="truncate text-ink-2">{label}</span>
        <span className="whitespace-nowrap tabular-nums">{text}</span>
      </span>
      <span
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(value)}
        aria-valuetext={text}
        className="mt-1.5 block h-1.5 overflow-hidden rounded-full bg-raised"
      >
        <span
          className={`block h-full rounded-full transition-[width] duration-200 ${fill}`}
          style={{ width: `${Math.min(100, value)}%` }}
        />
      </span>
    </span>
  );
}

export function Notice({ tone, children }: { tone: "critical" | "good" | "warning"; children: ReactNode }) {
  const icon = { critical: "down", good: "ok", warning: "warning" } as const;
  return (
    <div role={tone === "good" ? "status" : "alert"} className="flex items-start gap-2 text-sm">
      <StatusIcon icon={icon[tone]} tone={tone} />
      <div className="min-w-0 break-words">{children}</div>
    </div>
  );
}

/** Only becomes visible if loading takes a while: a brief flash is worse than nothing. */
export function Skeleton({ rows, height = "h-16" }: { rows: number; height?: string }) {
  return (
    <div role="status" aria-label="Loading" className="appear-late space-y-3">
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className={`${height} animate-pulse rounded-lg bg-raised`} />
      ))}
    </div>
  );
}

export function Logo() {
  return (
    <span className="inline-flex items-center gap-2 font-semibold">
      <img src="/favicon.svg" alt="" width={24} height={24} />
      Vigie
    </span>
  );
}

/** Two clicks, without a modal; the request cancels itself after 5 s. */
export function ConfirmButton({
  label,
  confirm,
  disabled,
  onConfirm,
}: {
  label: string;
  confirm: string;
  disabled?: boolean;
  onConfirm: () => void;
}) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(false), 5000);
    return () => clearTimeout(timer);
  }, [armed]);
  return (
    <Button
      variant={armed ? "danger" : "quiet"}
      disabled={disabled}
      onClick={() => {
        if (armed) onConfirm();
        setArmed(!armed);
      }}
    >
      {armed ? confirm : label}
    </Button>
  );
}
