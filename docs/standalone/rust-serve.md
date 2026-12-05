# Rust gateway and control plane

[中文](rust-serve_CN.md)

## Personal SQLite gateway

Run `openlynx` or `openlynx serve` to open `~/.openlynx/openlynx.db`. The gateway and local JSON management API share `127.0.0.1:19530`. Use `--database PATH` to choose a different SQLite file and `--listen HOST:PORT` to change the listener. A new database starts with an empty model list and a generated client key.

Open `http://127.0.0.1:19530/console/` in a local browser. **Overview** shows the LLM base URL, configured MCP endpoints, usage in the retention window and recent requests. **Logs** filters requests by workload and loads older records on demand. Select a row to inspect reported token counts or the MCP method and tool result. An em dash means the value is unavailable.

Open **Models → Providers** to configure a built-in provider, then add a model under **Models**. For a custom model, enter its configuration ID, full upstream endpoint and API key directly. Clients use the model name shown in the list. Under **Keys**, choose **Copy key** on the row you want, then paste it into your client. You can copy the same key again after restarting the gateway.

Under **MCP**, add the upstream URL and the exact tool names clients may call. Add a bearer token if the upstream needs one. Copy the service endpoint from **Overview** and use it with the same client key. **Settings** controls the log retention period in days. Shortening it removes older records and updates the totals.

When editing a resource in the console, leave its credential blank to keep it for the same destination. Selecting another provider or changing a custom model’s URL origin requires its API key. Changing an MCP server’s URL origin leaves it unauthenticated unless you enter a token for that server.

With the default passwordless console, you can also read a client key from a local terminal by ID. If you enable a console password, management requests require a session cookie.

```sh
curl -sS http://127.0.0.1:19530/console/api/v1/key-secret \
  -H 'Content-Type: application/json' -d '{"id":"default"}'
```

Use the `key` from `{"id":"default","key":"…"}` for your LLM and MCP clients. To generate another key, send `{"id":"desktop"}` to `POST /console/api/v1/keys`, then read it using its ID. SQLite stores the actual client and upstream keys. Keep the database and backups private.

To add a model, save the following as `model.json` with your upstream endpoint and key.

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

Clients can now use `my-chat` with the generated client key. The console always requires a loopback connection and a local host. A browser's `Origin`, when present, must match the gateway origin.

A reverse proxy on loopback also appears local to the gateway. Forward only the gateway paths your clients need, such as `/v1/`, `/v1beta/`, or `/mcp/`, and keep `/console/` local.

### Console password

Local access is open by default. In **Settings**, enter the new password twice to enable login. To change it from the browser, sign in and enter the current password as well. Setting or changing the password signs out all browsers. Sessions expire after 12 hours or when the gateway restarts. When 64 sessions are active, a new login signs out the oldest one. LLM and MCP clients continue to use their own API keys.

If you forget the password, stop the gateway that owns the SQLite file. Run one of these commands on the host, then restart the gateway.

```sh
openlynx console passwd          # Set a new password using two hidden prompts
openlynx console passwd --clear  # Restore passwordless local console access
```

Both commands use the existing `~/.openlynx/openlynx.db`. Add `--database PATH` to operate on a different file. Local recovery requires access to the file and works without the current password.

| Request under `/console/api/v1/` | Result |
|---|---|
| `GET session` | Returns `password_set` and `authenticated`. |
| `POST session` | Send `{"password":"…"}` to sign in. Success sets an HttpOnly, SameSite=Strict session cookie. |
| `DELETE session` | Signs out the current browser. |
| `PUT password` | Send `new_password` and, when a password is set, `current_password` with a valid session. Success returns 204. |

### Managing resources

To rotate a client key, send `{"id":"desktop","rotate":true}` to `PUT /console/api/v1/keys/desktop`. The old key immediately stops authorizing new requests. Copy the replacement from **Keys** or read it via `POST /console/api/v1/key-secret`.

Under `/console/api/v1/`, the collections are `providers`, `models`, `mcps`, and `keys`.

| Request relative to the API root | Result |
|---|---|
| `GET {kind}` | Array of resources |
| `POST {kind}` | Create one resource from a JSON object, 201 |
| `GET {kind}/{id}` | Read one resource, 200 |
| `PUT {kind}/{id}` | Replace one resource with a JSON object, 200 |
| `DELETE {kind}/{id}` | Delete one resource, 204 |

URL-encode the configured ID when addressing an item. For example, `models/openlynx%2Fmy-chat` addresses the resource created above. A SQLite resource ID can occupy up to 2048 UTF-8 bytes. The complete IDs `.` and `..` are reserved.

Requests use the same provider, model and MCP fields as personal YAML. SQLite takes `api_key` literally, including a value such as `env.MY_KEY`. Reads expose `has_api_key` for upstream credentials. On PUT, omitting `api_key` keeps its current value. Use an explicit `null` to clear an optional credential, such as an MCP bearer token. Client key list, detail, create and update responses contain only `id`. Deleting the last client key returns 409.

When a custom model endpoint contains a query string, management responses return the `api_base` up to the path and set `has_url_query: true`. To preserve the stored query, send that same `api_base` and flag back on PUT. To replace or remove the query, omit the flag and supply the full desired `api_base`. MCP endpoint URLs reject query strings.

A successful save persists the resource and activates it for new requests. In-flight requests finish with the configuration they started with. A validation error leaves both the database and the active configuration intact. For an invalid model endpoint, the error identifies the problem and omits credentials and query values.

### Model suggestions

Open **Models → Providers → Refresh catalog** to fetch current model IDs for Anthropic, DeepSeek, Google, OpenAI and OpenRouter. Only this action contacts models.dev. After validation, the gateway saves the suggestions in its personal SQLite database. The model form also accepts a model name you enter yourself. Configured models, credentials and upstream routing are managed separately. [models.dev catalog API](https://models.dev/api.json)

`GET /console/api/v1/provider-catalog` reads the local suggestions. Startup and browsing work offline using the last valid cache, or the bundled list if the cache is missing or invalid. Send a bodyless `POST /console/api/v1/provider-catalog/refresh` to refresh. Both endpoints return an array of `{id, name, models}` on success and require a session when a console password is set. An unavailable or incomplete feed returns 502 and preserves the last valid catalog. A concurrent refresh returns 409.

### Request history and settings

SQLite records one row when an LLM or MCP client request finishes, including rejected requests and interrupted streams. Model retries contribute to the same row. An LLM row carries the public model, client protocol and known token usage. Missing usage is `null`, and a measured zero is `0`. An MCP row carries the service, method, and permitted tool name when known. A tool that returns `isError: true` has `outcome: "tool_error"` even when its HTTP status is 200. The log stores metadata only.

| Local management request | Result |
|---|---|
| `GET /console/api/v1/logs` | Newest IDs first, 50 rows by default. Use `kind=llm` or `kind=mcp`, `limit=1` to `200`, and `before=<last-id>` for the next page. |
| `GET /console/api/v1/logs/summary` | `requests`, `requests_with_usage`, and the sum of known `total_tokens` in the retention window. Accepts the same `kind` filter. |
| `GET /console/api/v1/settings` | Current `log_retention_days`, 7 by default. |
| `PUT /console/api/v1/settings` | Accepts `{"log_retention_days":14}`. Choose a positive whole number of days. Shortening retention deletes expired rows immediately. |

For example, `curl -sS 'http://127.0.0.1:19530/console/api/v1/logs?kind=mcp&limit=10'` retrieves the ten most recent MCP requests. Retention runs on startup and hourly while the gateway is running. Queries always apply the current retention window. To try this development build alongside an earlier SQLite schema, start it with a fresh path such as `openlynx --database ./openlynx-dev.db`.

If SQLite fails to write a request record, the gateway reports the failure in its process log. History and summary requests then return HTTP 503 for the rest of that run because the retained history is incomplete.

## Single-model quick start

With `DEEPSEEK_API_KEY` set in your environment, start the gateway in the foreground. Clients use `deepseek-flash` as the model name.

```sh
openlynx --model deepseek/deepseek-flash
```

For a custom model, set `OPENLYNX_API_KEY` to the upstream key and supply the full endpoint, including its protocol path. Both `my-chat` and `openlynx/my-chat` expose the model as `my-chat`.

```sh
openlynx --model my-chat --api-base https://llm.example.com/v1/messages
```

Quick mode reads the environment variable declared by the provider, or `OPENLYNX_API_KEY` when the provider has no declared variable. The selected variable must be set and nonempty. Clients authenticate with the key in `~/.openlynx/client.key`, which the gateway creates on first use. As in YAML mode, it serves the model and health APIs at `127.0.0.1:19530`. Use `--listen` to change the address and Ctrl-C to stop.

The `serve` subcommand is optional. The personal `--model`, `--config`, and `--database` options are mutually exclusive. Both `--model` and `--config` serve only the gateway and return 404 for console paths. Use `openlynx serve --help` for all startup options.

## Built-in providers

YAML and `--model` use the same offline catalog. The provider ID comes before the first slash. For example, `openlynx --model openrouter/openai/gpt-4.1-mini` exposes `openai/gpt-4.1-mini` to clients and sends that same ID to OpenRouter.

| Provider ID | Upstream key for `--model` | Chat APIs (first is the conversion default) | OpenAI-compatible embeddings |
|---|---|---|---|
| `deepseek` | `DEEPSEEK_API_KEY` | Chat Completions, Responses, Messages | — |
| `openai` | `OPENAI_API_KEY` | Responses, Chat Completions | Yes |
| `anthropic` | `ANTHROPIC_API_KEY` | Messages, Chat Completions | — |
| `google` | `GOOGLE_API_KEY` | Gemini generateContent, Chat Completions | Yes |
| `openrouter` | `OPENROUTER_API_KEY` | Chat Completions, Responses, Messages | Yes |

The gateway selects the matching chat API when available. Otherwise it converts the request to the first listed chat API when the request can be represented. Embedding requests go directly to the embeddings endpoint. The provider determines which operations a particular model accepts, so you can configure model names released after the bundled catalog snapshot. [Catalog snapshot](https://github.com/anomalyco/models.dev/tree/7ed01e363f9967f62bf288524d3dafd51eb599cb/providers) · [OpenAI Responses](https://developers.openai.com/api/reference/resources/responses/methods/create) · [Anthropic's OpenAI compatibility guide](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk)

For `google`, native Gemini requests use the model-qualified generateContent or streamGenerateContent endpoint. OpenAI-compatible chat and embedding requests use Google's `/v1beta/openai/` endpoints. OpenRouter uses Bearer authentication across its supported APIs, including Messages. [Gemini API](https://ai.google.dev/api/generate-content) · [Google's OpenAI compatibility guide](https://ai.google.dev/gemini-api/docs/openai) · [OpenRouter Messages](https://openrouter.ai/docs/api/api-reference/anthropic-messages/create-messages)

## Personal YAML gateway

Save this as `gateway.yaml` to expose a custom model through a complete upstream Messages endpoint.

```yaml
models:
  - id: openlynx/my-chat
    api_base: https://llm.example.com/gateway/v1/messages
    api_key: env.MY_CHAT_API_KEY
```

Set `MY_CHAT_API_KEY` and run `openlynx serve --config gateway.yaml`. The gateway reads the file once and binds to `127.0.0.1:19530`. Use `--listen` to change the address. Models, MCP services and health endpoints share this listener. Console and management paths return 404.

With `keys` omitted or set to `[]`, the gateway creates or reuses `~/.openlynx/client.key`. Use its contents as the client credential. The generated file has mode `0600` on Unix and an owner-only access control list on Windows. To supply keys explicitly, use entries with `id` and `key` under `keys`. Every listed key can access every configured model and MCP service. Each service controls which tools are available. A whole scalar such as `env.MY_CHAT_API_KEY` reads that environment variable at startup. Missing or empty references fail startup.

```sh
curl http://127.0.0.1:19530/v1/models \
  -H "Authorization: Bearer $(cat ~/.openlynx/client.key)"
```

Clients send `my-chat` as the model name. A bare ID such as `my-chat` also declares a custom model. Supply the complete `api_base` ending in `/chat/completions`, `/responses`, `/messages`, `/embeddings`, or `/models/<upstream-model>:generateContent`. The gateway preserves the URL prefix and query. For Gemini, put the actual upstream model in the URL and leave `alt` to the gateway. It selects the streaming method and adds `alt=sse` for stream requests. Distinct configured IDs must resolve to distinct public names.

To use a built-in provider from YAML, declare its `id` and `api_key` under `providers`, then add a model such as `deepseek/deepseek-flash` under `models`. The YAML key can reference any environment variable. [Complete YAML example](openlynx.yaml)

### MCP services

The following file serves a single MCP service. You can add `models` to the same file.

```yaml
mcps:
  - id: docs
    url: https://tools.example.com/mcp
    api_key: env.DOCS_MCP_TOKEN
    allowed_tools: [search, read]
```

Point your MCP client at `http://127.0.0.1:19530/mcp/docs` and send the gateway client key in `Authorization: Bearer <key>`. The upstream Streamable HTTP `url` consists of an HTTP(S) scheme, host, optional port and path. Set `api_key` when the upstream requires a Bearer token, or omit it for an upstream that accepts unauthenticated requests. Each service requires a nonempty list of exact tool names. `tools/list` shows only those tools, and a `tools/call` outside the list returns HTTP 403. The gateway supports the stateless protocol revision `2026-07-28`. [MCP protocol and transport](rust-mcp.md)

## Resource-based deployments

| Command | Configuration source | Role |
|---|---|---|
| `openlynx proxy --config resources.yaml` | File, read once | Data plane |
| `openlynx serve --database control.db --admin-token-file admin.token` | Dedicated SQLite | Control plane |
| `openlynx serve --database control.db --admin-token-file admin.token --enable-proxy` | Dedicated SQLite + memory sync | Control and data plane |
| `openlynx proxy --server https://control.example.com --sync-token-file sync.token --node-id edge-1` | HTTP full snapshots | Remote data plane |

Supplying `--admin-token-file` with `--database` or `--postgres-url-file` selects the resource control plane. It opens a proxy listener when `--enable-proxy` / `NYRO_ENABLE_PROXY=true` is supplied. A new database starts with empty valid resources and needs no seed file or explicit publish step. Use a dedicated database for this deployment. The control plane rejects personal SQLite databases, old draft/snapshot databases and the old resource file format. Released desktop and server applications use their own stores.

## Startup

Create an admin token file containing 16–1024 visible ASCII characters. New SQLite files use Unix mode `0600`; existing files with group/other permissions are refused. Protect the directory and backups: upstream and consumer secrets are stored in plaintext JSON.

```sh
openlynx serve --database ./control.db --admin-token-file ./admin.token --enable-proxy
```

For PostgreSQL, replace `--database` with `--postgres-url-file /run/secrets/control-postgres-url`. The file contains a PostgreSQL URL for a dedicated UTF-8 database. TLS defaults to certificate/hostname verification; disabling TLS is limited to loopback fixtures. One control process owns the database connection; pooling/reconnection is not performed. See [schema](../database/schema.md).

Startup environment equivalents: `NYRO_DATABASE`, `NYRO_POSTGRES_URL_FILE`, `NYRO_ADMIN_TOKEN_FILE`, `NYRO_ADMIN_LISTEN`, `NYRO_ENABLE_PROXY`, `NYRO_SYNC_LISTEN`, `NYRO_SYNC_TOKEN_FILE`, `NYRO_LISTEN`, `NYRO_CONCURRENCY`.

## Resource API

The admin listener defaults to `127.0.0.1:19531` and must use loopback. Use `Authorization: Bearer <admin-token>`. This token is separate from consumer and synchronization credentials.

| Method and path | Action |
|---|---|
| `GET /v1/resources` | Read all resources with secrets redacted |
| `GET /v1/resources/{kind}` | List one collection |
| `POST /v1/resources/{kind}` | Create a resource |
| `GET /v1/resources/{kind}/{id}` | Read a resource |
| `PUT /v1/resources/{kind}/{id}` | Replace or rename a resource |
| `DELETE /v1/resources/{kind}/{id}` | Delete a resource |
| `GET /v1/nodes/{node-id}` | Read last sent, applied, or rejected sync status |

`kind` is `upstreams`, `models`, `mcps`, or `consumers`. POST/PUT require `Content-Type: application/json` and one complete resource object using the same fields as [YAML resources](rust-proxy.md). A PUT containing a different `id` renames the resource and updates grants/references without changing its UID. Deleting a referenced upstream fails; deleting a model/MCP removes its grants. Renaming MCP changes its `/mcp/{id}` entry.

GET removes `secret` and exposes `has_secret: true`. PUT may omit a secret to retain the corresponding existing target/credential secret; supplying a secret rotates it. New credentials require a secret. Removing credentials or setting target `auth: null` explicitly removes that authentication. Egress proxy URLs are also hidden as `has_proxy_url: true`, since they can contain passwords. In a supplied `egress` object, omitting `proxy_url` retains its existing value, supplying a URL replaces it, and `proxy_url: null` clears it. Omitted collections on a replaced resource use their declared defaults. Environment substitution applies to startup YAML only; API and database resources contain resolved values.

A successful mutation validates the complete candidate, commits a transaction, then distributes a full snapshot. There is no draft, global revision editing workflow, or publish endpoint. An accepted write continues even if the caller disconnects. A storage failure can disable writes until restart; if commit outcome is uncertain, reopen and inspect durable state before retrying.

Saved configuration and active configuration are distinct: a save response does not mean every data plane has activated it. Inspect node feedback and data-plane `/readyz`. Rejected candidates preserve the previous generation and in-flight requests.

## HTTP and memory synchronization

Embedded proxy mode transfers typed snapshots over memory using the same application/acknowledgment loop as remote HTTP. It does not expose a network sync endpoint by default.

For remote nodes, configure a dedicated loopback listener and a distinct token:

```sh
openlynx serve --database ./control.db --admin-token-file ./admin.token \
  --sync-listen 127.0.0.1:19532 --sync-token-file ./sync.token
```

Expose **only port 19532 through an HTTPS reverse proxy**, with a timeout longer than 35 seconds. The built-in listener does not terminate TLS and refuses non-loopback bind addresses. Keep port 19531 local; the sync token never grants admin access. Protect responses from caching or logging bodies.

Remote nodes POST `/v1/config/sync`. Each control-process epoch starts a new revision sequence. Content fingerprints suppress duplicate runtime rebuilds. Long polling returns complete snapshots; clients distinguish receipt from successful activation, reconnect with full fetches, back off transient failures, and avoid repeatedly rebuilding a rejected version. The control plane currently supports one owner; no service discovery, distributed counters, gRPC, incremental sync, or offline snapshot cache is required.

## Local verification

Build once with `make openlynx` (Rust, Node.js 22.13+ and pnpm 11). On systems without Make, run `pnpm -C webui-new install --frozen-lockfile`, `pnpm -C webui-new build`, then `cargo build --locked -p nyro --bin openlynx`. Rebuild the frontend after UI edits and then rebuild the binary. The binary embeds the resulting files. Run `cargo test -p nyro-config -p nyro-control -p nyro-sync -p nyro`. Run `python3 tests/openlynx_sqlite_smoke.py` for personal SQLite startup, resource edits, credential handling, in-flight requests and restart. Run `python3 tests/openlynx_yaml_smoke.py` for YAML and quick mode, and `python3 tests/rust_resource_smoke.py` for resource-file, remote HTTP and embedded memory deployments.

On Unix, run `python3 tests/openlynx_console_cli.py` to exercise offline password recovery through a terminal with hidden input.

For browser acceptance, install Python Playwright and Chromium with `python3 -m pip install playwright` and `python3 -m playwright install chromium`, then run `python3 tests/openlynx_console_smoke.py`. The test starts a temporary database and a loopback upstream.

PostgreSQL integration requires an empty disposable database, supplied through `NYRO_TEST_CONTROL_POSTGRES_URL`: run `cargo test -p nyro-control --test resources postgres_resources -- --ignored`. The test leaves its resources in that database. It is not run without an explicit database setting.
