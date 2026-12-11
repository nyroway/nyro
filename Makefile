.DEFAULT_GOAL := build
.PHONY: console openlynx-console openlynx build fmt fmt-check acceptance-deps check test smoke release-check provider provider-sync provider-remove clean help

PNPM ?= pnpm

console:
	$(PNPM) -C console install --frozen-lockfile
	$(PNPM) -C console build

openlynx-console: console

openlynx: console
	cargo build --locked -p openlynx --bin openlynx

build: console
	cargo build --locked -p openlynx --bin openlynx --release

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

acceptance-deps:
	$(PNPM) -C tests/acceptance install --frozen-lockfile

check: fmt-check console acceptance-deps
	$(PNPM) -C console lint
	$(PNPM) -C tests/acceptance check
	cargo check --locked --workspace --all-targets

test: console
	cargo test --locked --workspace

ifeq ($(origin OPENLYNX_BINARY),undefined)
smoke: export OPENLYNX_BINARY := $(or $(CARGO_TARGET_DIR),target)/release/openlynx
smoke: build
else
export OPENLYNX_BINARY
endif

ifneq ($(OS),Windows_NT)
ifeq ($(UNIX_CLI_TEST),)
smoke: console
endif
endif

smoke: acceptance-deps
	$(PNPM) -C tests/acceptance test
ifneq ($(OS),Windows_NT)
ifeq ($(UNIX_CLI_TEST),)
	cargo test --locked -p openlynx --test cli_unix
else
	"$(UNIX_CLI_TEST)"
endif
endif
	$(PNPM) -C tests/acceptance test:browser

release-check: check test build smoke

provider:
	node scripts/provider.mjs $(ID)

provider-sync:
	node scripts/provider.mjs --all

provider-remove:
	node scripts/provider.mjs --remove $(ID)

clean:
	cargo clean
	rm -rf console/dist console/node_modules/.vite

help:
	@echo "make console         Build the console assets"
	@echo "make openlynx        Build the debug CLI with its embedded console"
	@echo "make build           Build the release CLI with its embedded console"
	@echo "make check           Check formatting, console lint and all Rust targets"
	@echo "make test            Run the Rust workspace tests"
	@echo "make smoke           Exercise the CLI, gateway and browser console"
	@echo "make release-check   Run the same build, checks and tests as CI"
	@echo "make provider        Add or refresh a built-in provider (ID=<provider>)"
	@echo "make provider-sync   Refresh all built-in providers from models.dev"
	@echo "make provider-remove Remove a built-in provider (ID=<provider>)"
