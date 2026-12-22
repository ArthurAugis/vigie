import { type FormEvent, useState } from "react";
import { ApiError, api, errorMessage } from "../api";
import { Button, Field, inputClass, Logo, Notice } from "../ui";

export function Login({ onSuccess }: { onSuccess: () => void }) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [needsCode, setNeedsCode] = useState(false);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      await api("POST", "/api/auth/login", { username, password, code: needsCode ? code : undefined });
      onSuccess();
    } catch (e) {
      if (e instanceof ApiError && e.totpRequired) setNeedsCode(true);
      else setError(errorMessage(e));
      setCode("");
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="mx-auto flex min-h-dvh max-w-sm flex-col justify-center gap-6 px-4 py-10">
      <Logo />
      <h1 className="text-2xl">{needsCode ? "Verification code" : "Log in"}</h1>
      <form onSubmit={submit} className="space-y-4">
        {needsCode ? (
          <Field label="6-digit code" hint="Shown by your authenticator app.">
            <input
              key="code"
              className={inputClass}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              inputMode="numeric"
              autoComplete="one-time-code"
              autoFocus
              required
            />
          </Field>
        ) : (
          <>
            <Field label="Username">
              <input
                className={inputClass}
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                autoCapitalize="none"
                autoFocus
                required
              />
            </Field>
            <Field label="Password">
              <input
                className={inputClass}
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
                required
              />
            </Field>
          </>
        )}
        {error && <Notice tone="critical">{error}</Notice>}
        <Button type="submit" variant="primary" busy={busy} className="w-full">
          {busy ? "Checking…" : "Log in"}
        </Button>
      </form>
      <a href="/" className="text-sm text-ink-2 underline underline-offset-4 hover:text-ink">
        View the public page
      </a>
    </main>
  );
}
