import { type FormEvent, useState } from "react";
import { api, type User } from "../../api";
import { Button, ConfirmButton } from "../../ui";
import { type Reload, useRequest } from "../useRequest";
import { Password, Section, Username } from "./fields";

export function Account({ me, reload }: { me: User; reload: Reload }) {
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

export function Users({ users, me, reload }: { users: User[]; me: User; reload: Reload }) {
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
          <Password
            label="Password"
            hint="At least 12 characters."
            value={password}
            onChange={setPassword}
            isNew="required"
          />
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
