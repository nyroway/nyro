use crate::gateway::GatewayRuntime;
use openlynx_kernel::{Candidate, Context, Host};
use openlynx_limit::ConcurrencyLimit;
use openlynx_llm::{Runtime as LlmRuntime, runtime::SharedResources};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Process-owned state shared across every active gateway generation.
pub(crate) struct Application {
    concurrency: ConcurrencyLimit,
    llm: SharedResources,
}
impl Application {
    pub(crate) fn new(concurrency: usize) -> anyhow::Result<Self> {
        Ok(Self {
            concurrency: ConcurrencyLimit::new(concurrency)?,
            llm: Default::default(),
        })
    }
    pub(crate) fn runtime(
        &self,
        compiled: openlynx_config::gateway::Compiled,
    ) -> anyhow::Result<GatewayRuntime> {
        let keys = Arc::new(compiled.keys);
        Ok(GatewayRuntime {
            llm: LlmRuntime::with_policies(
                compiled.llm,
                keys.clone(),
                self.concurrency.clone(),
                compiled.options,
                self.llm.clone(),
                compiled.llm_policies,
            )?,
            mcp: openlynx_mcp::Runtime::new(compiled.mcp, keys, self.concurrency.clone())?,
        })
    }
}

pub(crate) async fn activate(
    host: &Host<GatewayRuntime>,
    candidate: Candidate<GatewayRuntime>,
) -> anyhow::Result<()> {
    host.activate(
        candidate,
        Context {
            deadline: Instant::now() + Duration::from_secs(10),
            cancellation: CancellationToken::new(),
        },
    )
    .await?;
    Ok(())
}
