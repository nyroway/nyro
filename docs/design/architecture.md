# OpenLynx 网关架构

OpenLynx 在一个进程中提供 LLM 和 MCP 网关。默认启动方式使用个人 SQLite 数据库，并在同一地址提供内嵌的 Web 控制台。根包负责选择配置来源、组装运行时和监听 HTTP。内核负责发布完整配置代际，让已开始的请求可以继续使用原配置。[运行指南](../standalone/rust-serve_CN.md)

## 启动与配置

| 启动方式 | 配置来源 | 配置变更 |
|---|---|---|
| `openlynx [serve]` 或 `--database PATH` | 本机 SQLite，默认 `~/.openlynx/openlynx.db` | 在 `/console/` 或 `/console/api/v1/` 保存资源后生效 |
| `openlynx [serve] --config FILE` | 启动时读取 YAML 中的 `providers`、`models`、`mcps` 和 `keys` | 修改文件后重启 |
| `openlynx [serve] --model ID` | 按 YAML 的相同规则解析模型 ID，从环境读取上游密钥 | 启动时确定一个模型，自定义模型使用完整的 `--api-base` |

三个入口默认监听 `127.0.0.1:19530`。`/healthz` 用于检查 HTTP 监听，`/readyz` 表示内核已有可接收请求的代际。后两种模式只提供网关，控制台路径返回 404。

SQLite 首次启动时将生成的客户端密钥保存在数据库中。文件和单模型模式的网关状态保存在内存中，启动独立于 `~/.openlynx`。启动入口优先采用 YAML 中的显式密钥，其次读取 `OPENLYNX_CLIENT_KEY`。两者均未配置时，交互启动会生成仅本次进程有效的密钥，并在配置激活后显示到终端。后台运行需要显式密钥。[启动实现](../../src/serve.rs) · [启动验收测试](../../tests/acceptance/gateway.config-and-model-startup.test.ts)

## 模块职责

| 位置 | 职责 |
|---|---|
| `src/` | CLI、配置代际装配、HTTP 监听、请求租约、进程退出 |
| `src/personal/`、`src/personal.rs` | 本机控制台与管理 API、会话、请求记录及 SQLite 工作线程 |
| `console/` | React 控制台，由根二进制嵌入构建产物 |
| `openlynx-kernel` | 校验和启动组件、发布代际、分配租约、回收旧代和关闭 |
| `openlynx-config` | 校验 YAML、单模型及数据库配置，生成 LLM、MCP 运行配置和客户端认证表 |
| `openlynx-control` | 资源编辑、SQLite 文件所有权、事务、密码校验值、日志与设置 |
| `openlynx-provider` | 内置厂商的端点、密钥规则与模型目录，校验用户手动刷新的模型建议 |
| `openlynx-llm`、`openlynx-protocol` | LLM 执行、类型化中间表示和协议适配，以及线协议类型与有界 SSE 解析 |
| `openlynx-mcp` | MCP Streamable HTTP 入口、工具允许列表、上游调用与交付 |
| `openlynx-authn`、`openlynx-authz` | 客户端凭证匹配、出站认证参数以及身份对资源的操作授权 |
| `openlynx-limit`、`openlynx-balance` | 并发准入、用量窗口和上游选择算法，供工作负载运行时调用 |

个人网关为每个模型、每个 MCP 服务各配置一个上游目标。客户端密钥映射到本机调用身份，模型与 MCP 服务分别进行资源授权。LLM 和 MCP 工具请求共用进程级并发容量，默认 64，可通过 `--concurrency` 调整。上游密钥来自服务或厂商配置。[运行时装配](../../src/bootstrap.rs) · [MCP 指南](../standalone/rust-mcp_CN.md)

## SQLite、控制台与生效顺序

数据库包含 `providers`、`models`、`mcps`、`keys`、`logs` 和 `settings` 六张表。存储模块检查文件身份、权限、应用标识和 schema 版本，并由运行实例独占打开。控制台校验连接对端和 Host，浏览器请求还校验来源。设置密码后，受保护的管理操作要求当前进程签发的会话。[数据库结构](../database/schema.md) · [管理 API](../../src/personal/http.rs)

控制台串行处理路由资源变更。它在当前配置的副本上应用编辑、校验凭证和路由、构建完整候选运行时，然后用 SQLite 事务保存并请求内核发布。发布成功后，新请求获取新代际。发布失败时恢复之前的持久配置。如果提交结果不确定，或恢复操作失败，控制台关闭存储并停止接受资源写入。[配置变更实现](../../src/personal.rs) · [代际与请求租约](lifecycle.md)

在 YAML 和 SQLite 中，模型通过 `厂商 ID/上游模型名` 引用厂商。自定义厂商可设置 `name` 作为控制台显示名称，配置编译器按 `id` 将模型绑定到上游。内置厂商的端点和认证规则来自离线目录，自定义厂商的完整端点和凭证来自本地资源。目录刷新只更新内置厂商的模型建议。[配置编译](../../crates/openlynx-config/src/gateway.rs) · [目录刷新测试](../../src/personal/catalog/tests.rs)

LLM 与 MCP 在请求结束时提交元数据，控制台直接从日志表计算保留期内的统计。[请求日志](observability.md) · [LLM 协议边界](ir/README.md)
