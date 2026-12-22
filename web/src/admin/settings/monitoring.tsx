import { useState } from "react";
import { api, type HubSettings } from "../../api";
import { Button, ConfirmButton, Field, inputClass, Notice } from "../../ui";
import { type Reload, useRequest } from "../useRequest";
import { Section } from "./fields";

export function Maintenance({ message, reload }: { message: string; reload: Reload }) {
  const [draft, setDraft] = useState(message);
  const { busy, notice, run } = useRequest(reload);
  const save = (text: string, success: string) =>
    run(() => api("PUT", "/api/admin/maintenance", { message: text }), success);
  return (
    <Section title="Maintenance" description="Banner shown at the top of the public page. Alerts are still sent.">
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          void save(draft, "Banner published.");
        }}
      >
        <Field label="Message to visitors">
          <textarea
            className={inputClass}
            rows={3}
            maxLength={500}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
        </Field>
        <div className="flex gap-2">
          <Button type="submit" variant="primary" busy={busy} disabled={!draft.trim() || draft.trim() === message}>
            Publish
          </Button>
          {message && (
            <Button
              busy={busy}
              onClick={async () => {
                if (await save("", "Banner removed.")) setDraft("");
              }}
            >
              Remove
            </Button>
          )}
        </div>
        {notice}
      </form>
    </Section>
  );
}

export function Discord({ enabled, reload }: { enabled: boolean; reload: Reload }) {
  const [webhook, setWebhook] = useState("");
  const { busy, notice, run } = useRequest(reload);
  const save = async (url: string, success: string) => {
    if (await run(() => api("PUT", "/api/admin/settings", { discord_webhook: url }), success)) setWebhook("");
  };
  return (
    <Section
      title="Discord alerts"
      description="In Discord: channel settings, Integrations, Webhooks, New webhook, then Copy webhook URL."
    >
      {enabled ? (
        <p className="text-sm">A webhook is configured. Its address stays on the hub.</p>
      ) : (
        <Notice tone="warning">No webhook yet. Incidents are recorded, but nobody is notified.</Notice>
      )}
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          void save(webhook, "Webhook saved. Send a test message to check it.");
        }}
      >
        <Field label={enabled ? "Replace the webhook" : "Webhook URL"}>
          <input
            className={inputClass}
            type="url"
            value={webhook}
            onChange={(e) => setWebhook(e.target.value)}
            placeholder="https://discord.com/api/webhooks/…"
            autoComplete="off"
            required
          />
        </Field>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" variant="primary" busy={busy} disabled={!webhook.trim()}>
            Save
          </Button>
          {enabled && (
            <>
              <Button
                busy={busy}
                onClick={() => run(() => api("POST", "/api/admin/alerts/test"), "Message sent: check the channel.")}
              >
                Send a test message
              </Button>
              <ConfirmButton
                label="Remove"
                confirm="Confirm removal"
                disabled={busy}
                onConfirm={() => void save("", "Webhook removed.")}
              />
            </>
          )}
        </div>
      </form>
      {notice}
    </Section>
  );
}

const LIMITS = [
  ["cpu_percent", "CPU alert (%)", 1, 100],
  ["ram_percent", "RAM alert (%)", 1, 100],
  ["disk_percent", "Disk alert (%)", 1, 100],
  ["grace_sec", "Delay before alert (s)", 0, 3600],
  ["retention_days", "History kept (days)", 1, 365],
] as const;

export function Thresholds({ settings, reload }: { settings: HubSettings; reload: Reload }) {
  const [draft, setDraft] = useState(() => Object.fromEntries(LIMITS.map(([key]) => [key, String(settings[key])])));
  const { busy, notice, run } = useRequest(reload);
  const values = Object.fromEntries(LIMITS.map(([key]) => [key, Number(draft[key])]));
  const changed = LIMITS.some(([key]) => values[key] !== settings[key]);
  return (
    <Section
      title="Thresholds and history"
      description="A problem must last for the whole delay before it alerts. Shortening the history permanently deletes older measurements within the hour."
    >
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          void run(() => api("PUT", "/api/admin/settings", values), "Settings saved.");
        }}
      >
        <div className="grid grid-cols-2 gap-3">
          {LIMITS.map(([key, label, min, max]) => (
            <Field key={key} label={label}>
              <input
                className={inputClass}
                type="number"
                min={min}
                max={max}
                value={draft[key]}
                onChange={(e) => setDraft({ ...draft, [key]: e.target.value })}
                required
              />
            </Field>
          ))}
        </div>
        <Button type="submit" variant="primary" busy={busy} disabled={!changed}>
          Save
        </Button>
        {notice}
      </form>
    </Section>
  );
}
