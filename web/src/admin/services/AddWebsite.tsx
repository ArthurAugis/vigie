import { type FormEvent, useState } from "react";
import { api } from "../../api";
import { Button, Checkbox, Field, inputClass } from "../../ui";
import { type Reload, useRequest } from "../useRequest";

export function AddWebsite({
  nodes,
  reload,
  privateByDefault = false,
}: {
  nodes: string[];
  reload: Reload;
  privateByDefault?: boolean;
}) {
  const [url, setUrl] = useState("");
  const [node, setNode] = useState(nodes[0] ?? "");
  const [isPrivate, setIsPrivate] = useState(privateByDefault);
  const { busy, notice, run } = useRequest(reload);
  if (nodes.length === 0) return null;

  const add = async (e: FormEvent) => {
    e.preventDefault();
    if (await run(() => api("POST", "/api/admin/websites", { node_id: node, url, is_private: isPrivate }))) setUrl("");
  };
  return (
    <form onSubmit={add} className="space-y-3 rounded-lg border border-line bg-surface p-4">
      <div className="flex flex-wrap items-end gap-3">
        <div className="min-w-56 flex-1">
          <Field label="Monitor a website">
            <input
              className={inputClass}
              value={url}
              maxLength={500}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="example.com"
              inputMode="url"
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
              required
            />
          </Field>
        </div>
        {nodes.length > 1 && (
          <Field label="Checked from">
            <select className={inputClass} value={node} onChange={(e) => setNode(e.target.value)}>
              {nodes.map((id) => (
                <option key={id}>{id}</option>
              ))}
            </select>
          </Field>
        )}
        <Button type="submit" variant="primary" busy={busy} disabled={!url.trim()}>
          Add
        </Button>
      </div>
      <Checkbox checked={isPrivate} onChange={setIsPrivate}>
        Only visible to me, on my status page
      </Checkbox>
      {notice}
    </form>
  );
}
