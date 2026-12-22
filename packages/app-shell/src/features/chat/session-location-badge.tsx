import { useTranslation } from "react-i18next";
import { Button } from "@ora/ui";
import { IconDeviceLaptop, IconServer } from "@tabler/icons-react";
import {
  useProjectSshConnection,
  useSshConnections,
} from "../../state/hooks/use-ssh-connections";
import { useUiStore } from "../../state/stores/ui-store";
import { SshConnectionDot } from "./ssh-connection-dot";

const BADGE_CLASS =
  "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-md px-1.5 text-xs font-normal text-muted-foreground";

/**
 * States where an open session works, since its composer no longer offers the environment picker.
 *
 * "This computer" only needs saying once a server exists to confuse it with. A server that needs
 * the user is a button, because the password is not kept and nothing else on screen asks for it.
 */
export function SessionLocationBadge({ projectId }: { projectId: string }) {
  const { t } = useTranslation();
  const { data: connections = [] } = useSshConnections();
  const remote = useProjectSshConnection(projectId);
  const setDialog = useUiStore((s) => s.setDialog);

  if (connections.length === 0) return null;
  if (remote === undefined) {
    return (
      <span className={BADGE_CLASS}>
        <IconDeviceLaptop className="size-3.5" />
        {t("chat.contextBar.local")}
      </span>
    );
  }

  const { connection, path } = remote;
  const hint = t("chat.contextBar.sshHint", { server: connection.name, path });
  const content = (
    <>
      <IconServer className="size-3.5" />
      <span className="max-w-40 truncate">{connection.name}</span>
      <SshConnectionDot state={connection.state} />
      {t(`chat.contextBar.ssh.${connection.state}`)}
    </>
  );
  if (["ready", "connecting", "reconnecting"].includes(connection.state)) {
    return (
      <span className={BADGE_CLASS} title={hint}>
        {content}
      </span>
    );
  }
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className={BADGE_CLASS}
      title={hint}
      onClick={() => setDialog({ kind: "sshProject", connection })}
    >
      {content}
      <span className="font-medium text-foreground">
        {t("chat.sessionLocation.connect")}
      </span>
    </Button>
  );
}
