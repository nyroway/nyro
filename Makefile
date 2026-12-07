.DEFAULT_GOAL := build
.PHONY: console openlynx-console openlynx build fmt fmt-check check test smoke release-check clean help

PNPM ?= pnpm
PYTHON ?= python3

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

check: fmt-check console
	$(PNPM) -C console lint
	cargo check --locked --workspace --all-targets

test: console
	cargo test --locked --workspace

ifeq ($(origin OPENLYNX_BINARY),undefined)
OPENLYNX_BINARY := $(abspath $(or $(CARGO_TARGET_DIR),target)/release/openlynx)
smoke: build
endif
export OPENLYNX_BINARY

smoke:
	$(PYTHON) tests/openlynx_yaml_smoke.py
	$(PYTHON) tests/openlynx_sqlite_smoke.py
	$(PYTHON) tests/openlynx_mcp_smoke.py
	$(PYTHON) tests/openlynx_protocol_replay.py
	$(PYTHON) tests/openlynx_console_cli.py
	$(PYTHON) tests/openlynx_console_smoke.py

release-check: check test build smoke

clean:
	cargo clean
	rm -rf console/dist console/node_modules/.vite

help:
	@echo "make console       Build the console assets"
	@echo "make openlynx      Build the debug CLI with its embedded console"
	@echo "make build         Build the release CLI with its embedded console"
	@echo "make check         Check formatting, console lint and all Rust targets"
	@echo "make test          Run the Rust workspace tests"
	@echo "make smoke         Exercise the CLI, gateway and browser console"
	@echo "make release-check Run the same build, checks and tests as CI"
