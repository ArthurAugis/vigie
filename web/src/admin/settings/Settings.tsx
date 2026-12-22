import type { Overview } from "../../api";
import { PageEditor } from "../PageEditor";
import type { ServiceView } from "../store";
import type { Reload } from "../useRequest";
import { Account, Users } from "./accounts";
import { Section } from "./fields";
import { Discord, Maintenance, Thresholds } from "./monitoring";
import { TwoFactor } from "./TwoFactor";

export function Settings({
  overview,
  services,
  reload,
}: {
  overview: Overview;
  services: ServiceView[];
  reload: Reload;
}) {
  const me = overview.users.find((user) => user.id === overview.user_id);
  if (!me) return null;
  return (
    <>
      <h1 className="text-lg">Settings</h1>
      <div className="divide-y divide-line rounded-lg border border-line bg-surface">
        <Account me={me} reload={reload} />
        <TwoFactor enabled={me.totp_enabled} username={me.username} reload={reload} />
        <Users users={overview.users} me={me} reload={reload} />
        <Section title="Public page" description="Services shown to visitors, their categories and their order.">
          <PageEditor page="public" services={services} reload={reload} />
        </Section>
        <Maintenance message={overview.maintenance ?? ""} reload={reload} />
        <Discord enabled={overview.settings.webhook_set} reload={reload} />
        <Thresholds settings={overview.settings} reload={reload} />
      </div>
    </>
  );
}
