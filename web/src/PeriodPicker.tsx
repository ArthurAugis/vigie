import { useState } from "react";

const PRESETS = [
  [7, "1 week"],
  [30, "1 month"],
  [90, "3 months"],
] as const;
const MAX_DAYS = 365;

const segment =
  "min-h-9 whitespace-nowrap rounded-md px-3 text-sm text-ink-2 hover:text-ink aria-pressed:bg-raised aria-pressed:font-medium aria-pressed:text-ink";

/** Number of days shown on a status page. */
export function PeriodPicker({ days, onChange }: { days: number; onChange: (days: number) => void }) {
  const isPreset = PRESETS.some(([value]) => value === days);
  const [custom, setCustom] = useState(false);
  const isCustom = custom || !isPreset;
  return (
    <div role="group" aria-label="Period shown" className="flex flex-wrap items-center gap-1">
      {PRESETS.map(([value, label]) => (
        <button
          key={value}
          type="button"
          className={segment}
          aria-pressed={!isCustom && value === days}
          onClick={() => {
            setCustom(false);
            onChange(value);
          }}
        >
          {label}
        </button>
      ))}
      <button type="button" className={segment} aria-pressed={isCustom} onClick={() => setCustom(true)}>
        Custom
      </button>
      {isCustom && <DaysInput key={days} days={days} onChange={onChange} />}
    </div>
  );
}

/** Applied with Enter or when leaving the field, not at each digit. */
function DaysInput({ days, onChange }: { days: number; onChange: (days: number) => void }) {
  const [draft, setDraft] = useState(String(days));
  const apply = () => {
    const value = Math.min(MAX_DAYS, Math.max(1, Math.round(Number(draft)) || days));
    setDraft(String(value));
    if (value !== days) onChange(value);
  };
  return (
    <label className="flex items-center gap-2 text-sm">
      <input
        type="number"
        aria-label="Number of days"
        className="min-h-9 w-20 rounded-md border border-line bg-surface px-3 text-base sm:text-sm hover:border-ink-2"
        min={1}
        max={MAX_DAYS}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={apply}
        onKeyDown={(e) => {
          if (e.key === "Enter") apply();
        }}
      />
      days
    </label>
  );
}
