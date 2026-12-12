//! Ultra-thin 3-tool `stdio` MCP server (`delegate`, `verify`, `handoff`)
//! reserved strictly for shell-less GUI hosts (e.g. Claude Desktop Chat).

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, serve_server};
use serde_json::{Value, json};

use bellhop_core::git::GitRunner;
use bellhop_core::global_config::{GlobalConfig, RoleKind, WorkerScope};
use bellhop_core::handoff::generate_handoff;
use bellhop_core::hooks::guard::is_delegated_worker;
use bellhop_core::config::ProjectConfig;
use bellhop_core::providers::{ProviderRequest, collect_worktree_extra_dirs, run_provider};
use bellhop_core::verify::{VerifyOptions, verify_repo};
use bellhop_core::worktree::WorktreeManager;
use bellhop_core::{BellhopError, Result};

/// Maximum bare tool-catalog token budget (4 chars/token conservative estimate).
#[cfg(test)]
pub const MCP_MAX_BARE_TOKENS: usize = 428;

#[derive(Debug, Clone, Default)]
pub struct BellhopMcpServer;

impl ServerHandler for BellhopMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut cfg = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("Bellhop sidecar tools for verification, handoff, and delegation.");
        cfg.server_info = Implementation::new("bellhop-ai", env!("CARGO_PKG_VERSION"));
        cfg
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tool_definitions()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tool_definitions().into_iter().find(|t| t.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, McpError> {
        let args = Value::Object(request.arguments.unwrap_or_default());
        let name = request.name.into_owned();

        let result = tokio::task::spawn_blocking(move || match name.as_str() {
            "verify" => handle_verify(&args),
            "handoff" => handle_handoff(&args),
            "delegate" => handle_delegate(&args),
            _ => Err(ToolDispatchError::UnknownTool(name)),
        })
        .await
        .map_err(|e| McpError::internal_error(format!("worker join error: {e}"), None))?;

        match result {
            Ok(val) => Ok(CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
            )])
            .into()),
            Err(ToolDispatchError::UnknownTool(t)) => {
                Err(McpError::invalid_params(format!("unknown tool '{t}'"), None))
            }
            Err(ToolDispatchError::ToolFailed(msg)) => {
                Ok(CallToolResult::error(vec![ContentBlock::text(msg)]).into())
            }
        }
    }
}

enum ToolDispatchError {
    UnknownTool(String),
    ToolFailed(String),
}

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        Tool::new(
            "verify",
            "Run deterministic Truth Gate checks and tests.",
            schema_obj(json!({
                "type": "object",
                "properties": {
                    "repo": { "type": "string" },
                    "clean": { "type": "boolean" },
                    "ref": { "type": "string" }
                },
                "additionalProperties": false
            })),
        ),
        Tool::new(
            "handoff",
            "Write <=2 KB .bellhop/HANDOFF.md snapshot.",
            schema_obj(json!({
                "type": "object",
                "properties": {
                    "repo": { "type": "string" },
                    "next": { "type": "string" }
                },
                "additionalProperties": false
            })),
        ),
        Tool::new(
            "delegate",
            "Delegate a task to a Bellhop role in an isolated worktree.",
            schema_obj(json!({
                "type": "object",
                "properties": {
                    "role": {
                        "type": "string",
                        "enum": ["lead", "builder", "fast_helper", "blind_reviewer", "rescue"]
                    },
                    "task": { "type": "string" },
                    "repo": { "type": "string" },
                    "scope": {
                        "type": "string",
                        "enum": ["read-only", "worktree-write"]
                    }
                },
                "required": ["role", "task"],
                "additionalProperties": false
            })),
        ),
    ]
}

fn schema_obj(val: Value) -> Arc<JsonObject> {
    let map = val
        .as_object()
        .cloned()
        .expect("MCP tool schema must be a JSON object");
    Arc::new(map)
}

fn resolve_repo_arg(args: &Value) -> std::result::Result<PathBuf, ToolDispatchError> {
    let raw = args
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(".");
    let git = GitRunner::discover(raw)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("Invalid repo '{raw}': {e}")))?;
    Ok(git.repo_root().to_path_buf())
}

fn handle_verify(args: &Value) -> std::result::Result<Value, ToolDispatchError> {
    let repo_root = resolve_repo_arg(args)?;
    let clean = args.get("clean").and_then(Value::as_bool).unwrap_or(false);
    let target_ref = args
        .get("ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let opts = VerifyOptions {
        clean_worktree: clean,
        target_ref,
        ..VerifyOptions::default()
    };
    let report = verify_repo(&repo_root, &opts)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("verify failed: {e}")))?;
    serde_json::to_value(report)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("serialize error: {e}")))
}

fn handle_handoff(args: &Value) -> std::result::Result<Value, ToolDispatchError> {
    let repo_root = resolve_repo_arg(args)?;
    let next = args
        .get("next")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let report = generate_handoff(&repo_root, next, None)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("handoff failed: {e}")))?;
    serde_json::to_value(report)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("serialize error: {e}")))
}

fn handle_delegate(args: &Value) -> std::result::Result<Value, ToolDispatchError> {
    if std::env::var("BELLHOP_DEPTH")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .is_some_and(|d| d >= 1)
    {
        return Err(ToolDispatchError::ToolFailed(
            "Recursion blocked: BELLHOP_DEPTH >= 1 inside delegated worker.".into(),
        ));
    }

    let repo_root = resolve_repo_arg(args)?;
    if is_delegated_worker(&repo_root) {
        return Err(ToolDispatchError::ToolFailed(
            "Recursion blocked: active .bellhop/worker.lock detected in repository.".into(),
        ));
    }

    let role_str = args
        .get("role")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolDispatchError::ToolFailed("Missing required `role`.".into()))?;
    let role = match role_str {
        "lead" => RoleKind::Lead,
        "builder" => RoleKind::Builder,
        "fast_helper" => RoleKind::FastHelper,
        "blind_reviewer" => RoleKind::BlindReviewer,
        "rescue" => RoleKind::Rescue,
        other => {
            return Err(ToolDispatchError::ToolFailed(format!(
                "Unsupported role '{other}'."
            )));
        }
    };

    let task = args
        .get("task")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolDispatchError::ToolFailed("Missing non-empty `task`.".into()))?
        .to_string();

    let scope = match args.get("scope").and_then(Value::as_str).unwrap_or("read-only") {
        "read-only" => WorkerScope::ReadOnly,
        "worktree-write" => WorkerScope::WorktreeWrite,
        other => {
            return Err(ToolDispatchError::ToolFailed(format!(
                "Unsupported scope '{other}'."
            )));
        }
    };

    let (_, loaded) = GlobalConfig::load_or_default(None)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("config error: {e}")))?;
    let candidates = loaded.config.providers_for_role(role);
    let (prov_name, entry) = candidates.first().copied().ok_or_else(|| {
        ToolDispatchError::ToolFailed(format!(
            "No enabled provider configured for role `{role_str}`."
        ))
    })?;

    let mgr = WorktreeManager::discover(&repo_root)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("worktree error: {e}")))?;
    let task_id = format!("mcp-{}", std::process::id());
    let wt = mgr
        .create(&task_id, None)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("worktree create failed: {e}")))?;

    let extra_dirs = if scope == WorkerScope::WorktreeWrite {
        let test_cmd = ProjectConfig::load_from_repo(mgr.repo_root())
            .map(|p| p.config.test_command)
            .unwrap_or_default();
        collect_worktree_extra_dirs(mgr.repo_root(), &wt.path, &test_cmd)
    } else {
        Vec::new()
    };

    let req = ProviderRequest {
        prompt: task,
        scope,
        model_override: None,
        effort_override: None,
        timeout_secs: 600,
        extra_dirs,
    };
    let res = run_provider(prov_name, entry, &req, &wt.path)
        .map_err(|e| ToolDispatchError::ToolFailed(format!("delegate failed: {e}")))?;

    Ok(json!({
        "worktree": wt.path,
        "branch": wt.branch,
        "result": res,
    }))
}

/// Start the 3-tool `stdio` MCP server (`bellhop-ai mcp`).
/// Diagnostics stay strictly on `stderr`; `stdout` is reserved for MCP JSON-RPC.
pub fn cmd_mcp() -> Result<ExitCode> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| BellhopError::Process(format!("Failed to start tokio runtime: {e}")))?;

    rt.block_on(async {
        let service = serve_server(BellhopMcpServer, rmcp::transport::stdio())
            .await
            .map_err(|e| BellhopError::Process(format!("MCP server init failed: {e}")))?;
        service
            .waiting()
            .await
            .map_err(|e| BellhopError::Process(format!("MCP server runtime error: {e}")))?;
        Ok::<(), BellhopError>(())
    })?;

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn exposes_exactly_3_tools_strict_schemas_and_under_428_tokens() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, vec!["verify", "handoff", "delegate"]);

        for tool in &tools {
            let schema = tool.schema_as_json_value();
            assert_eq!(
                schema.get("additionalProperties").and_then(Value::as_bool),
                Some(false),
                "tool {} missing additionalProperties: false",
                tool.name
            );
            let props = schema
                .get("properties")
                .and_then(Value::as_object)
                .expect("properties object");
            for forbidden in ["command", "env", "cwd", "shell"] {
                assert!(
                    !props.contains_key(forbidden),
                    "tool {} must not expose forbidden key '{}'",
                    tool.name,
                    forbidden
                );
            }
        }

        let bare_json = serde_json::to_string(&tools).unwrap();
        let approx_tokens = bare_json.len().div_ceil(4);
        assert!(
            approx_tokens <= MCP_MAX_BARE_TOKENS,
            "bare MCP tool catalog exceeded {MCP_MAX_BARE_TOKENS} tokens (~{approx_tokens} tokens, {} bytes)",
            bare_json.len()
        );
    }

    #[test]
    fn mcp_delegate_blocks_worker_lock_recursion() {
        let dir = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
        std::fs::create_dir_all(dir.path().join(".bellhop")).unwrap();
        std::fs::write(dir.path().join(".bellhop/worker.lock"), "{}").unwrap();

        let err = handle_delegate(&json!({
            "role": "builder",
            "task": "test recursion",
            "repo": dir.path().to_string_lossy()
        }))
        .unwrap_err();

        match err {
            ToolDispatchError::ToolFailed(msg) => assert!(msg.contains("Recursion blocked")),
            ToolDispatchError::UnknownTool(_) => panic!("unexpected UnknownTool"),
        }
    }
}
