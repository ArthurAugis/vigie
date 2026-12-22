import type { NodeError } from "../api";
import { dateTime } from "../format";

export function Errors({ errors }: { errors: NodeError[] }) {
  return (
    <section className="space-y-3">
      <h1 className="text-lg">Recent errors</h1>
      {errors.length === 0 ? (
        <p className="max-w-prose text-sm text-ink-2">
          No error received since the hub started. New lines from PM2 error logs appear here
          live.
        </p>
      ) : (
        <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
          {errors.map((error, i) => (
            // New errors arrive at the top: counting from the end keeps keys stable.
            <li key={errors.length - i} className="p-4 text-sm">
              <div className="mb-1 flex flex-wrap justify-between gap-x-4">
                <p>
                  <span className="font-medium">{error.service_name}</span>
                  <span className="text-ink-2"> on {error.node_id}</span>
                </p>
                <time className="text-ink-2" dateTime={new Date(error.timestamp * 1000).toISOString()}>
                  {dateTime(error.timestamp)}
                </time>
              </div>
              <Message text={error.message} />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function Message({ text }: { text: string }) {
  const [first = "", ...rest] = text.split("\n");
  if (rest.length === 0) return <pre className="whitespace-pre-wrap break-words">{first}</pre>;
  return (
    <details>
      <summary className="break-words font-mono">{first}</summary>
      <pre className="mt-2 overflow-x-auto text-ink-2">{rest.join("\n")}</pre>
    </details>
  );
}
