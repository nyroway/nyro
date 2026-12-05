# Rust 网关与控制面

[English](rust-serve.md)

## 个人 SQLite 网关

运行 `openlynx` 或 `openlynx serve`，即可打开 `~/.openlynx/openlynx.db`。网关和本地 JSON 管理 API 共用 `127.0.0.1:19530`。使用 `--database PATH` 指定其他 SQLite 文件，使用 `--listen HOST:PORT` 修改监听地址。新库的模型列表为空，网关自动生成第一个客户端密钥。

在本机浏览器打开 `http://127.0.0.1:19530/console/`。**概览**显示 LLM 基础地址、已配置的 MCP 服务端点、保留期内的用量及最近请求。**日志**支持按 LLM 或 MCP 筛选并加载更早的记录。点击列表行可以查看上游报告的 Token 数或 MCP 方法及工具结果。缺失值显示为 `—`。

在 **模型 → 厂商** 配置内置厂商，然后在 **模型** 页添加模型。自定义模型可以直接填写配置 ID、完整上游端点和 API 密钥。客户端调用时使用列表中的客户端模型名。在 **密钥** 页，点击目标行的 **复制密钥**，然后粘贴到客户端。重启网关后仍可复制同一把密钥。

在 **MCP** 页填写上游地址和允许客户端调用的完整工具名。上游需要认证时可填写 Bearer 令牌。在**概览**中复制服务端点，使用同一把客户端密钥连接。**设置**页可以修改日志保留天数，缩短保留期会清理过期记录并更新统计。

在控制台编辑资源时，目标相同可以留空以保留凭证。切换厂商，或更改自定义模型上游 URL 的协议、主机或端口时，需要填写对应的 API 密钥。更改 MCP 上游地址的来源时可以填写新令牌，留空将不携带令牌连接。

默认免登录时，也可以在本机终端按 ID 读取客户端密钥。启用控制台密码后，管理请求需要携带登录获得的会话 Cookie。

```sh
curl -sS http://127.0.0.1:19530/console/api/v1/key-secret \
  -H 'Content-Type: application/json' -d '{"id":"default"}'
```

将响应 `{"id":"default","key":"…"}` 中的 `key` 粘贴到 LLM 或 MCP 客户端。要生成另一把密钥，向 `POST /console/api/v1/keys` 发送 `{"id":"desktop"}`，再用该 ID 读取密钥。SQLite 保存客户端和上游密钥的原值，请限制对数据库及备份的访问。

要添加模型，将以下内容保存为 `model.json`，填入上游端点和实际密钥。

```json
{
  "id": "openlynx/my-chat",
  "api_base": "https://llm.example.com/v1/chat/completions",
  "api_key": "YOUR_UPSTREAM_KEY"
}
```

```sh
curl -sS http://127.0.0.1:19530/console/api/v1/models \
  -H 'Content-Type: application/json' --data-binary @model.json
```

客户端现在可以使用复制的密钥调用 `my-chat`。控制台始终要求连接来自回环地址，请求中的主机是本地主机。浏览器发送 `Origin` 时，来源必须与网关同源。

从回环地址连接的反向代理也会被网关识别为本机。请只转发客户端需要的网关路径，例如 `/v1/`、`/v1beta/` 或 `/mcp/`，将 `/console/` 限于本机访问。

### 控制台密码

本机默认免登录。在 **设置** 中输入并确认新密码即可启用登录。之后通过网页改密，需要先登录并输入原密码。设置或修改密码后，所有浏览器都需要重新登录。会话有效期为 12 小时，重启网关会提前结束所有会话。每个网关最多保留 64 个会话，满额时新登录会替换最早的会话。LLM 和 MCP 客户端继续使用各自的 API 密钥。

如果忘记密码，先停止使用该 SQLite 文件的网关，在本机终端选择下面的一条命令执行，然后重新启动网关。

```sh
openlynx console passwd          # 隐藏输入新密码两次，设置或覆盖密码
openlynx console passwd --clear  # 移除密码，恢复本机免登录
```

两条命令默认操作已有的 `~/.openlynx/openlynx.db`。使用其他文件时追加 `--database PATH`。本机恢复依赖数据库文件的访问权限，无需原密码。

| `/console/api/v1/` 下的请求 | 结果 |
|---|---|
| `GET session` | 返回是否已设置密码 `password_set` 和当前会话是否已登录 `authenticated`。 |
| `POST session` | 提交 `{"password":"…"}` 登录，成功后设置带 HttpOnly 和 SameSite=Strict 属性的会话 Cookie。 |
| `DELETE session` | 退出当前浏览器会话。 |
| `PUT password` | 提交 `new_password`。已经启用密码时还需提供有效会话及 `current_password`。成功返回 204。 |

### 管理资源

向 `PUT /console/api/v1/keys/desktop` 发送 `{"id":"desktop","rotate":true}` 即可轮换密钥。旧密钥会立即停止授权新请求。新密钥可在 **密钥** 页复制，或通过 `POST /console/api/v1/key-secret` 读取。

`/console/api/v1/` 下提供 `providers`、`models`、`mcps` 和 `keys` 四个集合。

| 相对 API 根路径的请求 | 结果 |
|---|---|
| `GET {kind}` | 返回资源数组 |
| `POST {kind}` | 提交单个 JSON 资源对象创建资源，返回 201 |
| `GET {kind}/{id}` | 读取一个资源，返回 200 |
| `PUT {kind}/{id}` | 提交单个 JSON 资源对象替换资源，返回 200 |
| `DELETE {kind}/{id}` | 删除资源，返回 204 |

访问单个资源时，对配置中的完整 ID 进行 URL 编码。例如，`models/openlynx%2Fmy-chat` 对应上面创建的模型。SQLite 资源 ID 的 UTF-8 编码最长为 2048 字节。`.` 和 `..` 不能单独用作 ID。

厂商、模型和 MCP 的字段与个人 YAML 配置相同。通过 API 设置的 `api_key` 按字面值保存，`env.MY_KEY` 也会作为实际密钥。读取时用 `has_api_key` 表示是否已配置上游密钥。PUT 省略 `api_key` 时保留原值，显式传 `null` 可以清除可选凭证，例如 MCP 的 Bearer token。客户端密钥的列表、详情、创建和更新接口均只返回 `id`。删除最后一个客户端密钥会返回 409。

自定义模型的上游 URL 含查询参数时，管理响应中的 `api_base` 只返回到路径部分，并标记 `has_url_query: true`。PUT 原样提交该 `api_base` 和标记会保留原查询参数。要替换或移除查询参数，省略标记并提交期望的完整 `api_base`。MCP 端点 URL 不接受查询参数。

保存成功后，新请求立即使用已持久化的配置，在途请求按开始时的配置完成。校验失败时，数据库和当前生效的配置均保持原状。模型端点无效时，错误响应会说明原因，并隐藏凭证和查询参数值。

### 模型建议

在 **模型 → 厂商** 中点击 **刷新目录**，即可获取 Anthropic、DeepSeek、Google、OpenAI 和 OpenRouter 的最新模型 ID。只有主动刷新才会访问 models.dev。校验通过后，网关将建议列表保存到个人 SQLite 数据库中。添加模型时也可以手动填写名称。已配置的模型、凭证和上游路由独立管理。[models.dev 目录接口](https://models.dev/api.json)

`GET /console/api/v1/provider-catalog` 读取本地建议。启动网关和浏览页面都支持离线使用，优先读取上一次有效缓存，缓存缺失或内容无效时使用内置列表。发送无请求体的 `POST /console/api/v1/provider-catalog/refresh` 可手动刷新。两个接口成功时均返回 `{id, name, models}` 对象数组，启用控制台密码后均需登录。上游不可用或数据不完整时返回 502，保留原目录。同时发起第二次刷新会返回 409。

### 请求日志与设置

SQLite 在每个 LLM 或 MCP 客户端请求结束时记录一行，涵盖被拒绝的请求和中断的流。一次 LLM 请求的多次上游尝试计入同一行。LLM 日志包含公开模型名、客户端协议和已知 token 用量。用量未知时返回 `null`，上游明确报告零时返回 `0`。MCP 日志包含已识别的服务、方法和允许调用的工具名。工具返回 `isError: true` 时，即使 HTTP 状态为 200，`outcome` 也是 `tool_error`。日志仅保存元数据。

| 本地管理请求 | 返回结果 |
|---|---|
| `GET /console/api/v1/logs` | 按 ID 倒序返回，默认 50 条。用 `kind=llm` 或 `kind=mcp` 筛选，`limit` 可取 1 至 200，下一页传 `before=<上一页最后一条的ID>`。 |
| `GET /console/api/v1/logs/summary` | 返回保留期内的请求数 `requests`、有用量的请求数 `requests_with_usage` 和已知 token 用量之和 `total_tokens`。也支持 `kind` 筛选。 |
| `GET /console/api/v1/settings` | 返回 `log_retention_days`，默认 7 天。 |
| `PUT /console/api/v1/settings` | 接收 `{"log_retention_days":14}`，天数为正整数。缩短保留期会立即清理过期记录。 |

例如，`curl -sS 'http://127.0.0.1:19530/console/api/v1/logs?kind=mcp&limit=10'` 可以读取最近十次 MCP 请求。网关启动时和运行期间每小时清理一次过期日志，查询始终使用当前保留期。已有较早的开发版数据库时，可以用 `openlynx --database ./openlynx-dev.db` 指定一个新文件试用。

如果 SQLite 写入某条请求记录失败，网关会在进程日志中报告错误。本次运行的历史记录已经不完整，后续日志和统计查询会返回 HTTP 503。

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

`serve` 子命令可以省略。个人模式的 `--model`、`--config` 和 `--database` 互斥。`--model` 与 `--config` 都只提供网关，控制台路径返回 404。完整启动参数见 `openlynx serve --help`。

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

同时指定 `--admin-token-file` 与 `--database` 或 `--postgres-url-file` 会启动资源控制面。通过 `--enable-proxy` 或 `NYRO_ENABLE_PROXY=true` 开启代理监听。新数据库以合法空资源启动，无需种子文件或发布操作。资源控制面要求专用数据库，会拒绝个人 SQLite 数据库、旧草稿／快照数据库及旧资源文件格式。已发布的桌面应用和服务端使用各自的数据库。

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

使用 Rust、Node.js 22.13+ 和 pnpm 11 运行 `make openlynx`。没有 Make 时依次运行 `pnpm -C webui-new install --frozen-lockfile`、`pnpm -C webui-new build` 和 `cargo build --locked -p nyro --bin openlynx`。修改前端后先构建页面，再构建二进制。运行时页面已内嵌到二进制中。运行 `cargo test -p nyro-config -p nyro-control -p nyro-sync -p nyro` 后，用 `python3 tests/openlynx_sqlite_smoke.py` 验证个人 SQLite 启动、资源变更、凭证、在途请求和重启行为。使用 `python3 tests/openlynx_yaml_smoke.py` 验证 YAML 和快速模式，使用 `python3 tests/rust_resource_smoke.py` 验证资源文件、远程 HTTP 和内嵌 memory 部署。

在 Unix 系统上，运行 `python3 tests/openlynx_console_cli.py`，可通过伪终端验证密码输入不回显及停服恢复流程。

浏览器验收需要 Python Playwright 和 Chromium。安装方式为 `python3 -m pip install playwright` 和 `python3 -m playwright install chromium`，再运行 `python3 tests/openlynx_console_smoke.py`。测试会启动临时数据库和本地模拟上游。

PostgreSQL 集成测试需要通过 `NYRO_TEST_CONTROL_POSTGRES_URL` 明确指定一个空的临时数据库，再运行 `cargo test -p nyro-control --test resources postgres_resources -- --ignored`。测试会在该库保留测试资源；没有明确的数据库设置时不会执行。
