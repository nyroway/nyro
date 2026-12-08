# OpenLynx

[English](README.md)

OpenLynx 是面向个人开发者的自托管 LLM 和 MCP 网关。一个可执行文件在 `127.0.0.1:19530` 上提供模型 API 和工具代理。SQLite 模式的内嵌控制台用于管理厂商、模型和客户端密钥，查看模型请求日志。MCP 服务可通过 YAML 或本地 SQLite 管理 API 配置。

## 启动

| 命令 | 适用场景 |
|---|---|
| `openlynx` | 在浏览器打开 `http://127.0.0.1:19530/` 进入本地控制台。配置存入 `~/.openlynx/openlynx.db`，保存即生效。 |
| `openlynx --config gateway.yaml` | 代理文件中定义的模型和 MCP 工具。修改文件后重启生效。 |
| `openlynx --model openrouter/openrouter/free` | 临时验证一个模型。先设置 `OPENROUTER_API_KEY`，客户端请求的模型名为 `openrouter/free`。 |

`openlynx serve` 接受相同的启动参数。SQLite 模式可在控制台的 **密钥 → 复制密钥** 中获取默认客户端密钥。使用 `--config` 或 `--model` 时，在同一根地址可查看当前配置的 JSON 端点目录，交互终端也会在启动时显示本机接入地址。

使用 `--model` 或 `--config` 时，若未指定客户端密钥，网关会在终端显示一次临时密钥，进程退出后即失效。后台运行时请设置 `OPENLYNX_CLIENT_KEY`，或在 YAML 中声明 `keys`。非空的 YAML 密钥列表优先。厂商的上游凭证单独配置。

### 配置示例

下面的配置提供一个自定义对话模型和一个 Streamable HTTP MCP 服务，只开放其中的 `search` 工具。`api_base` 是模型的完整上游端点。自定义模型可使用裸 ID 或加 `openlynx/` 前缀，两种写法对应相同的客户端模型名。

```yaml
models:
  - id: my-chat
    api_base: https://llm.example.com/v1/messages
    api_key: env.MY_UPSTREAM_KEY

mcps:
  - id: docs
    url: http://127.0.0.1:8000/mcp
    allowed_tools: [search]
```

执行 `openlynx --config gateway.yaml` 后，LLM 客户端使用 `http://127.0.0.1:19530/v1` 和模型名 `my-chat`。MCP 客户端使用 `http://127.0.0.1:19530/mcp/docs` 和同一个网关密钥。内置厂商包括 Anthropic、DeepSeek、Google、OpenAI 和 OpenRouter，各厂商支持的协议见使用指南。[网关使用指南](docs/standalone/rust-serve_CN.md) · [完整 YAML 示例](docs/standalone/openlynx.yaml)

## 安装

OpenLynx 为 macOS、Linux 和 Windows 提供内嵌控制台的独立二进制。选择以 `openlynx-` 开头、与系统和架构匹配的文件，按同版本发布的 SHA-256 校验和验证下载。[发布下载页](https://github.com/lemconn/openlynx/releases)

首个 OpenLynx 版本发布后，可使用当前系统的安装脚本下载并校验二进制，安装到当前用户目录。指定 `VERSION=vX.Y.Z` 可选择版本。[Linux 和 macOS 脚本](scripts/install/install.sh) · [Windows 脚本](scripts/install/install.ps1)

使用源码构建时，安装 Rust、Node.js 和 pnpm，然后在仓库根目录执行以下命令。

```sh
make build
./target/release/openlynx
```

可在控制台的**设置**中设置、修改或移除密码。如果忘记密码，停服后在本机执行 `openlynx console passwd` 可设置新密码，执行 `openlynx console passwd --clear` 可移除密码。[控制台密码](docs/standalone/rust-serve_CN.md#控制台密码)

[架构](docs/design/architecture.md) · [SQLite 表结构](docs/database/schema.md) · [测试](docs/testing/README.md) · [发布流程](docs/release.md) · [Apache 2.0 许可证](LICENSE)
