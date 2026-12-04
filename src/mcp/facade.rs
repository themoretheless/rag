//! `RagServer` core: shared state, application-service adapters and the
//! `ServerHandler` dispatch (surface + role checks, audit, telemetry).
//!
//! Tool methods live in the sibling domain modules, one `#[tool_router]`
//! each; `server.rs` composes them into the public router.

use crate::mcp::error::mcp_error;
use crate::models::OpsLogEntry;
use crate::source_sync::{
    SourceSyncCommand, SourceSyncControl, SourceSyncOutcome, sync_sources_nonblocking,
};
use std::path::PathBuf;
use std::sync::Arc;

use rmcp::handler::server::tool::{ToolCallContext, ToolRouter};
use rmcp::model::{
    AnnotateAble, CallToolRequestParams, CallToolResult, Content, GetPromptRequestParams,
    GetPromptResult, Implementation, ListPromptsResult, ListResourcesResult, ListToolsResult,
    PaginatedRequestParams, Prompt, PromptArgument, PromptMessage, PromptMessageRole, RawResource,
    ReadResourceRequestParams, ReadResourceResult, ResourceContents, ServerCapabilities,
    ServerInfo,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde::Serialize;

use super::surface::{self, INDEX_FIRST_PLAYBOOK, SPINE_TOOLS_BLURB, ToolSurface};

use super::tools::{CollectionEntryParams, SyncSourcesParams, UpdateDocumentMetaParams};
use crate::config::Config;
use crate::db::Store;
use crate::db::store::CorpusMutationGuard;
use crate::diagnostics::LlmStatusReport;
use crate::embeddings::EmbeddingProvider;
use crate::error::AppError;
use crate::ingest::{
    IngestCommand, IngestService, ReembedDocumentResult, UpdateDocumentCommand,
    UpdateDocumentResult,
};
use crate::llm::ChatClient;
use crate::models::{CollectionEntry, DocumentMetaUpdate, IngestResult};
use crate::util::non_blank;

/// RAG MCP server holding store, embedder, optional chat client, and config.
#[derive(Clone)]
pub struct RagServer {
    pub(super) store: Arc<Store>,
    pub(super) embedder: Arc<dyn EmbeddingProvider>,
    /// OpenAI-compatible chat client for wiki compile / maintenance (Ollama default).
    pub(super) llm: Option<ChatClient>,
    pub(super) config: Arc<Config>,
    /// Built once per process and shared by every server clone.
    tool_router: Arc<ToolRouter<Self>>,
    /// Transport label recorded in the call log (`stdio` | `http-mcp`).
    transport: &'static str,
    analysis_session: String,
}

/// Keep the exclusive corpus lane owned by detached blocking work.
///
/// Dropping the async waiter detaches `spawn_blocking`; moving the guard into
/// the closure prevents a new writer/search from entering while that work is
/// still using DuckDB. A normal waiter receives the guard back so it can keep
/// the lane through terminal response construction.
pub(super) async fn retain_mutation_guard_while_blocking<T, F>(
    mutation_guard: CorpusMutationGuard,
    work: F,
) -> std::result::Result<(CorpusMutationGuard, T), tokio::task::JoinError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(move || (mutation_guard, work())).await
}

fn ensure_fts_for_finalization(store: &Store, stemmer: &str) -> Result<(), AppError> {
    #[cfg(test)]
    crate::db::fts::test_fault::check("facade", stemmer)?;

    store.maintenance().ensure_fts(stemmer)?;
    Ok(())
}

/// Refresh the lexical index after a committed mutation, on the current
/// (blocking) thread. Returns the recorded failure message, if any.
fn finalize_fts_blocking(store: &Store, stemmer: &str, operation: &'static str) -> Option<String> {
    let refresh_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ensure_fts_for_finalization(store, stemmer)
    }))
    .unwrap_or_else(|_| Err(AppError::fts("corpus FTS finalization panicked")));
    refresh_result.err().map(|error| {
        store
            .corpus_lane()
            .record_fts_finalization_failure(operation, true, &error.to_string())
            .message
    })
}

/// Result of [`RagServer::guarded_mutation`]: the mutation's value, the FTS
/// finalization error (if a refresh ran and failed) and the guard handed back.
pub(super) struct GuardedMutation<T> {
    pub(super) value: T,
    pub(super) fts_error: Option<String>,
    pub(super) guard: CorpusMutationGuard,
}

impl RagServer {
    fn request_role(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<crate::access::AccessRole, McpError> {
        if self.transport != "http-mcp" {
            return Ok(crate::access::AccessRole::Admin);
        }
        context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<crate::access::AccessRole>())
            .copied()
            .ok_or_else(|| {
                McpError::invalid_params(
                    "authenticated HTTP request required",
                    Some(serde_json::json!({"code":"AUTH_REQUIRED"})),
                )
            })
    }

    /// Label the transport this server instance serves (call-log attribution).
    pub fn with_transport(mut self, transport: &'static str) -> Self {
        self.transport = transport;
        self
    }
    /// Start optional incremental source synchronization. Disabled unless
    /// `RAG_AUTO_SYNC_ROOTS` contains one or more `;`-separated directories.
    pub fn spawn_auto_sync(self, tasks: &crate::background::BackgroundTasks) {
        let roots = self.config.auto_sync_roots.clone();
        if roots.is_empty() {
            return;
        }
        let interval = self.config.auto_sync_interval_secs;
        let interval_duration = std::time::Duration::from_secs(interval);
        crate::ops::configure_autosync(interval_duration);
        let loop_tasks = tasks.clone();
        tasks.spawn("auto-sync", async move {
            loop {
                crate::ops::mark_autosync_running();
                let mut cycle_error = None;
                for path in &roots {
                    // Stop between roots on shutdown; the control below also
                    // lets a sync in progress stop at its next file boundary.
                    if loop_tasks.is_cancelled() {
                        break;
                    }
                    let params = SyncSourcesParams {
                        path: path.clone(),
                        remove_deleted: Some(false),
                        wing: None,
                        room: None,
                        max_file_bytes: None,
                    };
                    let control = SourceSyncControl::new(loop_tasks.token(), |_| {});
                    match self.sync_sources_with_control(params, control).await {
                        Ok(result) if tool_result_succeeded(&result) => {
                            tracing::info!(path, "automatic source sync completed")
                        }
                        Ok(_) => {
                            let error = "automatic source sync completed with errors".to_string();
                            cycle_error = Some(error.clone());
                            tracing::error!(path, error, "automatic source sync failed")
                        }
                        Err(error) => {
                            cycle_error = Some(error.to_string());
                            tracing::error!(path, error = %error, "automatic source sync failed")
                        }
                    }
                }
                if loop_tasks.is_cancelled() {
                    break;
                }
                if let Some(error) = cycle_error {
                    crate::ops::mark_autosync_error(&error, interval_duration);
                } else {
                    crate::ops::mark_autosync_success(interval_duration);
                }
                if !loop_tasks.pause(interval_duration).await {
                    break;
                }
            }
        });
    }

    pub(super) fn collection_entries(params: Vec<CollectionEntryParams>) -> Vec<CollectionEntry> {
        params
            .into_iter()
            .enumerate()
            .map(|(position, entry)| CollectionEntry {
                document_id: entry.document_id.trim().to_string(),
                position: position as i32,
                parent_document_id: non_blank(entry.parent_document_id),
                depends_on: entry
                    .depends_on
                    .into_iter()
                    .map(|id| id.trim().to_string())
                    .collect(),
            })
            .collect()
    }

    /// Build a server over an already-initialized [`crate::context::AppContext`].
    pub fn from_context(context: crate::context::AppContext) -> Self {
        let server = Self {
            analysis_session: uuid::Uuid::new_v4().to_string(),
            store: context.store,
            embedder: context.embedder,
            llm: context.llm,
            config: context.config,
            tool_router: Self::shared_tool_router(),
            transport: "stdio",
        };
        let advertised_tool_count = match server.config.tool_surface {
            ToolSurface::Spine => crate::mcp::surface::spine_tool_names().len(),
            ToolSurface::Full => server.tool_router.map.len(),
        };
        tracing::info!(
            tool_surface = server.config.tool_surface.as_str(),
            advertised_tool_count,
            registered_tool_count = server.tool_router.map.len(),
            "MCP tool surface initialized"
        );
        server
    }

    /// Retrieval use cases over this server's store, embedder and config.
    pub(super) fn search_use_case(&self) -> crate::app::SearchUseCase {
        crate::app::SearchUseCase::new(
            self.store.clone(),
            self.embedder.clone(),
            self.config.clone(),
        )
    }

    /// Wiki write use case over this server's store, embedder and config.
    pub(super) fn wiki_use_case(&self) -> crate::app::WikiUseCase {
        crate::app::WikiUseCase::new(
            self.store.clone(),
            self.embedder.clone(),
            self.config.clone(),
        )
    }

    /// Graph read use cases over this server's store.
    pub(super) fn graph_use_case(&self) -> crate::app::GraphUseCase {
        crate::app::GraphUseCase::new(self.store.clone())
    }

    /// Ingest use cases over this server's store, embedder and config.
    pub(super) fn ingest_use_case(&self) -> crate::app::IngestUseCase {
        crate::app::IngestUseCase::new(
            self.store.clone(),
            self.embedder.clone(),
            self.config.clone(),
        )
    }

    /// Admin read use cases over this server's store and config.
    pub(super) fn admin_use_case(&self) -> crate::app::AdminUseCase {
        crate::app::AdminUseCase::new(self.store.clone(), self.config.clone())
    }

    /// Run DuckDB-bound tool work on the blocking pool with a shared store handle.
    ///
    /// Use it for corpus-scale reads and writes (whole-graph views, deletes,
    /// index rebuilds) so a long query never stalls the async executor.
    pub(super) async fn blocking<T, F>(
        &self,
        operation: &'static str,
        work: F,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> Result<T, AppError> + Send + 'static,
    {
        let store = self.store.clone();
        crate::util::run_blocking(operation, move || work(&store)).await
    }

    /// Run a whole tool body that only needs the store on the blocking pool.
    ///
    /// The body gets a shared store handle and builds the tool result there,
    /// so DuckDB and filesystem work never runs on an async worker.
    pub(super) async fn blocking_tool<F>(
        &self,
        operation: &'static str,
        work: F,
    ) -> Result<CallToolResult, McpError>
    where
        F: FnOnce(&Store) -> Result<CallToolResult, McpError> + Send + 'static,
    {
        let store = self.store.clone();
        crate::util::run_blocking(operation, move || Ok(work(&store)))
            .await
            .map_err(mcp_error)?
    }

    /// The wired chat client as the domain LLM seam (None when unavailable).
    pub(super) fn completer(&self) -> Option<&dyn crate::llm::ChatCompleter> {
        self.llm
            .as_ref()
            .map(|client| client as &dyn crate::llm::ChatCompleter)
    }

    /// Borrow the wired chat client, or refuse when missing / disabled.
    pub(super) fn require_llm(&self) -> Result<&ChatClient, AppError> {
        if !self.config.llm_enabled {
            return Err(AppError::llm(
                "LLM is disabled (RAG_LLM_ENABLED=false); enable it for chat tools",
            ));
        }
        self.llm.as_ref().ok_or_else(|| {
            AppError::llm("ChatClient is not configured; check RAG_LLM_BASE_URL and RAG_LLM_MODEL")
        })
    }

    /// Ensure corpus manifest exists; refuse when its full identity differs.
    pub(super) fn require_vec_compatible(&self) -> Result<(), AppError> {
        crate::util::blocking_section(|| {
            self.store
                .embedding_manifest()
                .ensure_embedding_manifest(self.config.as_ref())?;
            self.store
                .embedding_manifest()
                .require_embedding_manifest_match(self.config.as_ref())
        })
    }

    pub(super) fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
        let content = Content::json(value)?;
        Ok(CallToolResult::success(vec![content]))
    }

    /// Ingest text: upsert-by-uri, chunk, embed, store chunks.
    ///
    /// When `command.immutable` is true (raw layer policy): existing uri with the same
    /// content hash is a no-op; different content is refused (`Conflict`).
    pub(super) async fn ingest_pipeline(
        &self,
        command: IngestCommand,
    ) -> Result<IngestResult, AppError> {
        self.ingest_use_case().ingest(command).await
    }

    /// Run a guarded corpus mutation and its FTS refresh in one blocking task.
    ///
    /// The guard moves into the task, so dropping the request future neither
    /// releases the corpus lane early nor splits the mutation from its index
    /// refresh: both steps run (or neither) under one lease. `needs_refresh`
    /// decides from the mutation's value whether the lexical index changed.
    pub(super) async fn guarded_mutation<T, W, R>(
        &self,
        operation: &'static str,
        mutation_guard: CorpusMutationGuard,
        work: W,
        needs_refresh: R,
    ) -> Result<GuardedMutation<T>, AppError>
    where
        T: Send + 'static,
        W: FnOnce(&Store) -> Result<T, AppError> + Send + 'static,
        R: FnOnce(&T) -> bool + Send + 'static,
    {
        let store = self.store.clone();
        let stemmer = self.config.fts_stemmer.clone();
        let (guard, result) = retain_mutation_guard_while_blocking(mutation_guard, move || {
            let value = work(&store)?;
            let fts_error = if needs_refresh(&value) {
                finalize_fts_blocking(&store, &stemmer, operation)
            } else {
                None
            };
            Ok::<_, AppError>((value, fts_error))
        })
        .await
        .map_err(|error| AppError::db(format!("{operation} task failed: {error}")))?;
        let (value, fts_error) = result?;
        Ok(GuardedMutation {
            value,
            fts_error,
            guard,
        })
    }

    /// Probe local chat LLM and report embedding config (no corpus mutation).
    pub(super) async fn llm_status_report(&self) -> Result<LlmStatusReport, AppError> {
        Ok(self.admin_use_case().llm_status(self.llm.as_ref()).await)
    }

    /// Refresh one document only when the live embedding identity already
    /// matches the corpus manifest. Identity migration is corpus-wide.
    pub(super) async fn reembed_document_pipeline(
        &self,
        document_id: &str,
    ) -> Result<ReembedDocumentResult, AppError> {
        IngestService::new(&self.store, &self.embedder, &self.config)
            .reembed_document(document_id)
            .await
    }

    /// Apply document meta update; re-chunk + re-embed only when body text changes.
    pub(super) async fn update_document_via_service(
        &self,
        params: UpdateDocumentMetaParams,
    ) -> Result<UpdateDocumentResult, AppError> {
        IngestService::new(&self.store, &self.embedder, &self.config)
            .update_document(UpdateDocumentCommand {
                document_id: params.document_id,
                update: DocumentMetaUpdate {
                    wing: params.wing,
                    room: params.room,
                    status: params.status,
                    layer: params.layer,
                    kind: params.kind,
                    source_file: params.source_file,
                    title: params.title,
                    metadata_json: params.metadata_json,
                    pinned: params.pinned,
                    boost: params.boost,
                    content: params.content,
                },
            })
            .await
    }
}

impl ServerHandler for RagServer {
    fn get_info(&self) -> ServerInfo {
        let surface = self.config.tool_surface;
        let mut instructions = String::from(
            "rag-mcp: local compounding agent memory (lin). \
             Raw is immutable; client agent compiles wiki; hybrid search is the escape hatch.\n\n",
        );
        instructions.push_str(INDEX_FIRST_PLAYBOOK);
        instructions.push('\n');
        instructions.push_str(&format!(
            "Tool surface: RAG_TOOLS={} ({})\n",
            surface.as_str(),
            match surface {
                ToolSurface::Spine => "default — compile-first spine only",
                ToolSurface::Full => "all tools including MemPalace/maintain",
            }
        ));
        instructions.push_str(SPINE_TOOLS_BLURB);
        if matches!(surface, ToolSurface::Full) {
            instructions.push_str(
                "\nFull surface also includes: add_drawer, check_duplicate, delete_by_source, \
                 list_wings/rooms, get_taxonomy, kg_*, tunnels, diary/wake_up/checkpoint, \
                 maintain_*, graph_expand_search, get_graph, graph_stats, compile_source, \
                 consolidate, analyze_corpus, vacuum_store, reembed_document, llm_status, etc.\n",
            );
        }
        instructions.push_str(
            "\nSafety: ingest_file requires RAG_INGEST_ROOTS; vec/hybrid refuse a mismatched embedding identity. \
             Logs only on stderr. [[wikilinks]] and #tags extract to the object graph.\n",
        );

        ServerInfo::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_instructions(instructions)
        .with_server_info(
            Implementation::new("rag-mcp", env!("CARGO_PKG_VERSION")).with_title("RAG MCP Server"),
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let role = self.request_role(&context)?;
        self.list_resources_for_role(role)
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResult, McpError> {
        let role = self.request_role(&context)?;
        self.read_resource_for_role(role, &request.uri).await
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        let role = self.request_role(&context)?;
        self.list_prompts_for_role(role)
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResult, McpError> {
        let role = self.request_role(&context)?;
        self.get_prompt_for_role(role, &request.name, request.arguments.as_ref())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let role = self.request_role(&context)?;
        let surface = self.config.tool_surface;
        let tools = self
            .tool_router
            .list_all()
            .into_iter()
            .filter(|t| surface::tool_allowed(surface, t.name.as_ref()))
            .filter(|t| role.allows_tool(t.name.as_ref()))
            .collect();
        Ok(ListToolsResult {
            tools,
            next_cursor: None,
            meta: None,
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        let name = request.name.to_string();
        let role = self.request_role(&context)?;
        let agent = context
            .peer
            .peer_info()
            .map(|info| info.client_info.name.clone())
            .unwrap_or_else(|| "unknown".to_string());
        if !self.tool_router.map.contains_key(name.as_str()) {
            record_rejected_tool_call(
                &agent,
                self.transport,
                unknown_tool_audit_action(&name),
                404,
                "unknown tool",
            );
            return Err(McpError::invalid_params("unknown tool", None));
        }
        if !role.allows_tool(&name) {
            return Err(McpError::invalid_params(
                "credential does not permit this tool",
                Some(serde_json::json!({"code":"FORBIDDEN"})),
            ));
        }
        if !surface::tool_allowed(self.config.tool_surface, &name) {
            // `name` is known to the fixed tool router at this point, so keeping
            // it preserves safe operational lineage without copying arguments.
            let audit_action = mcp_audit_action(&name, request.arguments.as_ref());
            record_rejected_tool_call(
                &agent,
                self.transport,
                &audit_action,
                403,
                "tool forbidden by configured surface",
            );
            return Err(McpError::invalid_params(
                format!(
                    "tool '{name}' is not in RAG_TOOLS=spine; set RAG_TOOLS=full to enable advanced tools"
                ),
                None,
            ));
        }
        let audit_action = mcp_audit_action(&name, request.arguments.as_ref());
        // Tool arguments can contain queries, document bodies, paths and project names.
        // Both telemetry surfaces are remotely readable when the gateway is enabled,
        // so record only the tool lineage here.
        let call = crate::telemetry::begin(&agent, self.transport, &name, None);
        let started = std::time::Instant::now();
        let analysis_call = if crate::analysis_tasks::index_tool(&name) {
            // rmcp moves protocol metadata into RequestContext before dispatch.
            let explicit = context.meta.get("rag/task_session").or_else(|| {
                request
                    .meta
                    .as_ref()
                    .and_then(|m| m.get("rag/task_session"))
            });
            if explicit.is_some_and(|v| !v.is_string()) {
                return Err(McpError::invalid_params(
                    "rag/task_session metadata must be a string",
                    None,
                ));
            }
            // HTTP clients share a server instance. Requests without an explicit scope
            // remain unlabelled instead of inheriting another client's active task.
            let anonymous = format!("unattributed-{}", uuid::Uuid::new_v4());
            let default = if self.transport == "http-mcp" {
                anonymous.as_str()
            } else {
                self.analysis_session.as_str()
            };
            let session = explicit
                .and_then(|v| v.as_str())
                .unwrap_or(default)
                .to_string();
            // A store write with fsync: keep it off the async workers.
            let (store, tool) = (self.store.clone(), name.clone());
            Some(
                crate::util::run_blocking("analysis call start", move || {
                    crate::analysis_tasks::AnalysisTasks::new(&store)
                        .analysis_call_start(&session, &tool)
                })
                .await
                .map_err(Self::map_err)?,
            )
        } else {
            None
        };
        let tcc = ToolCallContext::new(self, request, context);
        let result = self.tool_router.call(tcc).await;
        let summary = result
            .as_ref()
            .ok()
            .map(|value| summarize_tool_result(value, analysis_call.is_some()));
        let operation_ok = summary.as_ref().is_some_and(|summary| summary.ok);
        if let Some(seq) = analysis_call {
            let evidence = summary.as_ref().and_then(|summary| summary.evidence);
            let store = self.store.clone();
            let finished = crate::util::run_blocking("analysis call finish", move || {
                crate::analysis_tasks::AnalysisTasks::new(&store).analysis_call_finish(
                    seq,
                    operation_ok,
                    evidence,
                )
            })
            .await;
            if let Err(error) = finished {
                // Preserve the operation outcome; a failed telemetry finish remains visibly unfinished.
                tracing::warn!(error=%error, "analysis call remains unfinished");
            }
        }
        crate::activity::record_mcp_tool(
            &audit_action,
            if operation_ok { 200 } else { 500 },
            started.elapsed().as_secs_f64() * 1000.0,
        );
        match &result {
            Ok(_) => call.finish(
                operation_ok,
                (!operation_ok).then(|| "tool reported failure".to_string()),
                summary.and_then(|summary| summary.hint),
            ),
            // Error strings may echo paths or other user input. The transport-level
            // outcome is sufficient for the bounded operational call log.
            Err(_) => call.finish(false, Some("tool call failed".to_string()), None),
        }
        result
    }
}

impl RagServer {
    fn require_read_role(role: crate::access::AccessRole) -> Result<(), McpError> {
        if !role.satisfies(crate::access::AccessRole::Read) {
            return Err(McpError::invalid_params(
                "credential does not permit reading MCP resources or prompts",
                Some(serde_json::json!({"code": "FORBIDDEN"})),
            ));
        }
        Ok(())
    }

    pub(super) fn list_resources_for_role(
        &self,
        role: crate::access::AccessRole,
    ) -> Result<ListResourcesResult, McpError> {
        Self::require_read_role(role)?;
        let resources = vec![
            RawResource::new("rag://playbook", "Index-first research playbook")
                .with_description("Mandatory index-first cascade and wiki CAS compile loop.")
                .with_mime_type("text/markdown")
                .no_annotation(),
            RawResource::new("rag://status", "Store diagnostics summary")
                .with_description("Live corpus, FTS, vector, and embedding manifest diagnostics.")
                .with_mime_type("application/json")
                .no_annotation(),
            RawResource::new("rag://wiki/index", "Compiled wiki catalog")
                .with_description("Entries from the compiled wiki_index table.")
                .with_mime_type("application/json")
                .no_annotation(),
            RawResource::new("rag://tools", "Permitted MCP tools")
                .with_description("Tools exposed for the current role and RAG_TOOLS surface.")
                .with_mime_type("application/json")
                .no_annotation(),
        ];
        Ok(ListResourcesResult {
            resources,
            next_cursor: None,
            meta: None,
        })
    }

    pub(super) async fn read_resource_for_role(
        &self,
        role: crate::access::AccessRole,
        uri: &str,
    ) -> Result<ReadResourceResult, McpError> {
        Self::require_read_role(role)?;
        match uri {
            "rag://playbook" => Ok(ReadResourceResult::new(vec![
                ResourceContents::text(INDEX_FIRST_PLAYBOOK, uri).with_mime_type("text/markdown"),
            ])),
            "rag://status" => {
                let store = self.store.clone();
                let config = self.config.clone();
                let status = crate::util::run_blocking("resource status", move || {
                    crate::diagnostics::DiagnosticsService::new(&store, &config).status()
                })
                .await
                .map_err(Self::map_err)?;
                let body = serde_json::to_string_pretty(&status)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                Ok(ReadResourceResult::new(vec![
                    ResourceContents::text(body, uri).with_mime_type("application/json"),
                ]))
            }
            "rag://wiki/index" => {
                let store = self.store.clone();
                let entries = crate::util::run_blocking("resource wiki_index", move || {
                    store.wiki_index().list_wiki_index()
                })
                .await
                .map_err(Self::map_err)?;
                let body = serde_json::to_string_pretty(&entries)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                Ok(ReadResourceResult::new(vec![
                    ResourceContents::text(body, uri).with_mime_type("application/json"),
                ]))
            }
            "rag://tools" => {
                let tools: Vec<serde_json::Value> = crate::tool_spec::TOOL_SPECS
                    .iter()
                    .filter(|s| surface::tool_allowed(self.config.tool_surface, s.name))
                    .filter(|s| role.allows_tool(s.name))
                    .map(|s| {
                        serde_json::json!({
                            "name": s.name,
                            "role": format!("{:?}", s.role),
                            "group": s.group,
                            "spine": s.spine,
                            "index_evidence": s.index_evidence,
                        })
                    })
                    .collect();
                let body = serde_json::to_string_pretty(&serde_json::json!({
                    "tool_surface": self.config.tool_surface.as_str(),
                    "count": tools.len(),
                    "tools": tools,
                }))
                .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                Ok(ReadResourceResult::new(vec![
                    ResourceContents::text(body, uri).with_mime_type("application/json"),
                ]))
            }
            _ => Err(McpError::invalid_params(
                format!("unknown resource uri: {uri}"),
                None,
            )),
        }
    }

    pub(super) fn list_prompts_for_role(
        &self,
        role: crate::access::AccessRole,
    ) -> Result<ListPromptsResult, McpError> {
        Self::require_read_role(role)?;
        let arg = |name: &str, description: &str, required: bool| {
            PromptArgument::new(name)
                .with_description(description)
                .with_required(required)
        };
        let prompts = vec![
            Prompt::new(
                "index_first_research",
                Some(
                    "Answer a codebase or knowledge question using the mandatory index-first cascade.",
                ),
                Some(vec![arg(
                    "question",
                    "Question or topic to investigate",
                    true,
                )]),
            ),
            Prompt::new(
                "wiki_cas_update",
                Some(
                    "Safely update a compiled wiki page with optimistic CAS (`if_match_revision`).",
                ),
                Some(vec![
                    arg("slug", "Target wiki page slug", true),
                    arg("goal", "Summary of changes to incorporate", false),
                ]),
            ),
            Prompt::new(
                "code_impact_review",
                Some("Trace callers, callees, and impact radius for a symbol before editing."),
                Some(vec![
                    arg("symbol", "Function, method, or type name", true),
                    arg("path", "Optional file path filter", false),
                ]),
            ),
        ];
        Ok(ListPromptsResult {
            prompts,
            next_cursor: None,
            meta: None,
        })
    }

    pub(super) fn get_prompt_for_role(
        &self,
        role: crate::access::AccessRole,
        name: &str,
        args: Option<&serde_json::Map<String, serde_json::Value>>,
    ) -> Result<GetPromptResult, McpError> {
        Self::require_read_role(role)?;
        let req_str = |key: &str| -> Result<String, McpError> {
            args.and_then(|m| m.get(key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or_else(|| {
                    McpError::invalid_params(format!("missing prompt argument: {key}"), None)
                })
        };
        let opt_str = |key: &str| -> Option<String> {
            args.and_then(|m| m.get(key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        match name {
            "index_first_research" => {
                let question = req_str("question")?;
                let text = format!(
                    "Investigate `{question}` following rag-mcp's index-first order:\n\
                     1. query_with_index(query={question:?})\n\
                     2. search_wiki(query={question:?})\n\
                     3. search(query={question:?}, mode=\"hybrid\") if wiki coverage is insufficient\n\
                     4. get_neighbors / get_backlinks on promising nodes\n\
                     5. get_document / get_source only for 1-2 verified IDs."
                );
                Ok(GetPromptResult::new(vec![PromptMessage::new_text(
                    PromptMessageRole::User,
                    text,
                )])
                .with_description("Index-first research workflow"))
            }
            "wiki_cas_update" => {
                let slug = req_str("slug")?;
                let goal = opt_str("goal").unwrap_or_else(|| "reflect latest source facts".into());
                let text = format!(
                    "Update wiki page `{slug}` ({goal}) without clobbering concurrent edits:\n\
                     1. Call get_wiki_page(slug={slug:?}) to fetch `revision` and `etag`.\n\
                     2. Merge changes concisely and cite document IDs / sources.\n\
                     3. Call update_wiki_page(slug={slug:?}, if_match_revision=<revision>, ...).\n\
                     4. If CONFLICT occurs, re-read, re-merge, and retry; optionally call rebuild_index."
                );
                Ok(GetPromptResult::new(vec![PromptMessage::new_text(
                    PromptMessageRole::User,
                    text,
                )])
                .with_description("Optimistic CAS wiki update workflow"))
            }
            "code_impact_review" => {
                let symbol = req_str("symbol")?;
                let path_hint = opt_str("path")
                    .map(|p| format!(", path={p:?}"))
                    .unwrap_or_default();
                let text = format!(
                    "Review static impact for `{symbol}`:\n\
                     1. symbol(symbol={symbol:?}{path_hint}) to resolve unambiguous IDs\n\
                     2. callers(symbol={symbol:?}{path_hint}) and callees(symbol={symbol:?}{path_hint})\n\
                     3. impact(symbol={symbol:?}{path_hint}, depth=3) and affected_tests when tests exist\n\
                     Note parse_errors or ambiguous targets before trusting completeness."
                );
                Ok(GetPromptResult::new(vec![PromptMessage::new_text(
                    PromptMessageRole::User,
                    text,
                )])
                .with_description("Code intelligence symbol impact review"))
            }
            _ => Err(McpError::invalid_params(
                format!("unknown prompt: {name}"),
                None,
            )),
        }
    }
}

fn record_rejected_tool_call(
    agent: &str,
    transport: &str,
    audit_action: &str,
    status: u16,
    error: &str,
) {
    let call = crate::telemetry::begin(agent, transport, audit_action, None);
    crate::activity::record_mcp_tool(audit_action, status, 0.0);
    call.finish(false, Some(error.to_string()), None);
}

fn unknown_tool_audit_action(_requested_name: &str) -> &'static str {
    "unknown_tool"
}

fn mcp_audit_action(
    name: &str,
    _arguments: Option<&serde_json::Map<String, serde_json::Value>>,
) -> String {
    // `/v1/activity` can be reachable on an explicitly remote-bound gateway.
    // Never copy one MCP client's arguments into a cross-client activity feed.
    name.to_string()
}

/// What `call_tool` derives from a tool result for telemetry: success, the
/// bounded count hint and (for analysis tools) the evidence count.
struct ToolResultSummary {
    ok: bool,
    hint: Option<String>,
    evidence: Option<i64>,
}

fn summarize_tool_result(result: &CallToolResult, analysis: bool) -> ToolResultSummary {
    // The first text content is parsed once and shared by the success check,
    // the count hint and the evidence count (it was parsed up to three times).
    let parsed = result
        .content
        .first()
        .and_then(|content| content.as_text())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text.text).ok());
    // Evidence reads the first *text* content, which differs from the first
    // content only when a non-text item comes first.
    let evidence = if !analysis {
        None
    } else if result
        .content
        .first()
        .is_some_and(|c| c.as_text().is_some())
    {
        parsed
            .as_ref()
            .and_then(crate::analysis_tasks::evidence_count)
    } else {
        result
            .content
            .iter()
            .find_map(|c| c.as_text())
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t.text).ok())
            .and_then(|v| crate::analysis_tasks::evidence_count(&v))
    };
    ToolResultSummary {
        ok: report_succeeded(result, parsed.as_ref()),
        hint: parsed.as_ref().and_then(hint_from_value),
        evidence,
    }
}

/// Aggregate tool reports remain JSON-RPC successes so callers can inspect
/// committed counters, but their explicit failure fields must still drive
/// operational telemetry and activity status.
fn tool_result_succeeded(result: &CallToolResult) -> bool {
    let parsed = result
        .content
        .first()
        .and_then(|content| content.as_text())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text.text).ok());
    report_succeeded(result, parsed.as_ref())
}

/// [`tool_result_succeeded`] over the already parsed first text content.
fn report_succeeded(result: &CallToolResult, parsed: Option<&serde_json::Value>) -> bool {
    if result.is_error.unwrap_or(false) {
        return false;
    }
    let Some(serde_json::Value::Object(report)) = parsed else {
        return true;
    };
    if report.get("success").and_then(serde_json::Value::as_bool) == Some(false) {
        return false;
    }
    if ["errors", "documents_failed"]
        .iter()
        .filter_map(|key| report.get(*key))
        .any(|value| value.as_array().is_some_and(|items| !items.is_empty()))
    {
        return false;
    }
    if [
        "error_count",
        "failed",
        "documents_failed",
        "applied_failed",
    ]
    .iter()
    .filter_map(|key| report.get(*key))
    .any(|value| value.as_u64().is_some_and(|count| count > 0))
    {
        return false;
    }
    if report
        .get("reembed_all")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|reembed| {
            ["documents_failed", "skipped_cap"]
                .iter()
                .filter_map(|key| reembed.get(*key))
                .any(|value| value.as_u64().is_some_and(|count| count > 0))
        })
    {
        return false;
    }
    if report
        .get("rebuild_graph")
        .and_then(serde_json::Value::as_object)
        .and_then(|graph| graph.get("failed"))
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|failed| failed > 0)
    {
        return false;
    }
    true
}

/// Short human hint for the call log, derived from the first JSON content item.
#[cfg(test)]
fn result_hint(result: &CallToolResult) -> Option<String> {
    let text = result.content.first()?.as_text()?.text.as_str();
    hint_from_value(&serde_json::from_str(text).ok()?)
}

/// Bounded count hint from a parsed tool result.
fn hint_from_value(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Array(items) => Some(format!("{} items", items.len())),
        serde_json::Value::Object(map) => ["count", "chunk_count", "hits", "total"]
            .iter()
            .find_map(|key| {
                map.get(*key)
                    .and_then(|v| v.as_u64())
                    .map(|n| format!("{key} {n}"))
            }),
        _ => None,
    }
}

impl RagServer {
    pub(super) fn analysis_scope<'a>(
        &'a self,
        explicit: Option<&'a str>,
    ) -> Result<&'a str, McpError> {
        if self.transport == "http-mcp" && explicit.is_none() {
            return Err(McpError::invalid_params(
                "HTTP analysis task operations require explicit session_id",
                None,
            ));
        }
        Ok(explicit.unwrap_or(&self.analysis_session))
    }
}

impl RagServer {
    pub fn spawn_file_watcher(self, tasks: &crate::background::BackgroundTasks) {
        let watch_config = match crate::watch::config_from(&self.config) {
            Ok(Some(config)) => config,
            Ok(None) => return,
            Err(error) => {
                tracing::error!(error = %error, "invalid RAG_WATCH_* configuration; file watcher disabled");
                return;
            }
        };
        let roots = watch_config.roots.clone();
        let debounce = watch_config.debounce;
        let min_sync_interval = watch_config.min_sync_interval;
        let token = tasks.token();
        if let Err(error) = tasks.spawn_thread("rag-file-watch", move || {
            if let Err(error) = Self::run_file_watcher(
                self.store.clone(),
                self.embedder.clone(),
                Config::clone(&self.config),
                roots,
                debounce,
                min_sync_interval,
                token,
            ) {
                tracing::error!(error = %error, "file watcher stopped");
            }
        }) {
            tracing::error!(error = %error, "failed to spawn file watcher thread");
        }
    }
}

impl RagServer {
    fn run_file_watcher(
        store: Arc<Store>,
        embedder: Arc<dyn EmbeddingProvider>,
        config: Config,
        roots: Vec<PathBuf>,
        debounce: std::time::Duration,
        min_sync_interval: std::time::Duration,
        token: tokio_util::sync::CancellationToken,
    ) -> Result<(), AppError> {
        use crate::watch::{NotifyEventSource, SyncDebouncer};

        let mut source = NotifyEventSource::new(&roots)?;
        let mut debouncer = SyncDebouncer::new(debounce, min_sync_interval)?;
        // A dedicated current-thread runtime: the watch loop itself is
        // blocking, and each debounced sync enters the runtime per flush.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| AppError::db(format!("file watcher runtime failed: {error}")))?;
        let poll = debounce.min(std::time::Duration::from_millis(250));
        tracing::info!(
            roots = ?roots,
            debounce_ms = debounce.as_millis(),
            min_sync_interval_secs = min_sync_interval.as_secs(),
            "file watcher started"
        );
        let stats = crate::watch::run_watch_loop(
            &mut source,
            &roots,
            &mut debouncer,
            |root| {
                let outcome = runtime.block_on(sync_sources_nonblocking(
                    store.clone(),
                    embedder.clone(),
                    config.clone(),
                    SourceSyncCommand::new(root.to_path_buf()),
                    SourceSyncControl::new(token.clone(), |_| {}),
                ));
                match outcome {
                    Ok(outcome) => {
                        let (report, cancelled) = match outcome {
                            SourceSyncOutcome::Completed(report) => (report, false),
                            SourceSyncOutcome::Cancelled(report) => (report, true),
                        };
                        let error_count = report.errors.len();
                        store.ops_log().record(&OpsLogEntry::new("watch_sync", "WATCH", format!(
                                "watcher sync {}: added={} updated={} skipped={} deleted={} errors={} cancelled={cancelled}",
                                root.display(),
                                report.added.len(),
                                report.updated.len(),
                                report.skipped.len(),
                                report.deleted.len(),
                                error_count,
                            ))
.entity(Some(root.display().to_string()), "watch_root")
.payload(serde_json::json!({
                                "root": root.display().to_string(),
                                "added": report.added.len(),
                                "updated": report.updated.len(),
                                "skipped": report.skipped.len(),
                                "deleted": report.deleted.len(),
                                "errors": error_count,
                                "cancelled": cancelled,
                            })
                            .to_string()));
                        if error_count > 0 {
                            tracing::warn!(root = %root.display(), error_count, "watcher sync completed with errors");
                        }
                        Ok(())
                    }
                    Err(error) => {
                        tracing::error!(root = %root.display(), error = %error, "watcher sync failed");
                        Err(error.to_string())
                    }
                }
            },
            || token.is_cancelled(),
            poll,
        );
        tracing::info!(
            events = stats.events,
            sync_runs = stats.sync_runs,
            sync_failures = stats.sync_failures,
            "file watcher loop exited"
        );
        Ok(())
    }
}

impl RagServer {
    pub(super) fn map_err(error: AppError) -> McpError {
        mcp_error(error)
    }
}

#[cfg(test)]
mod audit_tests {
    use super::{
        mcp_audit_action, record_rejected_tool_call, result_hint, summarize_tool_result,
        tool_result_succeeded, unknown_tool_audit_action,
    };
    use rmcp::model::{CallToolResult, Content};

    #[test]
    fn one_parse_summary_matches_the_separate_checks() {
        let results = [
            CallToolResult::success(vec![
                Content::json(serde_json::json!({"hits": [1, 2, 3], "count": 3})).unwrap(),
            ]),
            CallToolResult::success(vec![
                Content::json(serde_json::json!({"success": false, "errors": ["x"]})).unwrap(),
            ]),
            CallToolResult::success(vec![Content::json(serde_json::json!([1, 2])).unwrap()]),
            CallToolResult::success(vec![Content::text("not json")]),
            CallToolResult::error(vec![Content::text("boom")]),
        ];
        for result in &results {
            let summary = summarize_tool_result(result, true);
            assert_eq!(summary.ok, tool_result_succeeded(result));
            assert_eq!(summary.hint, result_hint(result));
            let evidence = result
                .content
                .iter()
                .find_map(|c| c.as_text())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t.text).ok())
                .and_then(|v| crate::analysis_tasks::evidence_count(&v));
            assert_eq!(summary.evidence, evidence);
            assert_eq!(summarize_tool_result(result, false).evidence, None);
        }
    }

    /// Telemetry post-processing cost of one `tools/call` search result
    /// (10 hits of ~800 characters), with and without the analysis evidence
    /// count. See docs/refactor/BASELINE.md, Stage 5 item 4.
    ///
    /// Run: `cargo test --release --lib -- --ignored timing_tool_result_summary --nocapture`
    #[test]
    #[ignore = "timing baseline; run explicitly"]
    fn timing_tool_result_summary() {
        let hits: Vec<serde_json::Value> = (0..10)
            .map(|index| {
                serde_json::json!({
                    "chunk_id": format!("doc-{index}-c0"),
                    "document_id": format!("doc-{index}"),
                    "document_title": format!("Document {index}"),
                    "document_uri": format!("file:///notes/{index}.md"),
                    "chunk_index": 0,
                    "content": "lorem ipsum dolor sit amet ".repeat(30),
                    "score": 0.5,
                    "score_vec": 0.4,
                    "score_lex": 3.2,
                    "explanation": {"reasons": ["uri_match_boost"], "total_ms": 12.5},
                })
            })
            .collect();
        let result = CallToolResult::success(vec![
            Content::json(serde_json::json!({
                "hits": hits,
                "count": 10,
                "query": "lorem",
            }))
            .unwrap(),
        ]);
        const CALLS: u32 = 20_000;
        for analysis in [false, true] {
            let mut samples = Vec::new();
            for _ in 0..5 {
                let started = std::time::Instant::now();
                for _ in 0..CALLS {
                    let summary = summarize_tool_result(std::hint::black_box(&result), analysis);
                    std::hint::black_box((summary.ok, summary.hint, summary.evidence));
                }
                samples.push(started.elapsed().as_nanos() as f64 / f64::from(CALLS));
            }
            samples.sort_by(f64::total_cmp);
            println!(
                "TIMING tool_result_summary analysis={analysis} ns_per_call_median={:.0}",
                samples[2]
            );
        }
    }

    #[test]
    fn audit_action_keeps_lineage_and_omits_content() {
        let arguments = serde_json::json!({
            "path": "/docs/source.pdf",
            "title": "Source article",
            "content": "private body",
            "query": "private search",
            "document_id": "private-document",
            "wing": "secret-project"
        });
        let action = mcp_audit_action("ingest_file", arguments.as_object());
        assert_eq!(action, "ingest_file");
        assert!(!action.contains("/docs/source.pdf"));
        assert!(!action.contains("Source article"));
        assert!(!action.contains("private body"));
        assert!(!action.contains("private search"));
        assert!(!action.contains("private-document"));
        assert!(!action.contains("secret-project"));
    }

    #[test]
    fn known_disabled_tool_records_sanitized_failed_lineage_and_metrics() {
        let _telemetry_guard = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _activity_guard = crate::activity::TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let agent = format!("disabled-tool-test-{}", uuid::Uuid::new_v4());
        let tool = "maintain_compress";
        assert!(!crate::mcp::surface::tool_allowed(
            crate::mcp::ToolSurface::Spine,
            tool
        ));

        record_rejected_tool_call(
            &agent,
            "stdio",
            tool,
            403,
            "tool forbidden by configured surface: private-project",
        );

        let calls = crate::telemetry::recent(1, Some(&agent), Some(tool));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, tool);
        assert_eq!(calls[0].group, "maintain");
        assert!(!calls[0].ok);
        assert_eq!(calls[0].error.as_deref(), Some("request forbidden"));
        assert!(!calls[0].args.contains("private-project"));

        let metric = crate::telemetry::summary()
            .by_tool
            .into_iter()
            .find(|metric| metric.tool == tool)
            .expect("disabled tool included in telemetry metrics");
        assert!(metric.count >= 1);
        assert!(metric.errors >= 1);

        let activity = crate::activity::latest_matching("mcp_tool", tool)
            .expect("disabled tool included in activity feed");
        assert_eq!(activity.status, Some(403));
        assert_eq!(activity.action, tool);
        assert!(!activity.action.contains("private-project"));
    }

    #[test]
    fn unknown_tool_audit_lineage_never_retains_the_requested_name() {
        let requested_name = "private-project-secret-tool";
        let action = unknown_tool_audit_action(requested_name);
        assert_eq!(action, "unknown_tool");
        assert!(!action.contains(requested_name));
    }

    #[test]
    fn result_hint_exposes_only_bounded_counts() {
        let result = CallToolResult::success(vec![
            Content::json(serde_json::json!({
                "count": 7,
                "query": "private search",
                "path": "/private/source.md"
            }))
            .unwrap(),
        ]);
        assert_eq!(result_hint(&result).as_deref(), Some("count 7"));
    }

    #[test]
    fn aggregate_report_failures_are_not_telemetry_successes() {
        let explicit_failure = CallToolResult::success(vec![
            Content::json(serde_json::json!({"success": false, "errors": []})).unwrap(),
        ]);
        assert!(!tool_result_succeeded(&explicit_failure));

        let additive_error = CallToolResult::success(vec![
            Content::json(serde_json::json!({"errors": ["FTS_FINALIZATION_FAILED"]})).unwrap(),
        ]);
        assert!(!tool_result_succeeded(&additive_error));

        let failed_documents = CallToolResult::success(vec![
            Content::json(serde_json::json!({"documents_failed": [{"path": "redacted"}]})).unwrap(),
        ]);
        assert!(!tool_result_succeeded(&failed_documents));

        let nested_partial_reembed = CallToolResult::success(vec![
            Content::json(serde_json::json!({
                "errors": [],
                "reembed_all": {"documents_failed": 1, "skipped_cap": 0}
            }))
            .unwrap(),
        ]);
        assert!(!tool_result_succeeded(&nested_partial_reembed));

        let organize_partial = CallToolResult::success(vec![
            Content::json(serde_json::json!({"applied_ok": 1, "applied_failed": 1})).unwrap(),
        ]);
        assert!(!tool_result_succeeded(&organize_partial));

        let graph_partial = CallToolResult::success(vec![
            Content::json(serde_json::json!({"rebuild_graph": {"failed": 1}})).unwrap(),
        ]);
        assert!(!tool_result_succeeded(&graph_partial));

        let successful = CallToolResult::success(vec![
            Content::json(serde_json::json!({"success": true, "errors": []})).unwrap(),
        ]);
        assert!(tool_result_succeeded(&successful));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod task_scope_tests {
    use super::*;
    use crate::embeddings::MockEmbedder;
    #[test]
    fn task_context_is_unique_per_server_and_explicit_for_shared_http() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::testkit::open_test_store(&dir.path().join("scopes.duckdb")).unwrap();
        let config = Config {
            embedding_dims: 8,
            ..Config::for_tests()
        };
        let one = RagServer::from_context(crate::context::AppContext::new(
            store.clone(),
            Arc::new(MockEmbedder::new(8)),
            config.clone(),
        ));
        let two = RagServer::from_context(crate::context::AppContext::new(
            store,
            Arc::new(MockEmbedder::new(8)),
            config,
        ));
        assert_ne!(
            one.analysis_scope(None).unwrap(),
            two.analysis_scope(None).unwrap()
        );
        assert_eq!(
            one.analysis_scope(None).unwrap(),
            one.clone().analysis_scope(None).unwrap()
        );
        let http = one.with_transport("http-mcp");
        assert!(http.analysis_scope(None).is_err());
        assert_eq!(http.analysis_scope(Some("explicit")).unwrap(), "explicit");
        for name in ["note", "task_set"] {
            assert!(!crate::access::AccessRole::Read.allows_tool(name));
            assert!(crate::access::AccessRole::Write.allows_tool(name));
        }
        for name in ["notes", "task_stats"] {
            assert!(crate::access::AccessRole::Read.allows_tool(name));
        }
    }

    #[tokio::test]
    async fn mcp_resources_and_prompts_enforce_read_role_and_serve_live_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::testkit::open_test_store(&dir.path().join("res.lin")).unwrap();
        let server = RagServer::from_context(crate::context::AppContext::new(
            store,
            Arc::new(MockEmbedder::new(8)),
            Config {
                embedding_dims: 8,
                ..Config::for_tests()
            },
        ));
        let info = server.get_info();
        assert!(info.capabilities.resources.is_some());
        assert!(info.capabilities.prompts.is_some());

        let sync_role = crate::access::AccessRole::Sync;
        assert!(server.list_resources_for_role(sync_role).is_err());
        assert!(
            server
                .read_resource_for_role(sync_role, "rag://playbook")
                .await
                .is_err()
        );
        assert!(server.list_prompts_for_role(sync_role).is_err());
        assert!(
            server
                .get_prompt_for_role(sync_role, "index_first_research", None)
                .is_err()
        );

        let read_role = crate::access::AccessRole::Read;
        let listed_res = server.list_resources_for_role(read_role).unwrap();
        assert_eq!(listed_res.resources.len(), 4);
        for uri in [
            "rag://playbook",
            "rag://status",
            "rag://wiki/index",
            "rag://tools",
        ] {
            let res = server.read_resource_for_role(read_role, uri).await.unwrap();
            assert_eq!(res.contents.len(), 1, "{uri}");
        }
        assert!(
            server
                .read_resource_for_role(read_role, "rag://unknown")
                .await
                .is_err()
        );

        let listed_prompts = server.list_prompts_for_role(read_role).unwrap();
        assert_eq!(listed_prompts.prompts.len(), 3);
        let mut args = serde_json::Map::new();
        args.insert("question".into(), serde_json::json!("how does fts work?"));
        let p = server
            .get_prompt_for_role(read_role, "index_first_research", Some(&args))
            .unwrap();
        assert_eq!(p.messages.len(), 1);
        assert!(
            server
                .get_prompt_for_role(read_role, "index_first_research", None)
                .is_err()
        );
        assert!(
            server
                .get_prompt_for_role(read_role, "nonexistent", None)
                .is_err()
        );
    }
}
