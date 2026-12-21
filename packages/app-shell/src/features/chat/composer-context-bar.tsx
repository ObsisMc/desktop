import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@ora/ui";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconDeviceLaptop,
  IconFolder,
  IconGitBranch,
  IconPlus,
  IconServer,
} from "@tabler/icons-react";
import { useProjects } from "../../state/hooks/use-projects";
import {
  useProjectSshConnection,
  useSshConnections,
} from "../../state/hooks/use-ssh-connections";
import { useTasks } from "../../state/hooks/use-tasks";
import { useWorkspaceGitAvailability } from "../../state/hooks/use-workspace-git";
import { useUiStore } from "../../state/stores/ui-store";
import { startSessionDraft } from "../../state/session-drafts";
import { useWorkspaceSelectionStore } from "../../state/stores/workspace-selection-store";

/**
 * The compact row above the composer that states which project, environment,
 * and worktree a new task will run against.
 *
 * All three follow the workspace selection; the environment is the place the selected project lives.
 */
export function ComposerContextBar() {
  return (
    <div className="flex min-w-0 flex-1 items-center gap-1">
      <ProjectTab />
      <BranchTab />
      <EnvironmentTab />
    </div>
  );
}

/** Colour of the dot that states whether a server is usable right now. */
function connectionDot(state: string): string {
  if (state === "ready") return "bg-emerald-500";
  if (state === "connecting" || state === "reconnecting") return "bg-amber-500";
  return "bg-muted-foreground/40";
}

/**
 * Chooses where the agent works: this computer, or a project on an SSH server.
 *
 * The execution place belongs to the project, so picking a server means picking one of its
 * projects, and this tab only reflects the current selection.
 */
function EnvironmentTab() {
  const { t } = useTranslation();
  const { data: projects = [] } = useProjects();
  const { data: connections = [] } = useSshConnections();
  const projectId = useWorkspaceSelectionStore((s) => s.selection.projectId);
  const remote = useProjectSshConnection(projectId);
  const setDialog = useUiStore((s) => s.setDialog);
  const remoteIds = new Set(
    connections.flatMap((c) => c.projects.map((project) => project.projectId)),
  );
  const localProject = projects.find((project) => !remoteIds.has(project.id));
  const select = (id: string) =>
    startSessionDraft({ projectId: id, taskId: null });

  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className={`${CONTEXT_TAB_CLASS} shrink-0`}
            aria-label={t("chat.contextBar.selectEnvironment")}
            title={
              remote &&
              t("chat.contextBar.sshHint", {
                server: remote.connection.name,
                path: remote.path,
              })
            }
          />
        }
      >
        {remote === undefined ? (
          <IconDeviceLaptop className="size-3.5" />
        ) : (
          <IconServer className="size-3.5" />
        )}
        {remote?.connection.name ?? t("chat.contextBar.local")}
        {remote && (
          <span
            className={`size-1.5 rounded-full ${connectionDot(remote.connection.state)}`}
          />
        )}
        <IconChevronDown
          className="size-3 opacity-50 transition-transform group-data-popup-open/context-trigger:rotate-180"
          aria-hidden="true"
        />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" side="top" className="w-60">
        <DropdownMenuGroup className={MENU_GROUP_CLASS}>
          <DropdownMenuItem
            className={MENU_ITEM_CLASS}
            disabled={localProject === undefined && remote !== undefined}
            onClick={() => localProject && remote && select(localProject.id)}
          >
            <IconDeviceLaptop className={MENU_ICON_CLASS} />
            {t("chat.contextBar.local")}
            {remote === undefined && <IconCheck className={MENU_CHECK_CLASS} />}
          </DropdownMenuItem>
        </DropdownMenuGroup>
        {connections.map((connection) => (
          <DropdownMenuGroup key={connection.id} className={MENU_GROUP_CLASS}>
            <DropdownMenuLabel
              className={`${MENU_LABEL_CLASS} flex items-center gap-1.5`}
            >
              <IconServer className="size-3.5" />
              {connection.name}
              <span className="ml-auto inline-flex items-center gap-1 text-[11px]">
                <span
                  className={`size-1.5 rounded-full ${connectionDot(connection.state)}`}
                />
                {t(`chat.contextBar.ssh.${connection.state}`)}
              </span>
            </DropdownMenuLabel>
            {connection.projects.map((project) => (
              <DropdownMenuItem
                key={project.projectId}
                className={MENU_ITEM_CLASS}
                onClick={() => select(project.projectId)}
              >
                <IconFolder className={MENU_ICON_CLASS} />
                <span className="truncate">{project.path}</span>
                {project.projectId === projectId && (
                  <IconCheck className={MENU_CHECK_CLASS} />
                )}
              </DropdownMenuItem>
            ))}
            <DropdownMenuItem
              className={MENU_ITEM_CLASS}
              onClick={() => setDialog({ kind: "sshProject", connection })}
            >
              <IconPlus className={MENU_ICON_CLASS} />
              {t(
                connection.state === "ready"
                  ? "chat.contextBar.otherDirectory"
                  : "ssh.reconnectTitle",
              )}
            </DropdownMenuItem>
          </DropdownMenuGroup>
        ))}
        <DropdownMenuGroup className={MENU_GROUP_CLASS}>
          <DropdownMenuItem
            className={MENU_ITEM_CLASS}
            onClick={() => setDialog({ kind: "sshProject" })}
          >
            <IconPlus className={MENU_ICON_CLASS} />
            {t("chat.contextBar.addSsh")}
          </DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Shared trigger styling so the live project tab and the inert tabs stay on one baseline. */
const CONTEXT_TAB_CLASS =
  "group/context-trigger h-6 min-w-0 cursor-pointer gap-1 rounded-md px-1.5 text-xs font-normal text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground data-popup-open:bg-muted/60 data-popup-open:text-foreground focus-visible:ring-2 focus-visible:ring-ring";

/**
 * Metrics shared by the searchable project and worktree menus.
 *
 * The project picker is a Command popup (it needs search) while the environment
 * picker is a plain menu, and the two primitives ship different padding, radius,
 * and hover colours. These constants are what keep them looking like one family;
 * any tab added later should style itself from here rather than from the
 * primitive's defaults.
 */
const SEARCH_MENU_WIDTH_CLASS = "w-52";
/** Command nests a group inside its root, so plain menus need the same second inset. */
const MENU_GROUP_CLASS = "p-1 **:[[cmdk-group-heading]]:font-normal";
/**
 * `text-foreground` is deliberate: menu popups default to `--popover-foreground`,
 * which is a shade darker than the `--foreground` that CommandGroup sets, so
 * without it the two menus render their labels at different weights.
 */
const MENU_ITEM_CLASS =
  "gap-1.5 rounded-sm px-2 py-1.5 text-xs text-foreground focus:bg-muted focus:text-foreground";
const MENU_LABEL_CLASS =
  "px-2 py-1.5 text-xs font-normal text-muted-foreground";
/** Leading icons stay muted so the label carries the row; only the trailing check is full strength. */
const MENU_ICON_CLASS = "size-3.5 text-muted-foreground";
/** Command's built-in trailing check renders at size-4; hand-rolled ones must match. */
const MENU_CHECK_CLASS = "ml-auto size-4";

/** Selects the project a new task belongs to, or creates one through the shared workspace dialog. */
function ProjectTab() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: projects = [] } = useProjects();
  const selectedProjectId = useWorkspaceSelectionStore(
    (s) => s.selection.projectId,
  );
  const setDialog = useUiStore((s) => s.setDialog);

  const selectedProject = projects.find(
    (project) => project.id === selectedProjectId,
  );

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className={CONTEXT_TAB_CLASS}
            aria-label={t("chat.contextBar.selectProject")}
          />
        }
      >
        <IconFolder className="size-3.5" />
        <span className="min-w-0 max-w-28 truncate sm:max-w-40">
          {selectedProject?.name ?? t("chat.contextBar.noProject")}
        </span>
        <IconChevronDown
          className="size-3 opacity-50 transition-transform group-data-popup-open/context-trigger:rotate-180"
          aria-hidden="true"
        />
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        className={`${SEARCH_MENU_WIDTH_CLASS} p-0`}
      >
        <Command>
          <CommandInput
            placeholder={t("chat.contextBar.searchProjects")}
            className="text-xs"
          />
          <CommandList>
            <CommandEmpty className="py-4 text-xs">
              {t("chat.contextBar.noProjectsFound")}
            </CommandEmpty>
            <CommandGroup className={MENU_GROUP_CLASS}>
              {projects.map((project) => (
                // `data-checked` drives CommandItem's own trailing check. Rendering a
                // second `ml-auto` icon here instead would fight that built-in one and
                // pull both off the right edge.
                <CommandItem
                  key={project.id}
                  value={project.name}
                  data-checked={project.id === selectedProjectId}
                  className={MENU_ITEM_CLASS}
                  onSelect={() => {
                    startSessionDraft({
                      projectId: project.id,
                      taskId: null,
                    });
                    setOpen(false);
                  }}
                >
                  <IconFolder className={MENU_ICON_CLASS} />
                  <span className="truncate">{project.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
            <CommandSeparator />
            <CommandGroup className={MENU_GROUP_CLASS}>
              {/* Reuses the sidebar's project form verbatim; its mutation selects the
                  new project, which is what feeds the label back into this tab. */}
              <CommandItem
                value={t("sidebar.newProject")}
                className={MENU_ITEM_CLASS}
                onSelect={() => {
                  setOpen(false);
                  setDialog({ kind: "project" });
                }}
              >
                <IconPlus className={MENU_ICON_CLASS} />
                {t("sidebar.newProject")}
                {/* CommandShortcut both right-aligns the chevron and suppresses the
                    built-in check, so this row lines up with the project rows above. */}
                <CommandShortcut>
                  <IconChevronRight className="size-3.5" />
                </CommandShortcut>
              </CommandItem>
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

/**
 * Selects which worktree a session runs in, or creates a new one.
 *
 * Tasks stand in for branches here: the backend owns the worktree and its branch
 * name and does not expose either through the frontend contract, so the task
 * title is the only handle the UI has. The secondary line shows task status for
 * the same reason — working-tree dirtiness is not something we can ask for yet.
 */
function BranchTab() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: tasks = [] } = useTasks();
  const selection = useWorkspaceSelectionStore((s) => s.selection);
  const setDialog = useUiStore((s) => s.setDialog);

  const projectId = selection.projectId;
  // A new worktree branches from the project's main workspace, which is what this resolves; a
  // main folder that is not a Git repository (for example its `.git` was removed) cannot offer
  // one.
  const offersNewWorktree =
    useWorkspaceGitAvailability({ projectId }) !== "notRepository";
  const projectTasks = tasks.filter((task) => task.projectId === projectId);
  const selectedTask = tasks.find((task) => task.id === selection.taskId);

  // Direct chat is the default project context, so repeating it between the
  // project and environment adds no information. Worktrees still show their
  // branch control because that context is meaningful and switchable.
  if (selectedTask === undefined) {
    return null;
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className={CONTEXT_TAB_CLASS}
            aria-label={t("chat.contextBar.selectBranch")}
          />
        }
      >
        <IconGitBranch className="size-3.5" />
        <span className="min-w-0 max-w-28 truncate sm:max-w-40">
          {selectedTask.title}
        </span>
        <IconChevronDown
          className="size-3 opacity-50 transition-transform group-data-popup-open/context-trigger:rotate-180"
          aria-hidden="true"
        />
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        className={`${SEARCH_MENU_WIDTH_CLASS} p-0`}
      >
        <Command>
          <CommandInput
            placeholder={t("chat.contextBar.searchBranches")}
            className="text-xs"
          />
          <CommandList>
            <CommandEmpty className="py-4 text-xs">
              {t("chat.contextBar.noBranchesFound")}
            </CommandEmpty>
            <CommandGroup
              heading={t("chat.contextBar.branches")}
              className={MENU_GROUP_CLASS}
            >
              {projectTasks.map((task) => (
                <CommandItem
                  key={task.id}
                  value={task.title}
                  data-checked={task.id === selection.taskId}
                  className={MENU_ITEM_CLASS}
                  onSelect={() => {
                    startSessionDraft({
                      projectId: task.projectId,
                      taskId: task.id,
                    });
                    setOpen(false);
                  }}
                >
                  <IconGitBranch className={MENU_ICON_CLASS} />
                  <span className="min-w-0 flex-1 truncate">{task.title}</span>
                </CommandItem>
              ))}
            </CommandGroup>
            {offersNewWorktree && (
              <>
                <CommandSeparator />
                <CommandGroup className={MENU_GROUP_CLASS}>
                  {/* Same ui-store dialog the sidebar's "new worktree" action opens, so
                      both paths share one form and one create mutation. */}
                  <CommandItem
                    value={t("chat.contextBar.createBranch")}
                    className={MENU_ITEM_CLASS}
                    disabled={projectId === null}
                    onSelect={() => {
                      if (projectId === null) return;
                      setOpen(false);
                      setDialog({ kind: "task", projectId });
                    }}
                  >
                    <IconPlus className={MENU_ICON_CLASS} />
                    {t("chat.contextBar.createBranch")}
                  </CommandItem>
                </CommandGroup>
              </>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
