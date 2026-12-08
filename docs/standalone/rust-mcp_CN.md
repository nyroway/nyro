# 通过 OpenLynx 调用 MCP 工具

[English](rust-mcp.md)

OpenLynx 为每个 MCP 服务在 `/mcp/{id}` 提供 Streamable HTTP 入口。在 YAML 的 `mcps` 中配置服务，通过 `openlynx --config gateway.yaml` 启动。SQLite 模式可通过 `POST /console/api/v1/mcps` 创建服务。LLM 与 MCP 请求共用网关客户端密钥。[启动模式和密钥](rust-serve_CN.md)

## 配置服务

下例在 `/mcp/docs` 提供上游的 `search` 和 `read` 工具。启动前将 `DOCS_MCP_TOKEN` 设置为上游的 Bearer 凭证，并单独设置用于访问网关的 `GATEWAY_CLIENT_KEY`。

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

服务 ID 长度为 1–64，只接受 ASCII 字母、数字、中划线和下划线。上游 URL 须为完整 HTTP(S) 地址，可包含路径。网关拒绝内含凭证、查询参数或片段的 URL。上游允许免认证访问时，可省略 `api_key`。YAML 加载器在启动时解析 `env.NAME`，通过 SQLite 管理 API 配置时应传入凭证的实际值。[配置校验](../../crates/openlynx-mcp/src/config.rs)

`allowed_tools` 至少包含一个工具名，每项须唯一且精确匹配。列表仅返回获准工具。调用未获准的工具时，网关在联系上游前返回 HTTP 403。

YAML 的 `keys` 省略或为空时，后台运行可设置 `OPENLYNX_CLIENT_KEY`，交互启动可复制终端显示的临时密钥，供本次运行使用。SQLite 模式可在控制台的密钥页复制客户端密钥。[个人网关验收用例](../../tests/acceptance/mcp.tools.test.ts)

## 连接客户端

将客户端连接到 `http://127.0.0.1:19530/mcp/docs`，通过 `Authorization: Bearer` 头发送网关密钥。网关使用无状态 MCP 协议版本 `2026-07-28`，支持 `server/discover`、`tools/list` 和 `tools/call`。请求正文和 MCP 头必须一致。以下请求列出允许访问的工具。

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

调用 `tools/call` 时使用对应的 `Mcp-Method` 和 `Mcp-Name` 头，并在正文中填写 `params.name` 和 `params.arguments`。`tools/list` 和 `tools/call` 均可携带 `params._meta.progressToken`。上游报告进度时，网关按顺序返回带有该标识的通知，最后返回调用结果。一次工具调用使用该服务配置的上游，最多执行一次。[方法与交付测试](../../crates/openlynx-mcp/tests/runtime.rs)

MCP 请求期限为 30 秒，请求体、响应、帧的上限分别为 1 MiB、16 MiB、1 MiB。网关拒绝浏览器的 `Origin` 头、会话或续传 ID、任务和续接请求。[MCP 运行时](../../crates/openlynx-mcp/src/runtime.rs)
