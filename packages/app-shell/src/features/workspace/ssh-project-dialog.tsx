import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type {
  SshAuthKind,
  SshConnection,
  SshStep,
  TestSshConnectionResponse,
} from "@ora/contracts";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
} from "@ora/ui";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconCheck,
  IconCircleDashed,
  IconFile,
  IconFolder,
  IconLoader2,
  IconX,
} from "@tabler/icons-react";
import { localizeContractError } from "../../i18n/contract-error";
import {
  useCreateSshProject,
  useDisconnectSsh,
  useSshDirectory,
  useTestSsh,
} from "../../state/hooks/use-ssh-connections";

const STEPS = ["reach", "host_key", "login", "system", "install"] as const;

/**
 * Adds a project on an SSH server without leaving the chat: first prove the server works, then
 * pick a directory. A saved connection opens on whichever step still needs the user.
 */
export function SshProjectDialog({
  connection,
  onClose,
}: {
  connection?: SshConnection;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [host, setHost] = useState(connection?.host ?? "");
  const [port, setPort] = useState(String(connection?.port ?? 22));
  const [user, setUser] = useState(connection?.user ?? "");
  const [auth, setAuth] = useState<SshAuthKind>(connection?.auth ?? "key");
  const [keyPath, setKeyPath] = useState(connection?.keyPath ?? "");
  const [password, setPassword] = useState("");
  const [result, setResult] = useState<TestSshConnectionResponse | null>(null);
  const [step, setStep] = useState<"server" | "directory">(
    connection?.state === "ready" ? "directory" : "server",
  );
  const [path, setPath] = useState(connection?.projects[0]?.path ?? "/");
  const test = useTestSsh();
  const create = useCreateSshProject();
  const disconnect = useDisconnectSsh();
  const connectionId = result?.connectionId ?? connection?.id ?? null;
  const directory = useSshDirectory(
    step === "directory" ? connectionId : null,
    path,
  );

  const runTest = (trustedFingerprint?: string) => {
    test.mutate(
      {
        connectionId,
        host: host.trim(),
        port: Number(port),
        user: user.trim(),
        auth,
        keyPath: auth === "key" && keyPath.trim() ? keyPath.trim() : null,
        password: password === "" ? null : password,
        trustedFingerprint: trustedFingerprint ?? null,
      },
      {
        onSuccess: (response) => {
          setResult(response);
          if (response.ready && response.home !== null && !connection) {
            setPath(response.home);
          }
        },
      },
    );
  };
  // Closing without saving must not leave a login behind.
  const close = () => {
    if (!connection && connectionId !== null && !create.isSuccess) {
      disconnect.mutate(connectionId);
    }
    onClose();
  };
  const changed = <T,>(set: (value: T) => void) => {
    return (value: T) => {
      set(value);
      setResult(null);
    };
  };
  const complete =
    host.trim() !== "" &&
    user.trim() !== "" &&
    Number(port) > 0 &&
    Number(port) < 65536;

  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {step === "server"
              ? t(connection ? "ssh.reconnectTitle" : "ssh.addTitle")
              : t("ssh.pickDirectory")}
          </DialogTitle>
          <DialogDescription>{t("ssh.agentLocal")}</DialogDescription>
        </DialogHeader>
        {step === "server" ? (
          <form
            className="space-y-3"
            onSubmit={(event) => {
              event.preventDefault();
              if (complete && !test.isPending) runTest();
            }}
          >
            <div className="grid grid-cols-[1fr_5rem] gap-2">
              <Field id={`${id}-host`} label={t("ssh.host")}>
                <Input
                  id={`${id}-host`}
                  value={host}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="192.168.1.10"
                  onChange={(e) => changed(setHost)(e.target.value)}
                />
              </Field>
              <Field id={`${id}-port`} label={t("ssh.port")}>
                <Input
                  id={`${id}-port`}
                  value={port}
                  inputMode="numeric"
                  onChange={(e) => changed(setPort)(e.target.value)}
                />
              </Field>
            </div>
            <Field id={`${id}-user`} label={t("ssh.user")}>
              <Input
                id={`${id}-user`}
                value={user}
                autoComplete="off"
                spellCheck={false}
                onChange={(e) => changed(setUser)(e.target.value)}
              />
            </Field>
            <div
              role="radiogroup"
              aria-label={t("ssh.auth")}
              className="flex gap-1 rounded-md bg-muted p-1"
            >
              {(["key", "password"] as const).map((kind) => (
                <button
                  key={kind}
                  type="button"
                  role="radio"
                  aria-checked={auth === kind}
                  className={`flex-1 rounded-sm px-2 py-1 text-xs transition-colors ${auth === kind ? "bg-background font-medium shadow-xs" : "text-muted-foreground"}`}
                  onClick={() => changed(setAuth)(kind)}
                >
                  {t(`ssh.auth.${kind}`)}
                </button>
              ))}
            </div>
            {auth === "key" ? (
              <Field id={`${id}-key`} label={t("ssh.keyPath")}>
                <Input
                  id={`${id}-key`}
                  value={keyPath}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={t("ssh.keyAuto")}
                  onChange={(e) => changed(setKeyPath)(e.target.value)}
                />
              </Field>
            ) : (
              <Field id={`${id}-password`} label={t("ssh.auth.password")}>
                <Input
                  id={`${id}-password`}
                  type="password"
                  value={password}
                  autoComplete="off"
                  onChange={(e) => changed(setPassword)(e.target.value)}
                />
              </Field>
            )}
            {(test.isPending || result !== null) && (
              <StepList steps={result?.steps} pending={test.isPending} />
            )}
            {test.isError && (
              <p role="alert" className="text-xs text-destructive">
                {localizeContractError(test.error, t)}
              </p>
            )}
            <p className="text-[11px] text-muted-foreground">
              {t("ssh.testHint")}
            </p>
            <DialogFooter>
              {result?.fingerprint ? (
                <Button
                  type="button"
                  disabled={test.isPending}
                  onClick={() => runTest(result.fingerprint ?? undefined)}
                >
                  {t("ssh.trust")}
                </Button>
              ) : (
                <Button
                  type="submit"
                  variant={result?.ready ? "outline" : "default"}
                  disabled={!complete || test.isPending}
                >
                  {t("ssh.test")}
                </Button>
              )}
              {result?.ready && (
                <Button
                  type="button"
                  onClick={() =>
                    connection ? onClose() : setStep("directory")
                  }
                >
                  {t(connection ? "ssh.done" : "ssh.next")}
                </Button>
              )}
            </DialogFooter>
          </form>
        ) : (
          <div className="space-y-3">
            <div className="flex gap-2">
              <Input
                aria-label={t("ssh.directory")}
                value={path}
                spellCheck={false}
                className="font-mono text-xs"
                onChange={(e) => setPath(e.target.value)}
              />
              <Button
                type="button"
                variant="outline"
                size="icon"
                aria-label={t("ssh.parent")}
                disabled={path === "/"}
                onClick={() =>
                  setPath(
                    path.replace(/\/+$/, "").replace(/\/[^/]*$/, "") || "/",
                  )
                }
              >
                <IconArrowUp className="size-4" />
              </Button>
            </div>
            <div className="h-52 overflow-y-auto rounded-md border p-1 text-xs">
              {directory.data?.error ? (
                <p role="alert" className="p-2 text-destructive">
                  {directory.data.error}
                </p>
              ) : (
                <>
                  {directory.data?.folders.map((name) => (
                    <button
                      key={name}
                      type="button"
                      className="flex w-full items-center gap-2 rounded-sm px-2 py-1 text-left hover:bg-muted"
                      onClick={() =>
                        setPath(`${path.replace(/\/+$/, "")}/${name}`)
                      }
                    >
                      <IconFolder className="size-3.5 text-muted-foreground" />
                      {name}
                    </button>
                  ))}
                  {directory.data?.files.map((name) => (
                    <div
                      key={name}
                      className="flex items-center gap-2 px-2 py-1 text-muted-foreground"
                    >
                      <IconFile className="size-3.5" />
                      {name}
                    </div>
                  ))}
                </>
              )}
            </div>
            {directory.data && !directory.data.error && (
              <p className="text-[11px] text-muted-foreground">
                {t(directory.data.writable ? "ssh.writable" : "ssh.readOnly")}
              </p>
            )}
            {create.isError && (
              <p role="alert" className="text-xs text-destructive">
                {localizeContractError(create.error, t)}
              </p>
            )}
            <DialogFooter>
              <Button
                type="button"
                disabled={
                  connectionId === null ||
                  !directory.data ||
                  directory.data.error !== null ||
                  create.isPending
                }
                onClick={() =>
                  create.mutate(
                    {
                      connectionId: connectionId ?? "",
                      name: path.split("/").filter(Boolean).at(-1) ?? "/",
                      path,
                    },
                    { onSuccess: onClose },
                  )
                }
              >
                {t("ssh.save")}
              </Button>
            </DialogFooter>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

function Field({
  id,
  label,
  children,
}: {
  id: string;
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div className="space-y-1">
      <label htmlFor={id} className="text-xs font-medium">
        {label}
      </label>
      {children}
    </div>
  );
}

/** Shows where a connection attempt got to, and why it stopped there. */
function StepList({
  steps,
  pending,
}: {
  steps: SshStep[] | undefined;
  pending: boolean;
}) {
  const { t } = useTranslation();
  return (
    <ul className="space-y-1 rounded-md border p-2 text-xs" aria-live="polite">
      {STEPS.map((name) => {
        const step = pending
          ? undefined
          : steps?.find((candidate) => candidate.step === name);
        return (
          <li key={name} className="flex items-start gap-2">
            <span className="mt-px shrink-0">
              {step === undefined ? (
                <IconLoader2 className="size-3.5 animate-spin text-muted-foreground" />
              ) : step.status === "ok" ? (
                <IconCheck className="size-3.5 text-emerald-600" />
              ) : step.status === "failed" ? (
                <IconX className="size-3.5 text-destructive" />
              ) : step.status === "confirm" ? (
                <IconAlertTriangle className="size-3.5 text-amber-600" />
              ) : (
                <IconCircleDashed className="size-3.5 text-muted-foreground" />
              )}
            </span>
            <span className="min-w-0 break-words">
              {t(`ssh.step.${name}`)}
              {step?.detail && (
                <span
                  className={
                    step.status === "failed"
                      ? "text-destructive"
                      : "text-muted-foreground"
                  }
                >
                  {" · "}
                  {step.detail}
                </span>
              )}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
