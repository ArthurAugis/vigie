import type { ReactNode } from "react";
import { Field, inputClass } from "../../ui";

export function Section({
  title,
  description,
  children,
}: {
  title: string;
  description: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="grid gap-4 p-4 sm:p-6 md:grid-cols-2 md:gap-10">
      <div className="space-y-1">
        <h2>{title}</h2>
        <p className="max-w-prose text-sm text-ink-2">{description}</p>
      </div>
      <div className="min-w-0 space-y-3">{children}</div>
    </section>
  );
}

export function Password({
  label,
  hint,
  value,
  onChange,
  isNew,
}: {
  label: string;
  hint?: string;
  value: string;
  onChange: (value: string) => void;
  isNew?: "optional" | "required";
}) {
  return (
    <Field label={label} hint={hint}>
      <input
        className={inputClass}
        type="password"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        minLength={isNew && 12}
        required={isNew !== "optional"}
        autoComplete={isNew ? "new-password" : "current-password"}
      />
    </Field>
  );
}

export function Username({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  return (
    <Field label="Username">
      <input
        className={inputClass}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        maxLength={64}
        autoCapitalize="none"
        autoComplete="off"
        spellCheck={false}
        required
      />
    </Field>
  );
}
