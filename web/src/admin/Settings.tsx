import { useMemo, useState, type FormEvent, type ReactNode } from "react";
import { encode } from "uqr";
import { api, errorMessage, type Overview } from "../api";
import { Button, Field, inputClass, Notice } from "../ui";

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
  return (
    <>
      <h1 className="text-lg">Settings</h1>
      <div className="divide-y divide-line rounded-lg border border-line bg-surface">
        <Maintenance message={overview.maintenance ?? ""} reload={reload} />
        <Alerts enabled={overview.alerts_enabled} reload={reload} />
        <TwoFactor enabled={overview.totp_enabled} reload={reload} />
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

function Alerts({ enabled, reload }: { enabled: boolean; reload: Props["reload"] }) {
  const { busy, notice, run } = useRequest(reload);
  return (
    <Section
      title="Discord alerts"
      description={
        <>
          The webhook and thresholds are set under <code>[alerts]</code> in <code>hub.toml</code>.
        </>
      }
    >
      {enabled ? (
        <>
          <Button busy={busy} onClick={() => run(() => api("POST", "/api/admin/alerts/test"), "Message sent: check the channel.")}>
            {busy ? "Sending…" : "Send a test message"}
          </Button>
          {notice}
        </>
      ) : (
        <Notice tone="warning">
          No webhook configured. Incidents are recorded, but nobody is notified.
        </Notice>
      )}
    </Section>
  );
}

function TwoFactor({ enabled, reload }: { enabled: boolean; reload: Props["reload"] }) {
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
          <code>vigie disable-2fa</code> on the hub server.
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
