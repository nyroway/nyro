# MCP tools with OpenLynx

[中文](rust-mcp_CN.md)

OpenLynx exposes each configured MCP service at `/mcp/{id}` over Streamable HTTP. Define services under `mcps` in YAML and start the gateway with `openlynx --config gateway.yaml`. In SQLite mode, create a service with `POST /console/api/v1/mcps`. LLM and MCP requests use the same gateway client keys. [Gateway modes and keys](rust-serve.md)

## Configure a service

This example exposes `/mcp/docs` with access to the upstream’s `search` and `read` tools. Set `DOCS_MCP_TOKEN` to the upstream bearer credential and `GATEWAY_CLIENT_KEY` to a separate client key before starting the gateway.

```yaml
mcps:
  - id: docs
    url: http://127.0.0.1:8000/mcp
    api_key: env.DOCS_MCP_TOKEN
    allowed_tools: [search, read]
keys:
  - id: local
    key: env.GATEWAY_CLIENT_KEY
```

The service ID accepts 1–64 ASCII letters, digits, hyphens or underscores. Supply a complete HTTP(S) upstream URL with a host and an optional path. URLs containing credentials, a query or a fragment are rejected. `api_key` is optional for an upstream that accepts unauthenticated requests. The YAML loader resolves `env.NAME` at startup. Send literal values through the SQLite management API. [Configuration validation](../../crates/openlynx-mcp/src/config.rs)

Use at least one unique, exact tool name in `allowed_tools`. Listing shows permitted tools, and calling a tool outside this list returns HTTP 403 before the upstream receives the call.

If YAML `keys` is omitted or empty, set `OPENLYNX_CLIENT_KEY` for unattended use or copy the temporary key shown in the terminal for this run. In SQLite mode, copy a gateway client key from the console’s Keys page. [Personal gateway acceptance test](../../tests/acceptance/mcp.tools.test.ts)

## Connect a client

Use `http://127.0.0.1:19530/mcp/docs` and send the gateway key in an `Authorization: Bearer` header. The gateway uses the stateless MCP revision `2026-07-28`. It accepts `server/discover`, `tools/list` and `tools/call`. The request body and MCP headers must agree. This request lists the permitted tools.

```sh
curl -sS http://127.0.0.1:19530/mcp/docs \
  -H "Authorization: Bearer $GATEWAY_CLIENT_KEY" \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/list' \
  --data '{
    "jsonrpc": "2.0", "id": 1, "method": "tools/list",
    "params": {"_meta": {
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientInfo": {"name": "docs-client", "version": "1"},
      "io.modelcontextprotocol/clientCapabilities": {}
    }}
  }'
```

For `tools/call`, use the matching `Mcp-Method` and `Mcp-Name` headers and provide `params.name` and `params.arguments`. For `tools/list` and `tools/call`, clients may include `params._meta.progressToken`. The gateway forwards upstream progress in order with that token before the final result. Each call uses its configured upstream and runs at most once. [Method and delivery tests](../../crates/openlynx-mcp/tests/runtime.rs)

MCP requests have a 30-second deadline, a 1 MiB request-body limit, a 16 MiB response limit and a 1 MiB frame limit. The gateway rejects browser `Origin` headers, session or resume IDs, tasks and continuation requests. [MCP runtime](../../crates/openlynx-mcp/src/runtime.rs)
