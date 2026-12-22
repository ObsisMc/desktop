//! Prototype (circus#2246): projects on an SSH server while the agent stays on this computer.
//!
//! The remote module itself lives in `ora-remote-host`; this file maps Ora workspaces and sessions
//! onto it. The service is process-global on purpose: it keeps the prototype to a handful of hook
//! points instead of threading a dependency through every runtime constructor.

mod cards;

use crate::BackendError;
use crate::error::ErrorClassification;
use agent_client_protocol_schema::v1::{HttpHeader, McpServer, McpServerHttp};
use ora_application::ProjectRepository;
use ora_contracts::{
    CreateProjectResponse, CreateSshProjectRequest, DisconnectSshRequest, DisconnectSshResponse,
    EmptyErrorParams, ListSshConnectionsRequest, ListSshConnectionsResponse,
    ListSshDirectoryRequest, ListSshDirectoryResponse, PublicError, SshAuthKind, SshConnection,
    SshProject, SshStep, SshStepStatus, TestSshConnectionRequest, TestSshConnectionResponse,
};
use ora_db::{RepositoryPool, SqliteProjectRepository, SqliteWorkspaceRepository};
use ora_domain::{AuditFields, Project, ProjectId, SessionId, WorkspaceId, WorkspaceLocation};
use ora_remote_host::conn::ConnEnv;
use ora_remote_host::{Auth, ConnState, Host, HostConfig, Secret, ServerSpec, Step};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub(crate) use cards::enrich_update;

static SERVICE: OnceLock<Arc<RemoteApi>> = OnceLock::new();

/// SSH connections, the projects on them, and the per-session tool endpoints.
pub struct RemoteApi {
    runtime: tokio::runtime::Runtime,
    host: Arc<Host>,
    pool: RepositoryPool,
    directory: PathBuf,
    /// Connections the user saved by creating a project. Never contains secrets.
    saved: Mutex<BTreeMap<String, ServerSpec>>,
    /// Connections being tested in the dialog.
    drafts: Mutex<BTreeMap<String, ServerSpec>>,
    cards: cards::Cards,
}

/// Finds the password responder and the server-side helpers: next to an installed app, else in the
/// checkout that built this binary (`prototype/ssh-remote/scripts/build.ts` puts them there).
fn tools_directory() -> PathBuf {
    let installed = std::env::current_exe().ok().and_then(|exe| {
        let directory = exe.parent()?.join("ssh-remote");
        directory.is_dir().then_some(directory)
    });
    installed.unwrap_or_else(|| {
        PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../prototype/ssh-remote/dist"
        ))
    })
}

/// The workspace's server and directory, or `None` for a local workspace.
struct Target {
    spec: ServerSpec,
    path: String,
}

impl RemoteApi {
    /// Starts the loopback tool service on its own runtime.
    pub(crate) fn open(pool: RepositoryPool, app_data: &Path) -> std::io::Result<Arc<Self>> {
        let directory = app_data.join("remote");
        let tools = tools_directory();
        let helper = |arch: &str| {
            let path = tools.join(format!("ora-remote-helper-{arch}"));
            (arch.to_owned(), path)
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ora-remote")
            .enable_all()
            .build()?;
        let host = runtime.block_on(Host::start(HostConfig {
            env: ConnEnv {
                data_dir: directory.clone(),
                askpass: tools.join(format!("ora-askpass{}", std::env::consts::EXE_SUFFIX)),
                helpers: ["aarch64", "x86_64"].map(helper).into_iter().collect(),
                ssh_program: "ssh".into(),
                ssh_config: std::env::var_os("ORA_SSH_CONFIG").map(Into::into),
            },
            call_budget: Duration::from_secs(45),
        }))?;
        let saved = std::fs::read(directory.join("servers.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        let api = Arc::new(Self {
            runtime,
            host,
            pool,
            directory,
            saved: Mutex::new(saved),
            drafts: Mutex::default(),
            cards: cards::Cards::default(),
        });
        let _ = SERVICE.set(api.clone());
        Ok(api)
    }

    fn spec(&self, id: &str) -> Option<ServerSpec> {
        let saved = self.saved.lock().unwrap().get(id).cloned();
        saved.or_else(|| self.drafts.lock().unwrap().get(id).cloned())
    }

    fn target(&self, workspace_id: &WorkspaceId) -> Option<Target> {
        let workspace = SqliteWorkspaceRepository::new(self.pool.clone())
            .find_workspace(workspace_id)
            .ok()??;
        let WorkspaceLocation::Ssh {
            connection_ref,
            path,
        } = workspace.location
        else {
            return None;
        };
        Some(Target {
            spec: self.spec(&connection_ref)?,
            path,
        })
    }

    /// Runs one read-only request on a connected server.
    async fn query(&self, id: &str, method: &'static str, params: Value) -> Result<Value, String> {
        let Some(ConnState::Ready(live)) = self.host.state(id) else {
            return Err("尚未连接服务器".into());
        };
        live.call(method, params, Duration::from_secs(15))
            .await
            .map_err(|error| match error {
                ora_remote_host::conn::CallError::Rpc(error) => error.message,
                other => format!("{other:?}"),
            })
    }

    /// Logs in, installs the helper, and reports every step. The connection stays open for use.
    pub async fn test(
        &self,
        request: TestSshConnectionRequest,
    ) -> Result<TestSshConnectionResponse, BackendError> {
        let id = request
            .connection_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_owned());
        let spec = ServerSpec {
            id: id.clone(),
            name: request.host.clone(),
            host: request.host,
            port: request.port,
            user: request.user,
            auth: match request.auth {
                SshAuthKind::Password => Auth::Password,
                SshAuthKind::Key => Auth::Key {
                    path: request
                        .key_path
                        .filter(|path| !path.is_empty())
                        .map(Into::into),
                },
            },
        };
        let spec = match self.saved.lock().unwrap().get(&id) {
            Some(saved) => ServerSpec {
                name: saved.name.clone(),
                ..spec
            },
            None => spec,
        };
        self.drafts.lock().unwrap().insert(id.clone(), spec.clone());
        let host = self.host.clone();
        let secret = request.password.map(Secret::new);
        let trust = request.trusted_fingerprint;
        // Connections belong to the remote runtime, not to the IPC call that opened them.
        let outcome = self
            .runtime
            .spawn(async move { host.connect(&spec, secret, trust).await })
            .await
            .map_err(|error| BackendError::internal("ssh connection task failed", error))?;
        let steps = [
            Step::Reach,
            Step::HostKey,
            Step::Login,
            Step::System,
            Step::Install,
        ];
        let name = |step: Step| {
            serde_json::to_value(step)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        };
        Ok(match outcome {
            Ok(live) => {
                let detail = |step| match step {
                    Step::System => Some(format!(
                        "{} · {}",
                        live.env["os"].as_str().unwrap_or("Linux"),
                        live.env["arch"].as_str().unwrap_or("?")
                    )),
                    _ => None,
                };
                // The server's own hostname reads better than an address in the chat.
                if let Some(name) = live.env["hostname"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    && let Some(draft) = self.drafts.lock().unwrap().get_mut(&id)
                {
                    draft.name = name.into();
                }
                TestSshConnectionResponse {
                    connection_id: id,
                    ready: true,
                    steps: steps
                        .map(|step| SshStep {
                            step: name(step),
                            status: SshStepStatus::Ok,
                            detail: detail(step),
                        })
                        .into(),
                    fingerprint: None,
                    home: live.env["home"].as_str().map(Into::into),
                }
            }
            Err(error) => {
                let failed = steps
                    .iter()
                    .position(|step| *step == error.step)
                    .unwrap_or(0);
                TestSshConnectionResponse {
                    connection_id: id,
                    ready: false,
                    steps: steps
                        .iter()
                        .enumerate()
                        .map(|(index, step)| SshStep {
                            step: name(*step),
                            status: match index.cmp(&failed) {
                                std::cmp::Ordering::Less => SshStepStatus::Ok,
                                std::cmp::Ordering::Greater => SshStepStatus::Skipped,
                                std::cmp::Ordering::Equal if error.fingerprint.is_some() => {
                                    SshStepStatus::Confirm
                                }
                                std::cmp::Ordering::Equal => SshStepStatus::Failed,
                            },
                            detail: (index == failed).then(|| error.message.clone()),
                        })
                        .collect(),
                    fingerprint: error.fingerprint,
                    home: None,
                }
            }
        })
    }

    /// Lists one remote directory; problems are data so the dialog can show them inline.
    pub async fn list_directory(
        &self,
        request: ListSshDirectoryRequest,
    ) -> Result<ListSshDirectoryResponse, BackendError> {
        let mut response = ListSshDirectoryResponse {
            path: request.path.clone(),
            folders: vec![],
            files: vec![],
            writable: false,
            error: None,
        };
        let params = json!({ "path": request.path });
        let listed = self.query(&request.connection_id, "fs/list", params.clone());
        match (
            listed.await,
            self.query(&request.connection_id, "fs/stat", params).await,
        ) {
            (Ok(listed), Ok(stat)) => {
                for entry in listed["entries"].as_array().into_iter().flatten() {
                    let name = entry["name"].as_str().unwrap_or_default().to_owned();
                    if entry["dir"] == true {
                        response.folders.push(name);
                    } else {
                        response.files.push(name);
                    }
                }
                response.writable = stat["writable"] == true;
            }
            (Err(error), _) | (_, Err(error)) => response.error = Some(error),
        }
        Ok(response)
    }

    /// Saves the tested connection and creates a project on it.
    pub async fn create_project(
        &self,
        request: CreateSshProjectRequest,
    ) -> Result<CreateProjectResponse, BackendError> {
        let invalid = |context: &str| {
            BackendError::new(
                ErrorClassification::InvalidRequest,
                PublicError::ProjectWorkspaceNotDirectory(EmptyErrorParams {}),
                context,
            )
        };
        let params = json!({ "path": request.path });
        let stat = self.query(&request.connection_id, "fs/stat", params).await;
        let stat = stat.map_err(|error| invalid(&error))?;
        if stat["dir"] != true {
            return Err(invalid("remote path is not a directory"));
        }
        let path = stat["path"].as_str().unwrap_or(&request.path).to_owned();
        let draft = self.drafts.lock().unwrap().remove(&request.connection_id);
        if let Some(spec) = draft {
            let mut saved = self.saved.lock().unwrap();
            saved.insert(request.connection_id.clone(), spec);
            let raw = serde_json::to_vec_pretty(&*saved)
                .map_err(|error| BackendError::internal("cannot encode ssh servers", error))?;
            std::fs::write(self.directory.join("servers.json"), raw)
                .map_err(|error| BackendError::internal("cannot save ssh servers", error))?;
        }
        let now = i64::try_from(
            std::time::SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(0);
        let project = SqliteProjectRepository::new(self.pool.clone())
            .create_project(
                Project::new(
                    ProjectId::new(uuid::Uuid::new_v4().to_string()),
                    request.name,
                    AuditFields::new(now, now, /*is_deleted*/ false),
                ),
                WorkspaceLocation::Ssh {
                    connection_ref: request.connection_id,
                    path,
                },
            )
            .map_err(|error| BackendError::internal("cannot create ssh project", error))?;
        Ok(CreateProjectResponse {
            project: ora_contracts::Project {
                id: project.id.to_string(),
                name: project.name,
            },
        })
    }

    /// Lists saved connections with live state and the projects on each.
    pub async fn list(
        &self,
        _request: ListSshConnectionsRequest,
    ) -> Result<ListSshConnectionsResponse, BackendError> {
        let workspaces = SqliteWorkspaceRepository::new(self.pool.clone())
            .list_all_workspaces()
            .map_err(|error| BackendError::internal("cannot list workspaces", error))?;
        let saved: Vec<ServerSpec> = self.saved.lock().unwrap().values().cloned().collect();
        let connections = saved.into_iter().map(|spec| {
            let projects = workspaces
                .iter()
                .filter_map(|workspace| match &workspace.location {
                    WorkspaceLocation::Ssh {
                        connection_ref,
                        path,
                    } if *connection_ref == spec.id => Some(SshProject {
                        project_id: workspace.project_id.to_string(),
                        path: path.clone(),
                    }),
                    _ => None,
                });
            SshConnection {
                projects: projects.collect(),
                state: self
                    .host
                    .state(&spec.id)
                    .map_or("disconnected", |s| s.label())
                    .into(),
                auth: match spec.auth {
                    Auth::Password => SshAuthKind::Password,
                    Auth::Key { .. } => SshAuthKind::Key,
                },
                key_path: match &spec.auth {
                    Auth::Key { path: Some(path) } => Some(path.to_string_lossy().into_owned()),
                    _ => None,
                },
                id: spec.id,
                name: spec.name,
                host: spec.host,
                port: spec.port,
                user: spec.user,
            }
        });
        Ok(ListSshConnectionsResponse {
            connections: connections.collect(),
        })
    }

    /// Closes a connection; commands already running on the server keep running.
    pub async fn disconnect(
        &self,
        request: DisconnectSshRequest,
    ) -> Result<DisconnectSshResponse, BackendError> {
        if let Some(spec) = self.spec(&request.connection_id) {
            let host = self.host.clone();
            let _ = self
                .runtime
                .spawn(async move { host.connection(&spec).disconnect() })
                .await;
        }
        self.drafts.lock().unwrap().remove(&request.connection_id);
        Ok(DisconnectSshResponse {})
    }
}

/// The dedicated empty directory an agent runs in for a remote workspace.
pub(crate) fn local_cwd(workspace_id: &WorkspaceId) -> Option<PathBuf> {
    let service = SERVICE.get()?;
    service.target(workspace_id)?;
    let cwd = service.directory.join("cwd").join(workspace_id.to_string());
    std::fs::create_dir_all(&cwd).ok()?;
    Some(cwd)
}

/// Mints this session's tool endpoint. The token selects the session, the session the server.
pub(crate) fn session_server(
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
) -> Option<McpServer> {
    let service = SERVICE.get()?;
    let target = service.target(workspace_id)?;
    let _runtime = service.runtime.enter();
    let endpoint = service
        .host
        .open_session(&session_id.to_string(), &target.spec, &target.path);
    // After a restart the connection is cold; key logins need nobody, so start now.
    if matches!(target.spec.auth, Auth::Key { .. }) {
        let host = service.host.clone();
        service.runtime.spawn(async move {
            let _ = host
                .connect(&target.spec, /*secret*/ None, /*trust*/ None)
                .await;
        });
    }
    Some(McpServer::Http(
        McpServerHttp::new("ora-remote", endpoint.url).headers(vec![HttpHeader::new(
            "Authorization",
            format!("Bearer {}", endpoint.token),
        )]),
    ))
}

/// Tells the agent where the project is, with the server's own instructions.
pub(crate) fn preamble(workspace_id: &WorkspaceId) -> Option<String> {
    let service = SERVICE.get()?;
    let target = service.target(workspace_id)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let (id, root) = (target.spec.id.clone(), target.path.clone());
    service.runtime.spawn(async move {
        let service = SERVICE.get().expect("service is set");
        let mut notes: Vec<(String, String)> = Vec::new();
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let params = json!({ "path": format!("{root}/{name}"), "offset": 1, "limit": 2000, "max_bytes": 32 * 1024 });
            if let Ok(read) = service.query(&id, "fs/read", params).await
                && let Some(text) = read["text"].as_str()
                && !notes.iter().any(|(_, seen)| seen == text)
            {
                notes.push((name.into(), text.into()));
            }
        }
        let _ = tx.send(notes);
    });
    // Bounded: a slow server must not hold the user's message back.
    let notes = rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
    let (server, path) = (&target.spec.name, &target.path);
    // Agents that expose MCP tools through a search step leave the model to guess names, and telling
    // it to look them up made it guess a listing tool instead. The names come from the definitions.
    let tools = ora_remote_host::tool_names().join("、");
    let mut text = format!(
        "<remote_workspace>\n本会话的项目在 SSH 服务器 {server} 的 {path}，不在本机。读写项目文件、搜索和执行命令都用 MCP 服务器 ora-remote 提供的工具；内置工具只操作本机，本机当前目录是空的。ora-remote 的工具名必须与下面完全一致：{tools}。服务器不能访问外网。\n"
    );
    for (name, content) in notes {
        text += &format!("\n服务器上的 {name}：\n{content}\n");
    }
    text += "</remote_workspace>";
    Some(text)
}
