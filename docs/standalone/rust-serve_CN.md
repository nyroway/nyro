# OpenLynx 网关使用指南

[English](rust-serve.md)

## 个人 SQLite 网关

运行 `openlynx` 或 `openlynx serve`，即可打开 `~/.openlynx/openlynx.db`。网关和本地 JSON 管理 API 共用 `127.0.0.1:19530`。使用 `--database PATH` 指定其他 SQLite 文件，使用 `--listen HOST:PORT` 修改监听地址。新库的模型列表为空，网关自动生成第一个客户端密钥。

在本机浏览器打开 `http://127.0.0.1:19530/console/`。OpenLynx 标志旁显示运行中的网关版本，也可通过 `openlynx --version` 或 `GET /console/api/v1/version` 查看。**概览**显示 LLM 基础地址、保留期内的模型用量及最近的模型请求。在**日志**中可加载更早的记录，点击一行可查看请求协议、结果和上游报告的 Token 数。缺失值显示为 `—`。

在 **模型 → 厂商** 页，点击内置厂商卡片上的 **连接** 保存上游 API 密钥，再选择 **完成** 或 **添加模型**。接入自己的上游时，点击 **添加厂商**，填写厂商 ID、可选的显示名称、端点和上游 API 密钥。密钥框下方会预览实际发送的认证请求头，凭证部分以圆点显示。可在 **高级选项** 中更改认证方式。

在 **添加厂商** 和 **添加模型 → 自定义端点** 中，点击 **完整上游端点** 右侧的箭头即可展开协议路径。可以先选择路径，再把上游地址粘贴到路径前面，也可以先输入地址。例如给 `https://llm.example.com/gateway/v1` 选择 Messages，会得到 `https://llm.example.com/gateway/v1/messages`。只填域名时，选择路径会补上 HTTPS。也可以直接粘贴完整 URL，再用箭头切换协议。

保存自定义厂商后会自动打开 **添加模型** 并选中该厂商，输入要使用的上游模型 ID 即可。这些模型共用厂商的端点和密钥。

已配置的厂商排在前面。点击 **管理** 可查看模型或编辑凭证。厂商密钥只需轮换一次，其下所有模型的新请求都会使用新密钥。删除厂商前，先移除或重新分配引用它的模型。

在 **模型** 或 **厂商** 页都可点击 **添加模型**。选择 **从厂商添加** 后，可勾选目录中的模型，也可手动输入未收录的上游模型 ID。可以跨厂商勾选后一起保存。选择 **自定义端点** 时，填写客户端调用时使用的模型名、完整上游 URL 和 API 密钥。

在 **密钥** 页，点击目标行的 **复制密钥**，然后粘贴到客户端。重启网关后仍可复制同一把密钥。

可在 YAML 中声明 MCP 服务，或在 SQLite 模式使用本地 `/console/api/v1/mcps` 资源接口配置。客户端凭网关密钥连接 `/mcp/{id}`。**设置**中的日志保留天数对两类请求都生效，缩短保留期会清理过期记录并更新统计。[MCP 使用指南](rust-mcp_CN.md)

在控制台编辑资源时，目标相同可以留空以保留凭证。更换厂商 ID，或更改自定义端点的协议、主机或端口时，需要填写新目标的 API 密钥。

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

网关运行时可在**设置**中选择**移除密码**，输入当前密码并确认。所有控制台会话立即失效，本机恢复免登录访问。页面会停留在设置中，之后可随时重新设置密码。

如果忘记密码，先停止使用该 SQLite 文件的网关，在本机终端选择下面的一条命令执行，然后重新启动网关。

```sh
openlynx console passwd          # 隐藏输入新密码两次，设置或覆盖密码
openlynx console passwd --clear  # 移除密码，恢复本机免登录
```

两条命令与网关按相同顺序选择数据库。显式指定的 `--database PATH` 优先于 `OPENLYNX_DATABASE`，两者均未指定时打开已有的 `~/.openlynx/openlynx.db`。本机恢复依赖数据库文件的访问权限，无需原密码。

| `/console/api/v1/` 下的请求 | 结果 |
|---|---|
| `GET session` | 返回是否已设置密码 `password_set` 和当前会话是否已登录 `authenticated`。 |
| `POST session` | 提交 `{"password":"…"}` 登录，成功后设置带 HttpOnly 和 SameSite=Strict 属性的会话 Cookie。 |
| `DELETE session` | 退出当前浏览器会话。 |
| `PUT password` | 提交 `new_password`。已经启用密码时还需提供有效会话及 `current_password`。成功返回 204。 |
| `POST password/clear` | 携带有效会话并提交 `current_password` 可移除密码。成功返回 204 并清除会话 Cookie。在免登录状态重复提交也返回 204。 |

### 管理资源

OpenLynx 自动生成的客户端密钥以 `sk-` 开头，后接 64 个小写十六进制字符（32 个随机字节）。SQLite 中自动生成的密钥和终端显示的临时密钥都采用这个格式。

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

厂商、模型和 MCP 的字段与个人 YAML 配置相同。通过 API 设置的 `api_key` 按字面值保存，`env.MY_KEY` 也会作为实际密钥。读取时用 `has_api_key` 表示是否已配置上游密钥。PUT 编辑同一厂商且端点同源时，省略 `api_key` 可保留原值。轮换厂商密钥时，提交当前资源字段并填入新的 `api_key`。显式传 `null` 可以清除可选凭证，例如 MCP 的 Bearer token。客户端密钥的列表、详情、创建和更新接口均只返回 `id`。删除最后一个客户端密钥会返回 409。

即使已有模型引用，自定义厂商也可以修改显示名称。PUT 时将新的 `name` 与厂商的当前字段一起提交。替换资源时省略 `name`，则恢复显示厂商 ID。更换仍被模型引用的厂商 `id` 或删除该厂商会返回 409。

自定义厂商或单个模型的上游 URL 含查询参数时，管理响应中的 `api_base` 只返回到路径部分，并标记 `has_url_query: true`。PUT 原样提交该 `api_base` 和标记会保留原查询参数。要替换或移除查询参数，省略标记并提交期望的完整 `api_base`。MCP 端点 URL 不接受查询参数。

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

快速模式从厂商声明的环境变量中读取上游凭证。厂商未声明变量名时使用 `OPENLYNX_API_KEY`，选中的变量必须有值。客户端使用 `OPENLYNX_CLIENT_KEY` 指定的密钥，或启动时终端显示的临时密钥。快速模式与 YAML 模式提供相同的模型和健康检查接口，默认监听 `127.0.0.1:19530`。可用 `--listen` 指定地址，按 Ctrl-C 停止。

`serve` 子命令可以省略。个人模式的 `--model`、`--config` 和 `--database` 互斥。`--model` 与 `--config` 都只提供网关，控制台路径返回 404。完整启动参数见 `openlynx serve --help`。

## 查看客户端接入地址

在本机访问 SQLite 模式的 `/` 会临时跳转（307）到 `/console/`，并沿用控制台登录流程。使用 `--config` 或 `--model` 时，`GET /` 返回公开的 JSON 端点目录。三种模式都支持 `HEAD /`，其状态码和响应头与 `GET /` 一致，响应体为空。

例如，YAML 只配置一个自定义向量端点并使用默认监听地址时，首页会显示以下目录。

```json
{
  "origin": "http://127.0.0.1:19530",
  "endpoints": {
    "models": "/v1/models",
    "embedding": { "embeddings": { "path": "/v1/embeddings" } }
  }
}
```

将路径拼接到 `origin` 即可得到完整请求 URL。OpenAI SDK 的基础地址填 `<origin>/v1`。目录按当前配置可路由的用途展示协议。对于 Gemini 聊天，`generate-content.stream` 是独立的流式路径，可以直接请求，也可以附加 `?alt=sse`。YAML 配置了 MCP 服务时，目录会列出 `/mcp/{id}`。调用模型或 MCP API 均需客户端密钥。

交互终端在启动时显示一次完整的本机接入地址，包括实际端口和各 MCP 服务的具体路径。监听通配地址时显示对应 IP 版本的回环地址。通过 HTTPS 反向代理部署时，可为网关进程设置 `OPENLYNX_PUBLIC_ORIGIN=https://gateway.example.com`，供 JSON 目录显示对外地址。该值由协议、主机和可选端口组成。默认使用 HTTP 和本次请求的主机与端口，客户端传入的转发头不参与计算。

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

在 `keys` 中为每个客户端密钥填写 `id` 和 `key`。列表中的每个密钥都能访问所有已配置的模型和 MCP 服务，每个服务单独限定可用工具。完整写成 `env.MY_CHAT_API_KEY` 的值在启动时从环境变量读取，变量缺失或为空会导致启动失败。

省略 `keys` 或填写 `[]` 时，网关优先使用 `OPENLYNX_CLIENT_KEY`。客户端密钥须由一个或多个可打印的非空白 ASCII 字符组成。如果两处均未指定，网关会在内存中生成临时密钥，启动成功后在终端显示一次，进程退出后即失效。如果标准输出和标准错误都已重定向，必须在 YAML 中配置 `keys` 或设置 `OPENLYNX_CLIENT_KEY` 才能启动。

在客户端所在的终端，将 `OPENLYNX_CLIENT_KEY` 设为已配置的密钥或启动时显示的临时密钥，然后运行以下命令。

```sh
curl http://127.0.0.1:19530/v1/models \
  -H "Authorization: Bearer $OPENLYNX_CLIENT_KEY"
```

客户端使用的模型名为 `my-chat`。无前缀的 `my-chat` 也是自定义模型。完整 `api_base` 的路径末尾支持 `/chat/completions`、`/responses`、`/messages`、`/embeddings` 或 `/models/<上游模型名>:generateContent`。网关保留路径前缀和查询参数。配置 Gemini 时在 URL 中填写实际的上游模型名，`alt` 由网关管理。流式请求会自动使用 streamGenerateContent 并添加 `alt=sse`。解析后的公开模型名必须唯一。

在 YAML 中使用内置厂商时，在 `providers` 中填写厂商的 `id` 和 `api_key`，在 `models` 中添加模型，例如 `deepseek/deepseek-flash`。YAML 中的密钥可以引用自选的环境变量。[完整 YAML 示例](openlynx.yaml)

### 多个模型共用一个自定义厂商

```yaml
providers:
  - id: lab
    name: 实验室网关    # 可选的显示名称
    api_base: https://llm.example.com/v1/messages
    api_key: env.LAB_API_KEY
    auth: { type: bearer }
models:
  - id: lab/fast
  - id: lab/team/pro
```

客户端使用 `fast` 或 `team/pro`。OpenLynx 把相同的模型名发送到上游 Messages 端点，请求携带 `Authorization: Bearer <key>`。YAML 中填写包含协议路径的完整上游 URL。`name` 是可选的显示名称，省略时控制台显示厂商 ID。模型始终通过厂商 ID 引用上游。

各厂商对客户端暴露的模型名必须唯一。厂商 ID 以 ASCII 小写字母或数字开头，后续可使用 ASCII 小写字母、数字、点、下划线和连字符。`openlynx` 和内置厂商 ID 为保留名称。YAML 将以 `env.` 开头的值解析为环境变量引用，填写字面 ID 时可用 `env-prod` 这样的名称。SQLite 和 YAML 模式均支持自定义厂商。

省略 `auth` 时，网关使用端点协议的默认认证方式。OpenAI 兼容端点使用 Bearer，Messages 使用 `x-api-key`，原生 Gemini 使用 `x-goog-api-key`。若需用其他请求头传递原始密钥，填写 `auth: { type: header, name: X-Lab-Key }`。Gemini 厂商可在端点中使用 `/models/{model}:generateContent`，让每个模型请求对应的上游地址。在 URL 中填写具体模型名会固定上游目标。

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

## 监听与并发

三种启动方式默认监听 `127.0.0.1:19530`。用 `--listen HOST:PORT` 或 `OPENLYNX_LISTEN` 修改地址。`--concurrency N` 或 `OPENLYNX_CONCURRENCY` 设置网关共享的在途请求上限，默认 64。流式响应在交付期间占用并发名额。`OPENLYNX_DATABASE` 与 `--database PATH` 均可指定 SQLite 文件。

[构建与测试](../testing/README.md) · [数据库结构](../database/schema.md)
