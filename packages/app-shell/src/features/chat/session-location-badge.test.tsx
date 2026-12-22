import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { createChatStore } from "@ora/chat";
import type { SshConnection } from "@ora/contracts";
import { AppI18nProvider } from "../../i18n/i18n";
import { appI18n } from "../../i18n/i18n-instance";
import { useUiStore } from "../../state/stores/ui-store";
import { createTestClient } from "../../test/contracts-transport";
import {
  createHookWrapper,
  createTestQueryClient,
} from "../../test/hook-harness";
import { SessionLocationBadge } from "./session-location-badge";

afterEach(() => act(() => useUiStore.getState().setDialog(null)));

function connectionIn(state: string): SshConnection {
  return {
    id: "server",
    name: "build-box",
    host: "10.0.0.2",
    port: 22,
    user: "dev",
    auth: "password",
    keyPath: null,
    state,
    projects: [{ projectId: "remote", path: "/srv/app" }],
  };
}

function renderBadge(projectId: string, connection: SshConnection) {
  const client = createTestClient({
    listSshConnections: () => ({ connections: [connection] }),
  });
  const Wrapper = createHookWrapper(
    client,
    createTestQueryClient(),
    createChatStore(client.session),
  );
  render(
    <Wrapper>
      <AppI18nProvider>
        <SessionLocationBadge projectId={projectId} />
      </AppI18nProvider>
    </Wrapper>,
  );
}

describe("SessionLocationBadge", () => {
  it("names the server of a connected remote session", async () => {
    renderBadge("remote", connectionIn("ready"));

    expect(await screen.findByText("build-box")).toBeInTheDocument();
    expect(
      screen.getByText(appI18n.t("chat.contextBar.ssh.ready")),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("opens the sign-in dialog of a disconnected server", async () => {
    const connection = connectionIn("disconnected");
    renderBadge("remote", connection);

    await userEvent
      .setup()
      .click(await screen.findByRole("button", { name: /build-box/ }));

    expect(useUiStore.getState().dialog).toEqual({
      kind: "sshProject",
      connection,
    });
  });

  it("says when a session works on this computer", async () => {
    renderBadge("local", connectionIn("ready"));

    expect(
      await screen.findByText(appI18n.t("chat.contextBar.local")),
    ).toBeInTheDocument();
    expect(screen.queryByText("build-box")).toBeNull();
  });
});
