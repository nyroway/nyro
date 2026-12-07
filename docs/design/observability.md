# 请求日志与用量

SQLite 模式下，Logs 页面和 `/console/api/v1/logs` 显示网关数据请求的最终记录。流式请求以交付结束、断开、超时或出错为终点。响应头已经发出时，HTTP 状态仍可能是 200，因此判断流是否完整要同时查看 `outcome`。[工作负载观察器接线](../../src/personal/logs.rs) · [LLM 交付测试](../../crates/openlynx-llm/tests/observation_runtime.rs)

| 记录 | 内容 |
|---|---|
| 所有请求 | `kind`、完成时间、持续毫秒数、HTTP 状态、最终结果。未发出响应头时状态可为 0 |
| LLM | 已解析的公共模型名、客户端协议、用量状态，以及已知的输入、输出和总 token 数 |
| MCP | 已解析的服务、方法和获准工具名。结果区分正常交付、工具报错、RPC 错误、超时和取消 |

持久记录限于上述元数据。请求正文、工具参数与返回值、认证头和密钥都不写入日志表。SDK 可能记录协议负载，根进程对 `rmcp` 及其子目标单独设置日志过滤器。[日志字段](../../crates/openlynx-control/src/personal/activity.rs) · [MCP 记录测试](../../crates/openlynx-mcp/tests/runtime/observation.rs)

## 用量与保留期

`usage_state` 区分 `complete`、`partial`、`missing`、`not_attempted` 和 `invalid`。中断请求可保留上游已经报告的用量。零 token 是一个有效数值。未知或无效的计数使用空值，连续 SSE 帧中重复的累计计数只结算一次。[用量观察器](../../crates/openlynx-llm/src/observation.rs)

`GET /console/api/v1/logs/summary` 在当前保留窗口内统计请求数、有已知总用量的请求数及已知 token 总数。列表和摘要均支持 `kind=llm` 或 `kind=mcp`。没有已知用量或总和超出 SQLite 整数范围时，摘要的 `total_tokens` 为 `null`。[存储与聚合测试](../../crates/openlynx-control/tests/personal.rs)

日志保留期默认 7 天，可在 Settings 修改。读取时使用当前时间窗口，缩短保留期会清理过期行，运行中也会定期清理。SQLite 工作线程串行处理完成记录和管理请求。若记录写入失败，日志列表与摘要返回存储错误，避免展示不完整的统计。[数据库工作线程与故障测试](../../src/personal/database.rs) · [控制台设置](../standalone/rust-serve_CN.md)
