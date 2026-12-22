import { type FormEvent, useMemo, useState } from "react";
import { encode } from "uqr";
import { api } from "../../api";
import { Button, Field, inputClass } from "../../ui";
import { type Reload, useRequest } from "../useRequest";
import { Section } from "./fields";

export function TwoFactor({ enabled, username, reload }: { enabled: boolean; username: string; reload: Reload }) {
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
          Asks for a code from your phone at every login. If you lose it, run <code>vigie disable-2fa {username}</code>{" "}
          on the hub server.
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
    <svg
      viewBox={`0 0 ${size} ${size}`}
      className="size-44 rounded"
      role="img"
      aria-label="QR code to scan"
      shapeRendering="crispEdges"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}
