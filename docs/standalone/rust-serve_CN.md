# Rust 网关与控制面

[English](rust-serve.md)

## 单模型快速启动

设置环境变量 `DEEPSEEK_API_KEY` 后，运行以下命令，在前台启动网关。客户端的模型名填写 `deepseek-flash`。

```sh
openlynx --model deepseek/deepseek-flash
```

使用自定义模型时，将上游密钥放入 `OPENLYNX_API_KEY`，通过 `--api-base` 指定含协议路径的完整端点。`my-chat` 和 `openlynx/my-chat` 两种写法对客户端提供的模型名都是 `my-chat`。

```sh
openlynx --model my-chat --api-base https://llm.example.com/v1/messages
```

快速模式读取厂商声明的环境变量。厂商未声明变量名时才使用 `OPENLYNX_API_KEY`，选中的变量必须有值。客户端使用 `~/.openlynx/client.key` 中的密钥，该文件由网关在首次使用时创建。快速模式与 YAML 模式共用模型和健康检查接口，默认监听 `127.0.0.1:19530`。可用 `--listen` 指定地址，按 Ctrl-C 停止。

`serve` 子命令可以省略。每个进程从 `--model`、`--config` 或数据库中选择一个配置来源。完整启动参数见 `openlynx serve --help`。

## 内置厂商

YAML 和 `--model` 共用离线目录，第一个斜线前是厂商 ID。例如，运行 `openlynx --model openrouter/openai/gpt-4.1-mini` 后，客户端填写 `openai/gpt-4.1-mini`，OpenRouter 收到的模型名也相同。

| 厂商 ID | `--model` 读取的上游密钥 | 聊天 API（首项为转换时的默认端点） | OpenAI 兼容 Embeddings |
|---|---|---|---|
| `deepseek` | `DEEPSEEK_API_KEY` | Chat Completions、Responses、Messages | — |
| `openai` | `OPENAI_API_KEY` | Responses、Chat Completions | 支持 |
| `anthropic` | `ANTHROPIC_API_KEY` | Messages、Chat Completions | — |
| `google` | `GOOGLE_API_KEY` | Gemini generateContent、Chat Completions | 支持 |
| `openrouter` | `OPENROUTER_API_KEY` | Chat Completions、Responses、Messages | 支持 |

聊天请求优先匹配客户端使用的协议。缺少同协议端点时，网关在请求可转换的情况下使用表中第一个聊天 API。向量请求直接走 Embeddings 端点。具体模型能执行哪些操作由厂商决定，用户可以填写目录快照发布之后的模型名。[内置目录快照](https://github.com/anomalyco/models.dev/tree/7ed01e363f9967f62bf288524d3dafd51eb599cb/providers) · [OpenAI Responses](https://developers.openai.com/api/reference/resources/responses/methods/create) · [Anthropic 的 OpenAI 兼容接口](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk)

`google` 的原生 Gemini 请求使用带模型名的 generateContent 或 streamGenerateContent 端点。OpenAI 兼容的聊天和向量请求使用 Google 的 `/v1beta/openai/` 端点。OpenRouter 的这些接口统一使用 Bearer 认证，包括 Messages。[Gemini API](https://ai.google.dev/api/generate-content) · [Google 的 OpenAI 兼容接口](https://ai.google.dev/gemini-api/docs/openai) · [OpenRouter Messages](https://openrouter.ai/docs/api/api-reference/anthropic-messages/create-messages)

## 个人 YAML 网关

将以下内容保存为 `gateway.yaml`，即可通过上游的完整 Messages 端点提供自定义模型。

```yaml
models:
  - id: openlynx/my-chat
    api_base: https://llm.example.com/gateway/v1/messages
    api_key: env.MY_CHAT_API_KEY
```

设置 `MY_CHAT_API_KEY` 后运行 `openlynx serve --config gateway.yaml`。网关在启动时读取一次文件，默认监听 `127.0.0.1:19530`，可用 `--listen` 指定地址。模型、MCP 服务和健康检查共用该端口，控制台和管理路径返回 404。

省略 `keys` 或填写 `[]` 时，网关创建或复用 `~/.openlynx/client.key`，客户端使用文件中的密钥。Unix 上新文件的权限为 `0600`，Windows 上通过访问控制列表将访问权限限定给当前用户。也可以在 `keys` 中为每个客户端密钥填写 `id` 和 `key`。每个有效密钥都能访问所有已配置的模型和 MCP 服务，每个服务单独限定可用工具。完整写成 `env.MY_CHAT_API_KEY` 的值在启动时从环境变量读取，变量缺失或为空会导致启动失败。

```sh
curl http://127.0.0.1:19530/v1/models \
  -H "Authorization: Bearer $(cat ~/.openlynx/client.key)"
```

客户端使用的模型名为 `my-chat`。无前缀的 `my-chat` 也是自定义模型。完整 `api_base` 的路径末尾支持 `/chat/completions`、`/responses`、`/messages`、`/embeddings` 或 `/models/<上游模型名>:generateContent`。网关保留路径前缀和查询参数。配置 Gemini 时在 URL 中填写实际的上游模型名，`alt` 由网关管理。流式请求会自动使用 streamGenerateContent 并添加 `alt=sse`。解析后的公开模型名必须唯一。

在 YAML 中使用内置厂商时，在 `providers` 中填写厂商的 `id` 和 `api_key`，在 `models` 中添加模型，例如 `deepseek/deepseek-flash`。YAML 中的密钥可以引用自选的环境变量。[完整 YAML 示例](openlynx.yaml)

### MCP 服务

以下配置可以单独启动一个 MCP 服务。也可以在同一文件中添加 `models`。

```yaml
mcps:
  - id: docs
    url: https://tools.example.com/mcp
    api_key: env.DOCS_MCP_TOKEN
    allowed_tools: [search, read]
```

将 MCP 客户端指向 `http://127.0.0.1:19530/mcp/docs`，通过 `Authorization: Bearer <key>` 发送网关客户端密钥。上游 Streamable HTTP 端点的 `url` 由 HTTP(S) 协议、主机、可选端口和路径组成。上游需要 Bearer 凭证时填写 `api_key`，允许无凭证访问时可省略。每个服务的 `allowed_tools` 至少包含一个完整工具名。`tools/list` 只列出允许的工具，调用列表外工具会收到 HTTP 403。网关支持无状态协议版本 `2026-07-28`。[MCP 协议与传输](rust-mcp_CN.md)

## 资源配置版部署

| 命令 | 配置来源 | 角色 |
|---|---|---|
| `openlynx proxy --config resources.yaml` | 启动时读取文件 | 独立数据面 |
| `openlynx serve --database control.db --admin-token-file admin.token` | 独立 SQLite | 独立控制面 |
| `openlynx serve --database control.db --admin-token-file admin.token --enable-proxy` | SQLite + memory 同步 | 控制面和数据面 |
| `openlynx proxy --server https://control.example.com --sync-token-file sync.token --node-id edge-1` | HTTP 完整快照 | 远程数据面 |

使用数据库的 `serve` 通过 `--enable-proxy` 或 `NYRO_ENABLE_PROXY=true` 开启代理监听。新数据库以合法空资源启动，无需种子文件或发布操作。旧草稿／快照数据库和旧资源文件格式不兼容，会被拒绝；应使用新的独立数据库。已发布桌面／服务端数据库不受影响，也不自动迁移。

## 启动

管理 token 文件应包含 16–1024 个可见 ASCII 字符。新 SQLite 文件的 Unix 权限为 `0600`；已有文件向组或其他用户开放权限时拒绝启动。数据库嵌套 JSON 保存明文凭证，请保护目录及备份。

```sh
openlynx serve --database ./control.db --admin-token-file ./admin.token --enable-proxy
```

PostgreSQL 使用 `--postgres-url-file /run/secrets/control-postgres-url` 替代 `--database`，文件内保存独立 UTF-8 数据库的连接 URL。默认验证 TLS 证书和主机名，仅回环测试可禁用 TLS。一个控制进程独占连接，无连接池或自动重连。见[数据库结构](../database/schema.md)。

启动环境变量为 `NYRO_DATABASE`、`NYRO_POSTGRES_URL_FILE`、`NYRO_ADMIN_TOKEN_FILE`、`NYRO_ADMIN_LISTEN`、`NYRO_ENABLE_PROXY`、`NYRO_SYNC_LISTEN`、`NYRO_SYNC_TOKEN_FILE`、`NYRO_LISTEN`、`NYRO_CONCURRENCY`。

## 资源 API

管理监听默认 `127.0.0.1:19531`，必须使用回环地址。使用 `Authorization: Bearer <admin-token>`；管理 token、同步 token 和 Consumer 凭证相互独立。

| 方法和路径 | 操作 |
|---|---|
| `GET /v1/resources` | 读取全部资源，凭证脱敏 |
| `GET /v1/resources/{kind}` | 列出一个集合 |
| `POST /v1/resources/{kind}` | 创建资源 |
| `GET /v1/resources/{kind}/{id}` | 读取资源 |
| `PUT /v1/resources/{kind}/{id}` | 替换或改名 |
| `DELETE /v1/resources/{kind}/{id}` | 删除资源 |
| `GET /v1/nodes/{node-id}` | 查询发送、生效或拒绝反馈 |

`kind` 为 `upstreams`、`models`、`mcps` 或 `consumers`。POST/PUT 使用 `Content-Type: application/json`，请求体是单个完整资源对象，字段与 [YAML](rust-proxy_CN.md) 一致。PUT 提交不同 `id` 会改名并更新引用和授权，内部 UID 保持不变。被引用的 upstream 不允许删除；删除模型/MCP 会清理相应授权。MCP 改名会改变 `/mcp/{id}` 入口。

GET 不返回 `secret`，改为 `has_secret: true`。PUT 省略 secret 时保留匹配的原 target／credential 密钥；提交 secret 时轮换。新凭证必须提供 secret。删除凭证或设置 target `auth: null` 可移除认证。被替换资源中省略的集合按默认值处理。环境替换仅用于启动 YAML；API 和数据库保存已解析值。

保存时校验完整候选资源，提交数据库事务，再分发完整快照。没有草稿、全局修订编辑流程或 publish 接口；已接受的写入不会因调用方断连而取消。存储失败可能禁用后续写入直到重启；提交结果不确定时，应重新打开并检查持久化状态，再决定是否重试。

保存成功不表示所有数据面已同时生效。可查询节点反馈及数据面 `/readyz`。候选配置被拒绝时，旧代际和在途请求继续运行。

## HTTP 与 memory 同步

内嵌数据面通过 memory 传递类型化快照，共用远程 HTTP 的应用和回执循环，默认不暴露网络同步入口。

远程节点需要独立回环监听和不同于管理 token 的同步 token：

```sh
openlynx serve --database ./control.db --admin-token-file ./admin.token \
  --sync-listen 127.0.0.1:19532 --sync-token-file ./sync.token
```

通过 **HTTPS 反向代理仅暴露 19532 端口**，代理超时需大于 35 秒。内置监听不终止 TLS，拒绝绑定非回环地址。19531 保持本地使用；同步 token 不授予管理权限。禁止缓存同步响应或记录其请求／响应凭证内容。

远程节点 POST `/v1/config/sync`。控制进程每次启动使用新的 epoch 和修订序列，通过内容指纹跳过重复构建。长轮询返回完整快照，区分收到和激活；断线后重新取全量，临时失败退避，永久拒绝的版本不重复构建。当前为单控制面所有者，不增加服务发现、分布式计数、gRPC、增量同步或磁盘离线缓存。

出口代理 URL 可能包含账号密码，因此管理查询同样隐藏 `egress.proxy_url`，返回 `has_proxy_url: true`。PUT 提供 `egress` 对象时，省略 `proxy_url` 保留旧值，指定 URL 替换，指定 `proxy_url: null` 清除。

## 本地验证

运行 `cargo test -p nyro-config -p nyro-control -p nyro-sync -p nyro` 和 `cargo build -p nyro --bin openlynx` 后，可用 `python3 tests/openlynx_yaml_smoke.py` 验证 YAML 和快速模式到本地模拟上游的请求。使用 `python3 tests/rust_resource_smoke.py` 验证资源文件、远程 HTTP 和内嵌 memory 部署。

PostgreSQL 集成测试需要通过 `NYRO_TEST_CONTROL_POSTGRES_URL` 明确指定一个空的临时数据库，再运行 `cargo test -p nyro-control --test resources postgres_resources -- --ignored`。测试会在该库保留测试资源；没有明确的数据库设置时不会执行。
