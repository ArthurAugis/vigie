import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { type Action, api, servicePath } from "../../api";
import { bytes, count, duration, percent, share } from "../../format";
import { Button, Checkbox, ConfirmButton, Field, inputClass, Status } from "../../ui";
import type { ServiceView } from "../store";
import { type Reload, useRequest } from "../useRequest";
import { Certificate } from "./Certificate";
import { KINDS, KindIcon } from "./kinds";

const PROGRESS = { restart: "Restarting…", stop: "Stopping…", start: "Starting…" };
const DONE = { restart: "Service restarted.", stop: "Service stopped.", start: "Service started." };

export function ServiceDialog({
  service,
  reload,
  onClose,
}: {
  service: ServiceView;
  reload: Reload;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState<Action>();
  const { busy, notice, run } = useRequest(reload);
  useEffect(() => dialog.current?.showModal(), []);

  const act = async (action: Action) => {
    setPending(action);
    await run(async () => {
      const reply = await api<{ success: boolean; message: string }>("POST", `${servicePath(service.id)}/action`, {
        action,
      });
      if (!reply.success) throw new Error(reply.message);
    }, DONE[action]);
    setPending(undefined);
  };
  const remove = () => run(() => api("DELETE", `/api/admin/websites/${encodeURIComponent(service.id)}`));

  const reachable = service.state !== "unknown";
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the browser already closes a dialog with Escape
    <dialog
      ref={dialog}
      onClose={onClose}
      // The padding belongs to the content: a click on the dialog itself is on the backdrop.
      onClick={(e) => e.target === dialog.current && dialog.current.close()}
      aria-labelledby="service-title"
      className="m-auto w-[min(34rem,calc(100vw-2rem))] rounded-lg border border-line bg-surface text-ink backdrop:bg-black/50"
    >
      <div className="space-y-6 p-5 sm:p-6">
        <header className="flex items-start gap-3">
          <KindIcon kind={service.kind} />
          <div className="min-w-0 flex-1">
            <h2 id="service-title" className="break-words">
              {service.title}
            </h2>
            <p className="text-sm text-ink-2">
              {KINDS[service.kind].name} on {service.node_id}
            </p>
          </div>
          <Status state={service.state} />
        </header>

        <Details service={service} />

        {service.kind === "http" ? (
          service.is_removable ? (
            <ConfirmButton
              label="Remove this website"
              confirm="Confirm removal"
              disabled={busy}
              onConfirm={() => void remove()}
            />
          ) : (
            <p className="text-sm text-ink-2">
              Declared in <code>agent.toml</code> on {service.node_id}: remove it there.
            </p>
          )
        ) : (
          <div className="space-y-3">
            <div className="flex flex-wrap gap-2">
              {service.state === "stopped" ? (
                <Button variant="primary" busy={busy} onClick={() => act("start")}>
                  Start
                </Button>
              ) : (
                <Button variant="primary" busy={busy} disabled={!reachable} onClick={() => act("restart")}>
                  Restart
                </Button>
              )}
              {service.state !== "stopped" && (
                <ConfirmButton
                  label="Stop"
                  confirm="Confirm stop"
                  disabled={!reachable || busy}
                  onConfirm={() => void act("stop")}
                />
              )}
            </div>
            {pending && (
              <p role="status" className="text-sm text-ink-2">
                {PROGRESS[pending]}
              </p>
            )}
            {!reachable && <p className="text-sm text-ink-2">Server offline: no action possible.</p>}
            {service.kind === "pterodactyl" && (
              <p className="text-sm text-ink-2">
                Wings may restart a server stopped from here by itself. For a lasting stop, use the Pterodactyl panel.
              </p>
            )}
          </div>
        )}
        {notice}

        <Display service={service} reload={reload} />
        <div className="flex justify-end border-t border-line pt-4">
          <Button onClick={() => dialog.current?.close()}>Close</Button>
        </div>
      </div>
    </dialog>
  );
}

function Details({ service: { live, http, host, name, title } }: { service: ServiceView }) {
  const rows: [string, ReactNode][] = [];
  const add = (label: string, value: ReactNode) => rows.push([label, value]);
  if (http) {
    add("Address", http.url);
    add("Response", http.status_code ?? (http.ok ? "Port open" : "None"));
    if (http.ok) add("Response time", `${count(http.latency_ms)} ms`);
    if (http.ssl_days_left !== null) add("Certificate", <Certificate days={http.ssl_days_left} />);
    if (http.error) add("Error", <span className="text-critical">{http.error}</span>);
  }
  if (live) {
    if (title !== live.id) add("Identifier", live.id);
    if (live.status === "running") {
      const cores = host ? `, ${share(live.cpu / host.cores)} of the server` : "";
      add("Processor", `${percent(live.cpu)} of a core${cores}`);
      add("Memory", bytes(live.ram) + (live.ram_limit ? ` of ${bytes(live.ram_limit)}` : ""));
    }
    if (live.uptime_sec !== null) add("Running for", duration(live.uptime_sec));
    add("Restarts", count(live.restarts));
    if (live.oom_killed) add("Last stop", <span className="text-critical">Out of memory</span>);
  }
  if (rows.length === 0) add("Identifier", name);
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-1.5 text-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-ink-2">{label}</dt>
          <dd className="break-words text-right tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function Display({ service, reload }: { service: ServiceView; reload: Reload }) {
  const [isPublic, setIsPublic] = useState(service.is_public);
  const [isFollowed, setIsFollowed] = useState(service.is_followed);
  const [isPrivate, setIsPrivate] = useState(service.is_private);
  const [label, setLabel] = useState(service.public_label ?? "");
  const { busy, notice, run } = useRequest(reload);
  const changed =
    isPublic !== service.is_public ||
    isFollowed !== service.is_followed ||
    isPrivate !== service.is_private ||
    label.trim() !== (service.public_label ?? "");

  const save = (e: FormEvent) => {
    e.preventDefault();
    const body = {
      is_public: isPublic,
      is_followed: isFollowed,
      public_label: label,
      // Refused for anything other than a website added in the panel.
      ...(service.is_removable && { is_private: isPrivate }),
    };
    void run(() => api("PATCH", servicePath(service.id), body));
  };

  return (
    <form onSubmit={save} className="space-y-3 border-t border-line pt-5">
      <Field label="Display name" hint="Used here, in Discord alerts and on the public page.">
        <input
          className={inputClass}
          value={label}
          maxLength={100}
          placeholder={service.live?.name ?? service.name}
          onChange={(e) => setLabel(e.target.value)}
        />
      </Field>
      <div>
        <Checkbox checked={isFollowed} onChange={setIsFollowed}>
          Show on my status page
        </Checkbox>
        <Checkbox checked={isPublic} disabled={isPrivate} onChange={setIsPublic}>
          Show on the public page
        </Checkbox>
        {service.is_removable && (
          <Checkbox
            checked={isPrivate}
            onChange={(checked) => {
              setIsPrivate(checked);
              if (checked) setIsPublic(false);
            }}
          >
            Only visible to me
          </Checkbox>
        )}
      </div>
      {isPrivate && (
        <p className="text-sm text-ink-2">
          Hidden from the other users. It sends no Discord alert, since the channel is shared.
        </p>
      )}
      {notice}
      <Button type="submit" busy={busy} disabled={!changed}>
        Save
      </Button>
    </form>
  );
}
