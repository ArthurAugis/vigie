import { useMemo, useState, type FormEvent, type ReactNode } from "react";
import { encode } from "uqr";
import { api, errorMessage, type HubSettings, type Overview, type User } from "../api";
import { Button, ConfirmButton, Field, inputClass, Notice } from "../ui";

interface Props {
  overview: Overview;
  reload: () => Promise<void>;
}

type Feedback = { ok: boolean; text: string } | undefined;

/** Runs a request while tracking its state and result. */
function useRequest(reload: Props["reload"]) {
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<Feedback>();
  const run = async (request: () => Promise<unknown>, success?: string) => {
    setBusy(true);
    setFeedback(undefined);
    try {
      await request();
      await reload();
      if (success) setFeedback({ ok: true, text: success });
      return true;
    } catch (e) {
      setFeedback({ ok: false, text: errorMessage(e) });
      return false;
    } finally {
      setBusy(false);
    }
  };
  const notice = feedback && <Notice tone={feedback.ok ? "good" : "critical"}>{feedback.text}</Notice>;
  return { busy, notice, run };
}

export function Settings({ overview, reload }: Props) {
  const me = overview.users.find((user) => user.id === overview.user_id);
  if (!me) return null;
  return (
    <>
      <h1 className="text-lg">Settings</h1>
      <div className="divide-y divide-line rounded-lg border border-line bg-surface">
        <Account me={me} reload={reload} />
        <TwoFactor enabled={me.totp_enabled} username={me.username} reload={reload} />
        <Users users={overview.users} me={me} reload={reload} />
        <Maintenance message={overview.maintenance ?? ""} reload={reload} />
        <Discord enabled={overview.settings.webhook_set} reload={reload} />
        <Thresholds settings={overview.settings} reload={reload} />
      </div>
    </>
  );
}

function Section({ title, description, children }: { title: string; description: ReactNode; children: ReactNode }) {
  return (
    <section className="grid gap-4 p-4 sm:p-6 md:grid-cols-2 md:gap-10">
      <div className="space-y-1">
        <h2>{title}</h2>
        <p className="max-w-prose text-sm text-ink-2">{description}</p>
      </div>
      <div className="space-y-3">{children}</div>
    </section>
  );
}

function Password({ label, hint, value, onChange, isNew }: {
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

function Username({ value, onChange }: { value: string; onChange: (value: string) => void }) {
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

function Account({ me, reload }: { me: User; reload: Props["reload"] }) {
  const [username, setUsername] = useState(me.username);
  const [password, setPassword] = useState("");
  const [current, setCurrent] = useState("");
  const { busy, notice, run } = useRequest(reload);
  const changed = username.trim() !== me.username || password !== "";

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const body = { username, new_password: password || null, current_password: current };
    if (await run(() => api("PUT", "/api/admin/account", body), "Account updated.")) setPassword("");
    setCurrent("");
  };
  return (
    <Section title="Your account" description="A new password logs you out of your other devices.">
      <form onSubmit={submit} className="space-y-3">
        <Username value={username} onChange={setUsername} />
        <Password
          label="New password"
          hint="At least 12 characters. Leave empty to keep the current one."
          value={password}
          onChange={setPassword}
          isNew="optional"
        />
        {changed && <Password label="Current password" value={current} onChange={setCurrent} />}
        <Button type="submit" variant="primary" busy={busy} disabled={!changed}>
          Save
        </Button>
        {notice}
      </form>
    </Section>
  );
}

function Users({ users, me, reload }: { users: User[]; me: User; reload: Props["reload"] }) {
  const [adding, setAdding] = useState(false);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [current, setCurrent] = useState("");
  const { busy, notice, run } = useRequest(reload);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const body = { username, password, current_password: current };
    if (await run(() => api("POST", "/api/admin/users", body), "User created.")) {
      setAdding(false);
      setUsername("");
      setPassword("");
    }
    setCurrent("");
  };
  return (
    <Section
      title="Users"
      description="Every user has full access: they can stop services, change settings and manage users."
    >
      <ul className="divide-y divide-line">
        {users.map((user) => (
          <li key={user.id} className="flex min-h-12 items-center justify-between gap-4 py-2 text-sm">
            <div className="min-w-0">
              <p className="truncate font-medium">{user.username}</p>
              <p className="text-ink-2">{user.totp_enabled ? "2FA enabled" : "No 2FA"}</p>
            </div>
            {user.id === me.id ? (
              <span className="text-ink-2">You</span>
            ) : (
              <ConfirmButton
                label="Delete"
                confirm="Confirm deletion"
                disabled={busy}
                onConfirm={() => void run(() => api("DELETE", `/api/admin/users/${user.id}`), "User deleted.")}
              />
            )}
          </li>
        ))}
      </ul>
      {adding ? (
        <form onSubmit={submit} className="space-y-3 border-t border-line pt-4">
          <Username value={username} onChange={setUsername} />
          <Password label="Password" hint="At least 12 characters." value={password} onChange={setPassword} isNew="required" />
          <Password label="Your own password" value={current} onChange={setCurrent} />
          <div className="flex gap-2">
            <Button type="submit" variant="primary" busy={busy}>
              Create user
            </Button>
            <Button onClick={() => setAdding(false)}>Cancel</Button>
          </div>
        </form>
      ) : (
        <Button onClick={() => setAdding(true)}>Add a user</Button>
      )}
      {notice}
    </Section>
  );
}

function Maintenance({ message, reload }: { message: string; reload: Props["reload"] }) {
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
          <textarea className={inputClass} rows={3} maxLength={500} value={draft} onChange={(e) => setDraft(e.target.value)} />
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

function Discord({ enabled, reload }: { enabled: boolean; reload: Props["reload"] }) {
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

function Thresholds({ settings, reload }: { settings: HubSettings; reload: Props["reload"] }) {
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

function TwoFactor({ enabled, username, reload }: { enabled: boolean; username: string; reload: Props["reload"] }) {
  const [setup, setSetup] = useState<{ secret: string; uri: string }>();
  const [code, setCode] = useState("");
  const { busy, notice, run } = useRequest(reload);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const [path, success] = enabled
      ? ["disable", "Two-factor authentication disabled."]
      : ["enable", "Two-factor authentication enabled."];
    if (await run(() => api("POST", `/api/admin/totp/${path}`, { code }), success)) setSetup(undefined);
    setCode("");
  };

  return (
    <Section
      title="Two-factor authentication"
      description={
        <>
          Asks for a code from your phone at every login. If you lose it, run{" "}
          <code>vigie disable-2fa {username}</code> on the hub server.
        </>
      }
    >
      {!enabled && !setup ? (
        <Button
          variant="primary"
          busy={busy}
          onClick={() => run(async () => setSetup(await api("POST", "/api/admin/totp/setup")))}
        >
          Enable
        </Button>
      ) : (
        <form onSubmit={submit} className="space-y-3">
          {setup && !enabled && (
            <>
              <p className="text-sm">Scan this code with your app, or type the key by hand.</p>
              <QrCode text={setup.uri} />
              <p className="break-all font-mono text-sm">{setup.secret.match(/.{1,4}/g)?.join(" ")}</p>
            </>
          )}
          <Field label="6-digit code">
            <input
              className={inputClass}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              inputMode="numeric"
              autoComplete="one-time-code"
              required
            />
          </Field>
          <Button type="submit" variant={enabled ? "danger" : "primary"} busy={busy}>
            {enabled ? "Disable" : "Verify and enable"}
          </Button>
        </form>
      )}
      {notice}
    </Section>
  );
}

function QrCode({ text }: { text: string }) {
  const { size, path } = useMemo(() => {
    const { data, size } = encode(text, { border: 2 });
    const path = data.flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : ""))).join("");
    return { size, path };
  }, [text]);
  // Always black on white: many readers reject an inverted code.
  return (
    <svg viewBox={`0 0 ${size} ${size}`} className="size-44 rounded" role="img" aria-label="QR code to scan" shapeRendering="crispEdges">
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}
