/** Dot that states whether a server is usable right now. */
export function SshConnectionDot({ state }: { state: string }) {
  const colour =
    state === "ready"
      ? "bg-emerald-500"
      : state === "connecting" || state === "reconnecting"
        ? "bg-amber-500"
        : "bg-muted-foreground/40";
  return (
    <span aria-hidden="true" className={`size-1.5 rounded-full ${colour}`} />
  );
}
