use crate::{
    config::{Config, Server},
    upstream::{self, Operation},
};
use rmcp::{RoleServer, ServerHandler, model::*, service::RequestContext};
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
};
use tokio::time::Instant;

#[derive(Clone)]
pub(crate) struct Handler {
    pub http: reqwest::Client,
    pub config: Arc<Config>,
    pub server: Server,
    pub deadline: Instant,
    pub rpc_outcome: Option<Arc<OnceLock<&'static str>>>,
}
impl Handler {
    fn record_result(&self, outcome: &'static str) {
        if let Some(result) = &self.rpc_outcome {
            let _ = result.set(outcome);
        }
    }
}
impl ServerHandler for Handler {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(vec![ProtocolVersion::V_2026_07_28])
    }
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
    async fn discover(&self, _: RequestContext<RoleServer>) -> Result<DiscoverResult, ErrorData> {
        let result = DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        );
        self.record_result("complete");
        Ok(result)
    }
    async fn list_tools(
        &self,
        params: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        match upstream::run(
            self.http.clone(),
            self.config.clone(),
            self.server.clone(),
            Operation::List(params),
            ctx,
            self.deadline,
        )
        .await?
        {
            ServerResult::ListToolsResult(result) => {
                self.record_result("complete");
                Ok(result)
            }
            _ => unreachable!(),
        }
    }
    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let headers = ctx
            .extensions
            .get::<axum::http::request::Parts>()
            .map(|parts| parts.headers.clone())
            .unwrap_or_default();
        match upstream::run(
            self.http.clone(),
            self.config.clone(),
            self.server.clone(),
            Operation::Call(params, headers),
            ctx,
            self.deadline,
        )
        .await?
        {
            ServerResult::CallToolResult(result) => {
                self.record_result(if result.is_error == Some(true) {
                    "tool_error"
                } else {
                    "complete"
                });
                Ok(CallToolResponse::Complete(result))
            }
            _ => unreachable!(),
        }
    }
}
