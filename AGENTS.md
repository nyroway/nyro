# OpenLynx AI Gateway

OpenLynx is a Rust workspace for a developer's self-hosted LLM and MCP gateway. The root package assembles the modules and builds one binary. Read [the architecture](docs/design/architecture.md) before changing a module boundary.

| Location | Responsibility |
|---|---|
| `src/` | CLI, listener, generation activation, local management API and console |
| `crates/openlynx-kernel/` | Candidate, generation, lease, retirement and shutdown |
| `crates/openlynx-config/`, `crates/openlynx-provider/` | Personal configuration compilation and offline provider catalog |
| `crates/openlynx-control/` | Personal SQLite ownership, resources, keys, logs and settings |
| `crates/openlynx-{protocol,llm,mcp}/` | Wire types, LLM execution and MCP tools |
| `crates/openlynx-{authn,authz,balance,limit}/` | Reusable authentication, authorization, selection and admission |
| `console/` | React and TypeScript source for the embedded local web console |
| `tests/acceptance/`, `tests/*.rs` | TypeScript process and browser acceptance, Rust YAML routing and Unix terminal tests |

## Working in this repository

- Keep edits focused and preserve the boundaries between the root composition, kernel and workload modules. The kernel owns the lifecycle invariants. Provider adapters and protocol code must remain independent of HTTP administration and storage.
- Treat SQLite, YAML and one-model startup as three entry points into the same runtime. Only SQLite mode mounts the management console.
- Use English for default UI and API values. Provide localized alternatives explicitly. Update English and Chinese user guides together when changing a public contract.
- `console/dist/` is generated. Change its source in `console/src/`. Use a frozen frontend lockfile.
- Leave private plans in the ignored `docs/superpowers/` directory.

## Verification

Build the console with `make console` before working on the root binary. Run the affected Rust package tests with `cargo test --locked -p <package>`, then `cargo check --locked -p <package> --all-targets`. For console changes, run its lint and build scripts and the browser acceptance suite. Use `make check`, `make test` and `make smoke` for workspace-wide changes. [Testing guide](docs/testing/README.md)

For a change to SQLite tables, columns, indexes or migrations, update `docs/database/schema.md` and the storage tests. Check creation, reopen, validation and upgrades of any supported personal database version. The schema source lives in `crates/openlynx-control/src/personal.rs`.

## Releases

Follow [the release runbook](docs/release.md). The Rust workspace owns the binary version. Release packaging builds the frontend first and embeds its assets. Record new release notes on the new GitHub Release. Keep historical releases, attachments, tags, and the historical English and Chinese changelogs intact.
