# Testing OpenLynx

Use a stable Rust toolchain, Node.js 22.18+ and pnpm 11. Build the frontend before compiling the root package because the binary embeds `console/dist/`. All commands below run from the repository root.

```sh
make check
make test
```

`make check` builds and lints the console, checks Rust formatting and type-checks the acceptance suite and all Rust workspace targets. `make test` runs the Rust workspace tests. To limit a run to one module, use e.g. `cargo test --locked -p openlynx-llm`. The root package also tests CLI parsing, embedded assets, HTTP lifecycle and shutdown. The storage tests cover SQLite ownership, schema checks, interrupted writes and password maintenance.

## Exercise the distributed binary

Install the acceptance package and its Chromium browser.

```sh
make acceptance-deps
pnpm -C tests/acceptance exec playwright install --only-shell chromium
make smoke
```

On Linux CI, add `--with-deps` to the Playwright install command to install the browser's system libraries. Tests use loopback upstreams, temporary home directories and disposable SQLite databases. Set `OPENLYNX_BINARY` to an extracted binary to test that executable. The release job supplies a prebuilt Unix test driver through `UNIX_CLI_TEST` and runs the same suite against the GNU and musl packages.

| Test entry point under `tests/` | Contract |
|---|---|
| `acceptance/gateway.sqlite-mode.test.ts` | Local console assets and API, resource saves, client keys, logs and restart |
| `acceptance/gateway.config-and-model-startup.test.ts` | YAML and single-model startup, headless credentials and home directory isolation |
| `acceptance/mcp.tools.test.ts` | MCP discovery, authorized tools and upstream calls |
| `acceptance/llm.protocol-replay.test.ts` | Native JSON/SSE recordings and cross-protocol requests through a real gateway |
| `cli_unix.rs` | Terminal output selection, hidden password prompts and non-UTF-8 client keys on Unix |
| `acceptance/console.passwd.test.ts` | Offline password clearing, database selection and exclusive ownership |
| `acceptance/release.install.test.ts` | An interrupted piped Unix install leaves the destination untouched |
| `acceptance/browser/console.workflows.spec.ts` | Browser workflows for managing resources, credentials, settings, login and logs |

The replay suite exercises 37 native recordings. The separate conversion matrix sends OpenAI Chat Completions, OpenAI Responses, Anthropic Messages and Gemini generateContent through each of the four upstream protocols, once with JSON and once with SSE. This covers 32 client/upstream/response combinations. [Replay fixtures](../../tests/fixtures)

`make release-check` combines the checks, Rust tests and process-level suite. For schema details and operational behavior see the [SQLite schema](../database/schema.md) and [gateway guide](../standalone/rust-serve.md).
