# openlynx-mcp

This crate serves authenticated MCP tools over the `2026-07-28` stateless Streamable HTTP protocol. Each personal gateway service has one upstream URL and an exact tool allowlist. The runtime validates MCP metadata, filters tool listings and forwards allowed calls using the service’s upstream credentials. [English configuration guide](../../docs/standalone/rust-mcp.md) · [中文配置指南](../../docs/standalone/rust-mcp_CN.md)

`Runtime::new` validates the configuration and creates an HTTP client locally. `Runtime::handle` takes an HTTP request and cancellation token. List and call operations hold a shared concurrency permit through response delivery. The SDK client is scoped to the operation. Cancellation, expiry and dropping the response close upstream work. A tool call has one execution attempt. The embedding host must keep its configuration generation alive until response delivery ends. [Runtime tests](tests/runtime.rs) · [Observation tests](tests/runtime/observation.rs)

The SDK can emit protocol payloads through tracing. OpenLynx excludes the `rmcp` and `rmcp::*` targets independently of the user’s `RUST_LOG` settings. Preserve that filter when embedding the crate elsewhere. [Root tracing setup](../../src/main.rs)
