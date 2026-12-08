# Testing OpenLynx

Use a stable Rust toolchain, Node.js 22.13+ and pnpm 11. Build the frontend before compiling the root package because the binary embeds `console/dist/`. All commands below run from the repository root.

```sh
make check
make test
```

`make check` builds and lints the console, checks Rust formatting and type-checks all workspace targets. `make test` runs the Rust workspace tests. To limit a run to one module, use e.g. `cargo test --locked -p openlynx-llm`. The root package also tests CLI parsing, embedded assets, HTTP lifecycle and shutdown. The storage tests cover SQLite ownership, schema checks, interrupted writes and password maintenance.

## Exercise the distributed binary

Install Python 3 and Chromium for Playwright in your test environment.

```sh
python3 -m pip install -r requirements-dev.txt
python3 -m playwright install chromium
make smoke
```

On a Linux runner, use `python3 -m playwright install --with-deps chromium` to install system dependencies as well. The test processes use loopback upstreams and disposable SQLite files. To exercise an extracted binary, set `OPENLYNX_BINARY` to its absolute path and run `make smoke`. The terminal password test uses a Unix pseudo-terminal.

| Python entry point under `tests/` | Contract |
|---|---|
| `openlynx_sqlite_smoke.py` | Local console assets and API, resource saves, client keys, logs and restart |
| `openlynx_yaml_smoke.py` | YAML and single-model startup, headless credentials, terminal key rotation (Unix) and home directory isolation |
| `openlynx_mcp_smoke.py` | MCP discovery, authorized tools and upstream calls |
| `openlynx_protocol_replay.py` | Native JSON/SSE recordings and cross-protocol requests through a real gateway |
| `openlynx_console_cli.py` | Hidden password prompts, offline recovery and clearing |
| `openlynx_console_smoke.py` | Browser workflows for managing resources, credentials, settings, login and logs |

The replay suite exercises 37 native recordings. The separate conversion matrix sends OpenAI Chat Completions, OpenAI Responses, Anthropic Messages and Gemini generateContent through each of the four upstream protocols, once with JSON and once with SSE. This covers 32 client/upstream/response combinations. [Replay fixtures](../../tests/fixtures)

`make release-check` combines the checks, Rust tests and process-level suite. For schema details and operational behavior see the [SQLite schema](../database/schema.md) and [gateway guide](../standalone/rust-serve.md).
