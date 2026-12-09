# OpenLynx SQLite schema

## Personal SQLite gateway, schema version 7

`openlynx [serve]` opens `~/.openlynx/openlynx.db` or the file given by `--database PATH`. One gateway owns the file. It creates six SQLite `STRICT` tables, sets `PRAGMA application_id = 0x4F4C5958` and `PRAGMA user_version = 7`, and verifies the identity, tables and indexes on reopen. On startup, the gateway upgrades verified databases from versions 3, 4, 5 and 6 by adding the missing columns in one transaction. Existing providers start with a NULL display name. Version 6 custom providers retain their endpoint and authentication. An offline password change commits the upgrade together with the new verifier or its removal. For earlier development schemas, select a fresh path with `--database`. [Schema and storage code](../../crates/openlynx-control/src/personal.rs)

The four resource tables use the configured resource ID as a `TEXT PRIMARY KEY`.

| Table | Other columns | Stored values |
|---|---|---|
| `providers` | `api_key TEXT NOT NULL`, `api_base TEXT`, `auth TEXT`, `name TEXT` | Literal upstream key, complete custom endpoint, optional authentication override and optional custom display name |
| `models` | `api_base TEXT`, `api_key TEXT` | Nullable complete endpoint and upstream key for a custom model |
| `mcps` | `url TEXT NOT NULL`, `api_key TEXT`, `allowed_tools TEXT NOT NULL` | Streamable HTTP endpoint, optional bearer token and a JSON array of permitted tool names |
| `keys` | `secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)` | Client key value, available for copying in the local console |

Built-in providers store NULL in `api_base`, `auth` and `name`. A custom provider uses its protocol's default authentication when `auth` is NULL. An explicit override stores JSON such as `{"type":"bearer"}` or `{"type":"header","name":"x-api-key"}` and reads the credential from `api_key`. Models reference `providers.id`, so changing `providers.name` preserves their bindings.

The first transaction creates the schema and saves the generated default client key. The database and its backups contain both client keys and upstream credentials in plaintext. Restrict access to these files to the gateway owner. The gateway compiles client keys into an in-memory authentication index when it activates the configuration. [Local resource API](../standalone/rust-serve.md#managing-resources)

`logs` stores one row per finished gateway request. Resource edits preserve log history, including the names used at the time of the request.

| Column | Type and meaning |
|---|---|
| `id` | `INTEGER PRIMARY KEY AUTOINCREMENT`, also the pagination cursor |
| `kind` | `TEXT NOT NULL`, `llm` or `mcp` |
| `timestamp_ms`, `duration_ms` | `INTEGER NOT NULL`, Unix completion time and elapsed milliseconds |
| `status`, `outcome` | `INTEGER NOT NULL` HTTP status (0 before headers) and `TEXT NOT NULL` final result |
| `model`, `protocol`, `usage_state` | Nullable `TEXT`, public LLM model, client protocol and token observation state |
| `input_tokens`, `output_tokens`, `total_tokens` | Nullable `INTEGER`, known nonnegative token counts |
| `service`, `method`, `tool` | Nullable `TEXT`, MCP service, RPC method and permitted tool name |

`logs_timestamp` indexes expiry by `timestamp_ms`. `logs_kind_id` indexes `(kind, id)` for filtered pages. The summary aggregates retained rows directly. `settings` stores one row with `id INTEGER PRIMARY KEY CHECK (id = 1)`. Its `log_retention_days INTEGER NOT NULL DEFAULT 7` holds a positive number of days. Saving the retention period prunes expired logs in the same transaction. [Request history and settings](../standalone/rust-serve.md#request-history-and-settings)

`settings.console_password_hash TEXT` is either NULL (local passwordless access) or a salted Argon2id hash. The gateway keeps browser sessions in memory. Password changes use a dedicated operation, and the settings API exposes only the retention period. [Console password](../standalone/rust-serve.md#console-password)

`settings.provider_catalog TEXT` holds the last validated model suggestions as a JSON array of built-in provider IDs, display names and model IDs. A manual refresh replaces this value in one transaction. A NULL or unusable cache selects the bundled suggestions. [Provider catalog](../standalone/rust-serve.md#model-suggestions)
