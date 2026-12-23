use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Describes the public project payload shared across adapter responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct Project {
    pub id: String,
    pub name: String,
}

/// Carries the app-facing payload for project creation requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct CreateProjectRequest {
    pub name: String,
    pub main_workspace_path: String,
}

/// Returns the created project after a successful create request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct CreateProjectResponse {
    pub project: Project,
}

/// Identifies which project to fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct GetProjectRequest {
    pub project_id: String,
}

/// Returns one project payload after a successful fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct GetProjectResponse {
    pub project: Project,
}

/// Requests the full visible project list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListProjectsRequest {}

/// Returns the visible project list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListProjectsResponse {
    pub projects: Vec<Project>,
}

/// Identifies which project's local Git branches should be listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListProjectBranchesRequest {
    pub project_id: String,
}

/// Returns local branches that can seed a new worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListProjectBranchesResponse {
    pub branches: Vec<ProjectBranch>,
}

/// Separates the logical branch name, resolvable ref, and label shown to users.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ProjectBranch {
    pub name: String,
    pub ref_name: String,
    pub display_name: String,
}

/// Carries the mutable project name without changing the main workspace location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct UpdateProjectRequest {
    pub project_id: String,
    pub name: String,
}

/// Returns the updated project after a successful update request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct UpdateProjectResponse {
    pub project: Project,
}

/// Identifies which project to delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct DeleteProjectRequest {
    pub project_id: String,
}

/// Returns the deleted project identifier after a successful delete request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct DeleteProjectResponse {
    pub project_id: String,
}

/// How Ora logs in to an SSH server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export_to = "project.ts")]
pub enum SshAuthKind {
    Key,
    Password,
}

/// Outcome of one step of a connection test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export_to = "project.ts")]
pub enum SshStepStatus {
    Ok,
    Failed,
    Confirm,
    Skipped,
}

/// Tests one SSH server for real: logs in, installs the helper, and keeps the connection.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct TestSshConnectionRequest {
    /// Set when testing a saved connection again.
    pub connection_id: Option<String>,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuthKind,
    pub key_path: Option<String>,
    pub password: Option<String>,
    /// Fingerprint the user just confirmed.
    pub trusted_fingerprint: Option<String>,
}

impl std::fmt::Debug for TestSshConnectionRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TestSshConnectionRequest")
            .finish_non_exhaustive()
    }
}

/// One line of a connection test; `step` is reach, host_key, login, system, or install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct SshStep {
    pub step: String,
    pub status: SshStepStatus,
    pub detail: Option<String>,
}

/// Every step of a connection test; `fingerprint` is set when the user must confirm the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct TestSshConnectionResponse {
    pub connection_id: String,
    pub ready: bool,
    pub steps: Vec<SshStep>,
    pub fingerprint: Option<String>,
    pub home: Option<String>,
}

/// Lists one directory on a connected server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListSshDirectoryRequest {
    pub connection_id: String,
    pub path: String,
}

/// Entry names; `error` explains a directory that cannot be listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListSshDirectoryResponse {
    pub path: String,
    pub folders: Vec<String>,
    pub files: Vec<String>,
    pub writable: bool,
    pub error: Option<String>,
}

/// Creates a project whose main workspace is a directory on a connected server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct CreateSshProjectRequest {
    pub connection_id: String,
    pub name: String,
    pub path: String,
}

/// Lists saved SSH connections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListSshConnectionsRequest {}

/// A project living on an SSH server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct SshProject {
    pub project_id: String,
    pub path: String,
}

/// One saved SSH connection with its live state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct SshConnection {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuthKind,
    pub key_path: Option<String>,
    pub state: String,
    pub projects: Vec<SshProject>,
}

/// Every saved SSH connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct ListSshConnectionsResponse {
    pub connections: Vec<SshConnection>,
}

/// Disconnects a server; an unsaved one is forgotten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct DisconnectSshRequest {
    pub connection_id: String,
}

/// Confirms the disconnect request was accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "project.ts")]
pub struct DisconnectSshResponse {}

/// Exports every TypeScript binding declared in this module into the target directory.
pub(crate) fn export(config: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    Project::export(config)?;
    CreateProjectRequest::export(config)?;
    CreateProjectResponse::export(config)?;
    GetProjectRequest::export(config)?;
    GetProjectResponse::export(config)?;
    ListProjectsRequest::export(config)?;
    ListProjectsResponse::export(config)?;
    ListProjectBranchesRequest::export(config)?;
    ListProjectBranchesResponse::export(config)?;
    ProjectBranch::export(config)?;
    UpdateProjectRequest::export(config)?;
    UpdateProjectResponse::export(config)?;
    DeleteProjectRequest::export(config)?;
    DeleteProjectResponse::export(config)?;
    SshAuthKind::export(config)?;
    SshStepStatus::export(config)?;
    TestSshConnectionRequest::export(config)?;
    SshStep::export(config)?;
    TestSshConnectionResponse::export(config)?;
    ListSshDirectoryRequest::export(config)?;
    ListSshDirectoryResponse::export(config)?;
    CreateSshProjectRequest::export(config)?;
    ListSshConnectionsRequest::export(config)?;
    SshProject::export(config)?;
    SshConnection::export(config)?;
    ListSshConnectionsResponse::export(config)?;
    DisconnectSshRequest::export(config)?;
    DisconnectSshResponse::export(config)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        CreateProjectRequest, CreateProjectResponse, DeleteProjectRequest, DeleteProjectResponse,
        GetProjectRequest, GetProjectResponse, ListProjectBranchesRequest,
        ListProjectBranchesResponse, ListProjectsRequest, ListProjectsResponse, Project,
        ProjectBranch, UpdateProjectRequest, UpdateProjectResponse,
    };
    use pretty_assertions::assert_eq;
    use serde::Serialize;
    use serde_json::{Value, json};

    /// Verifies the first project slice serializes to frontend-friendly JSON payloads.
    #[test]
    fn serializes_project_contracts() {
        let project = Project {
            id: "project-1".to_string(),
            name: "Ora".to_string(),
        };
        let create_request = CreateProjectRequest {
            name: "Ora".to_string(),
            main_workspace_path: "/workspace/ora".to_string(),
        };
        let get_request = GetProjectRequest {
            project_id: "project-1".to_string(),
        };
        let list_request = ListProjectsRequest {};
        let list_branches_request = ListProjectBranchesRequest {
            project_id: "project-1".to_string(),
        };
        let update_request = UpdateProjectRequest {
            project_id: "project-1".to_string(),
            name: "Ora Updated".to_string(),
        };
        let delete_request = DeleteProjectRequest {
            project_id: "project-1".to_string(),
        };

        assert_serialized_json(
            &project,
            json!({
                "id": "project-1",
                "name": "Ora",
            }),
        );
        assert_serialized_json(
            &create_request,
            json!({
                "name": "Ora",
                "mainWorkspacePath": "/workspace/ora",
            }),
        );
        assert_serialized_json(
            &CreateProjectResponse {
                project: project.clone(),
            },
            json!({
                "project": {
                    "id": "project-1",
                    "name": "Ora",
                },
            }),
        );
        assert_serialized_json(&get_request, json!({ "projectId": "project-1" }));
        assert_serialized_json(
            &GetProjectResponse {
                project: project.clone(),
            },
            json!({
                "project": {
                    "id": "project-1",
                    "name": "Ora",
                },
            }),
        );
        assert_serialized_json(&list_request, json!({}));
        assert_serialized_json(&list_branches_request, json!({ "projectId": "project-1" }));
        assert_serialized_json(
            &ListProjectBranchesResponse {
                branches: vec![ProjectBranch {
                    name: "main".to_string(),
                    ref_name: "origin/main".to_string(),
                    display_name: "main".to_string(),
                }],
            },
            json!({
                "branches": [{
                    "name": "main",
                    "refName": "origin/main",
                    "displayName": "main",
                }],
            }),
        );
        assert_serialized_json(
            &ListProjectsResponse {
                projects: vec![project.clone()],
            },
            json!({
                "projects": [
                    {
                        "id": "project-1",
                        "name": "Ora",
                    },
                ],
            }),
        );
        assert_serialized_json(
            &update_request,
            json!({
                "projectId": "project-1",
                "name": "Ora Updated",
            }),
        );
        assert_serialized_json(
            &UpdateProjectResponse { project },
            json!({
                "project": {
                    "id": "project-1",
                    "name": "Ora",
                },
            }),
        );
        assert_serialized_json(&delete_request, json!({ "projectId": "project-1" }));
        assert_serialized_json(
            &DeleteProjectResponse {
                project_id: "project-1".to_string(),
            },
            json!({ "projectId": "project-1" }),
        );
    }

    /// Confirms the shared project view remains the single reusable payload across responses.
    #[test]
    fn preserves_shared_project_shape_across_responses() {
        let project = Project {
            id: "project-1".to_string(),
            name: "Ora".to_string(),
        };

        assert_eq!(
            CreateProjectResponse {
                project: project.clone(),
            },
            CreateProjectResponse {
                project: project.clone(),
            }
        );
        assert_eq!(
            GetProjectResponse {
                project: project.clone(),
            },
            GetProjectResponse {
                project: project.clone(),
            }
        );
        assert_eq!(
            ListProjectsResponse {
                projects: vec![project.clone()],
            },
            ListProjectsResponse {
                projects: vec![project.clone()],
            }
        );
        assert_eq!(
            UpdateProjectResponse {
                project: project.clone()
            },
            UpdateProjectResponse { project }
        );
    }

    /// Serializes a contract value and compares it against the expected JSON structure.
    fn assert_serialized_json<T>(value: &T, expected: Value)
    where
        T: Serialize,
    {
        let actual = match serde_json::to_value(value) {
            Ok(actual) => actual,
            Err(error) => panic!("failed to serialize contract value: {error}"),
        };

        assert_eq!(actual, expected);
    }
}
