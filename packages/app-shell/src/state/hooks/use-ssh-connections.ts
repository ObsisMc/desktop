import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type {
  CreateSshProjectRequest,
  SshConnection,
  TestSshConnectionRequest,
} from "@ora/contracts";
import { useContractsClient } from "../../contracts-client-context";
import { cacheCreatedProject } from "../data/workspace";
import { startSessionDraft } from "../session-drafts";

const SSH_CONNECTIONS_KEY = ["ssh-connections"] as const;

/** Lists saved SSH servers. Polls because the prototype has no connection-state events. */
export function useSshConnections() {
  const client = useContractsClient();
  return useQuery({
    queryKey: SSH_CONNECTIONS_KEY,
    queryFn: () =>
      client.project
        .listSshConnections({})
        .then((response) => response.connections),
    refetchInterval: 2000,
  });
}

/** Finds the server a project lives on, or undefined for a local project. */
export function useProjectSshConnection(
  projectId: string | null,
): { connection: SshConnection; path: string } | undefined {
  const { data = [] } = useSshConnections();
  for (const connection of data) {
    const project = connection.projects.find(
      (candidate) => candidate.projectId === projectId,
    );
    if (project !== undefined) return { connection, path: project.path };
  }
  return undefined;
}

/** Logs in for real and reports each step. */
export function useTestSsh() {
  const client = useContractsClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: TestSshConnectionRequest) =>
      client.project.testSsh(request),
    // The password must not outlive the request in the mutation cache.
    gcTime: 0,
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: SSH_CONNECTIONS_KEY }),
  });
}

/** Lists one directory on a connected server. */
export function useSshDirectory(connectionId: string | null, path: string) {
  const client = useContractsClient();
  return useQuery({
    queryKey: [...SSH_CONNECTIONS_KEY, "directory", connectionId, path],
    queryFn: () =>
      client.project.listSshDirectory({
        connectionId: connectionId ?? "",
        path,
      }),
    enabled: connectionId !== null && path !== "",
    placeholderData: (previous) => previous,
  });
}

/** Creates a project on a server and selects it, exactly like a local project. */
export function useCreateSshProject() {
  const client = useContractsClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: CreateSshProjectRequest) =>
      client.project.createSsh(request).then((response) => response.project),
    onSuccess: async (project) => {
      cacheCreatedProject(queryClient, project);
      await queryClient.invalidateQueries({ queryKey: SSH_CONNECTIONS_KEY });
      startSessionDraft({ projectId: project.id, taskId: null });
    },
  });
}

/** Closes a connection. */
export function useDisconnectSsh() {
  const client = useContractsClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (connectionId: string) =>
      client.project.disconnectSsh({ connectionId }),
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: SSH_CONNECTIONS_KEY }),
  });
}
