# OpenLynx 的 LLM 协议边界

`openlynx-protocol` 定义线协议类型和有界 SSE 帧解析。`openlynx-llm` 定义按工作负载配对的 `Request`、`Response` 和有序的聊天流事件。运行时依据配置中声明的端点处理原生聊天请求或跨协议转换。[IR 类型](../../../crates/openlynx-llm/src/ir/mod.rs) · [协议帧回归](../../../crates/openlynx-protocol/tests/framing.rs)

## 客户端入口与上游

| 客户端 API | 支持范围 |
|---|---|
| `POST /v1/chat/completions` | OpenAI Chat Completions，JSON 和 SSE |
| `POST /v1/responses` | 无状态 OpenAI Responses，客户端随请求提供历史，支持 JSON 和 SSE |
| `POST /v1/messages` | Anthropic Messages，JSON 和 SSE |
| `POST /v1beta/models/{model}:generateContent`、`:streamGenerateContent` | Gemini 单候选生成，可用流式 SSE。同时接受 `/v1/models/` 前缀 |
| `POST /v1/embeddings` | OpenAI 兼容向量接口，使用声明了 embeddings 端点的模型 |
| `GET /v1/models` | 使用客户端身份列出可调用的公共模型 |

个人配置令每个模型直连一个目标。厂商可声明多个协议端点，运行时从相应工作负载中优先选择匹配客户端协议的端点。模型名及上游认证由配置决定，客户端密钥只用于访问网关。[入口解析](../../../crates/openlynx-llm/src/runtime/endpoint.rs) · [真实 YAML 路由测试](../../../tests/llm_yaml_routing.rs)

## 原生聊天与类型化转换

客户端和选定上游协议匹配时，原生路径可保留已验证 JSON 对象和 SSE 事件的厂商扩展。网关仍校验模型、流控制、响应结构与协议终态，重新构建上游请求头。Responses 要求无状态，拒绝托管会话、后台处理和持久化请求。Gemini 要求单候选，原生响应保留上游的 `modelVersion`。[OpenAI Chat](../../../crates/openlynx-llm/tests/native_runtime.rs) · [Responses](../../../crates/openlynx-llm/tests/native_responses_runtime.rs) · [Anthropic](../../../crates/openlynx-llm/tests/native_anthropic_runtime.rs) · [Gemini](../../../crates/openlynx-llm/tests/native_gemini_runtime.rs)

跨协议时，来源解码器先将请求转成类型化表示，目标编码器检查是否能表达相同语义。无法表示的请求会被拒绝。已开始返回的流遇到非法、超限或截断帧时会结束交付并记录错误。以下测试覆盖了成功转换和显式拒绝的情况。

| 语义 | 边界与验证 |
|---|---|
| 聊天与工具 | 保留文本、工具定义、调用 ID、结果和流式参数。并行调用的历史须有完整结果批次。[协议矩阵](../../../crates/openlynx-llm/tests/protocol_matrix.rs) · [Responses 组合](../../../crates/openlynx-llm/tests/responses_runtime.rs) |
| 事件顺序 | 目标协议必须能表示文本、推理和工具块的相对顺序。互相覆盖的块位置及不完整的流式结构会被拒绝。[有序 IR 测试](../../../crates/openlynx-llm/tests/ordered_ir_codec.rs) |
| 函数 Schema | 保留 JSON Schema 约束及引用。Gemini 方言只接受可表达的映射，承诺严格校验的工具需有相同能力的目标。[Schema 测试](../../../crates/openlynx-llm/tests/tool_schema_codec.rs) |
| 推理和签名 | 两种 OpenAI API 可映射兼容的 reasoning effort。签名、加密历史和厂商专属推理块保留各自的协议语义。普通文本中的 `<think>` 标签按文本处理。[推理边界测试](../../../crates/openlynx-llm/tests/reasoning_boundary_codec.rs) |
| 图片 | 行内图片保留 MIME 类型和顺序。远程 URL、detail 和工具结果内的图片受来源、角色和目标协议约束。[用户图片](../../../crates/openlynx-llm/tests/image_codec.rs) · [工具结果图片](../../../crates/openlynx-llm/tests/tool_image_boundary_codec.rs) |
| 缓存 | 读写计数按协议校验，目标须能表达缓存断点的位置及语义。[缓存用量](../../../crates/openlynx-llm/tests/cache_usage_codec.rs) · [缓存断点](../../../crates/openlynx-llm/tests/cache_breakpoint_codec.rs) |

早期 IR 设计的版本记录保存在[历史变更日志](CHANGELOG.md)。
