import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { createChatStore } from "@ora/chat";
import type { ListSshDirectoryResponse, SshConnection } from "@ora/contracts";
import { AppI18nProvider } from "../../i18n/i18n";
import { appI18n } from "../../i18n/i18n-instance";
import { createTestClient } from "../../test/contracts-transport";
import {
  createHookWrapper,
  createTestQueryClient,
} from "../../test/hook-harness";
import { SshProjectDialog } from "./ssh-project-dialog";

const CONNECTION: SshConnection = {
  id: "server",
  name: "server",
  host: "127.0.0.1",
  port: 22,
  user: "dev",
  auth: "password",
  keyPath: null,
  state: "ready",
  projects: [{ projectId: "p1", path: "/srv/app" }],
};

/** Folders of the fake server; a listed folder without an entry here cannot be opened. */
const FOLDERS: Record<string, string[]> = {
  "/srv/app": ["Docs", "secret", "secrets-old", "tests"],
  "/srv/app/tests": [],
};

function listDirectory({ path }: { path: string }): ListSshDirectoryResponse {
  const folders = FOLDERS[path];
  return {
    path,
    folders: folders ?? [],
    files: [],
    writable: folders !== undefined,
    error: folders === undefined ? `cannot open ${path}` : null,
  };
}

async function renderPicker() {
  const client = createTestClient({ listSshDirectory: listDirectory });
  const Wrapper = createHookWrapper(
    client,
    createTestQueryClient(),
    createChatStore(client.session),
  );
  render(
    <Wrapper>
      <AppI18nProvider>
        <SshProjectDialog connection={CONNECTION} onClose={() => {}} />
      </AppI18nProvider>
    </Wrapper>,
  );
  await screen.findByRole("button", { name: "tests" });
  return {
    user: userEvent.setup(),
    path: screen.getByRole("textbox", { name: appI18n.t("ssh.directory") }),
    save: screen.getByRole("button", { name: appI18n.t("ssh.save") }),
  };
}

describe("SshProjectDialog directory picker", () => {
  it("offers folders that start with a partly typed name", async () => {
    const { user, path, save } = await renderPicker();

    await user.type(path, "/tes");

    await screen.findByText(appI18n.t("ssh.matchingFolders"));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button", { name: "Docs" })).toBeNull();
    expect(save).toHaveProperty("disabled", true);

    await user.click(screen.getByRole("button", { name: "tests" }));

    expect(path).toHaveProperty("value", "/srv/app/tests");
    await waitFor(() => expect(save).toHaveProperty("disabled", false));
  });

  it("matches regardless of letter case", async () => {
    const { user, path } = await renderPicker();

    await user.type(path, "/doc");

    await screen.findByText(appI18n.t("ssh.matchingFolders"));
    expect(screen.getByRole("button", { name: "Docs" })).toBeTruthy();
  });

  it("keeps the server's error when nothing matches", async () => {
    const { user, path } = await renderPicker();

    await user.type(path, "/zzz");

    expect(await screen.findByText("cannot open /srv/app/zzz")).toBeTruthy();
  });

  it("keeps the server's error for an existing folder that cannot be opened", async () => {
    const { user, path } = await renderPicker();

    await user.type(path, "/secret");

    expect(await screen.findByText("cannot open /srv/app/secret")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "secrets-old" })).toBeNull();
  });
});
