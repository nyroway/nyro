# OpenLynx

[简体中文](README_CN.md)

OpenLynx is a self-hosted LLM and MCP gateway for developers. One executable serves your model clients and tools on `127.0.0.1:19530`. The embedded SQLite console manages providers, models and client keys and shows model request logs. Configure MCP services in YAML or through the local SQLite management API.

## Start the gateway

| Command | Use it for |
|---|---|
| `openlynx` | Open `http://127.0.0.1:19530/` to enter the local console. Changes are saved in `~/.openlynx/openlynx.db` and take effect immediately. |
| `openlynx --config gateway.yaml` | Serve the models and MCP tools declared in a file. Restart to read changes. |
| `openlynx --model openrouter/openrouter/free` | Try a single model. Set `OPENROUTER_API_KEY` first. Clients request `openrouter/free`. |

`openlynx serve` accepts the same options. In SQLite mode, open **Keys → Copy key** to obtain the default client key. With `--config` or `--model`, open the same root URL for a JSON index of the configured endpoints. Interactive startup also prints their local URLs.

With `--model` or `--config`, the gateway prints a temporary client key once in the terminal unless you supply one. It expires when the process exits. For unattended use, set `OPENLYNX_CLIENT_KEY` or declare `keys` in YAML. A nonempty YAML key list takes precedence. Your provider uses its own upstream credential.

### Example configuration

This file exposes a custom chat model and one tool from a Streamable HTTP MCP server. `api_base` is the complete upstream model endpoint. A bare model ID and its `openlynx/` spelling expose the same client name.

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

Start with `openlynx --config gateway.yaml`. Point an LLM client at `http://127.0.0.1:19530/v1` and select `my-chat`. Point an MCP client at `http://127.0.0.1:19530/mcp/docs` and use the same gateway key. The built-in provider catalog covers Anthropic, DeepSeek, Google, OpenAI and OpenRouter. The guide lists the endpoints supported by each provider. [Gateway guide](docs/standalone/rust-serve.md) · [Complete YAML example](docs/standalone/openlynx.yaml)

## Installation

OpenLynx releases contain standalone macOS, Linux and Windows binaries with the console embedded. Select an asset beginning with `openlynx-` for your system and verify its SHA-256 checksum. [Release downloads](https://github.com/lemconn/openlynx/releases)

After the first OpenLynx release, install a verified binary for your user account with the installer for your platform. Set `VERSION=vX.Y.Z` to select a specific release. [Linux and macOS installer](scripts/install/install.sh) · [Windows installer](scripts/install/install.ps1)

To build this checkout with Rust, Node.js and pnpm installed, run the following from the repository root.

```sh
make build
./target/release/openlynx
```

Set, change or remove the optional console password in **Settings**. If you forget it, stop the gateway and run `openlynx console passwd` to set a new password or `openlynx console passwd --clear` to remove it. [Console password](docs/standalone/rust-serve.md#console-password)

[Architecture](docs/design/architecture.md) · [SQLite schema](docs/database/schema.md) · [Testing](docs/testing/README.md) · [Release process](docs/release.md) · [Apache 2.0 license](LICENSE)
