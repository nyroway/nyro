.DEFAULT_GOAL := build
.PHONY: console openlynx-console openlynx build fmt fmt-check acceptance-deps check test smoke release-check clean help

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

acceptance-deps:
	$(PNPM) -C tests/acceptance install --frozen-lockfile

check: fmt-check console acceptance-deps
	$(PNPM) -C console lint
	$(PNPM) -C tests/acceptance check
	cargo check --locked --workspace --all-targets

test: console
	cargo test --locked --workspace

ifeq ($(origin OPENLYNX_BINARY),undefined)
smoke: export OPENLYNX_BINARY := $(abspath $(or $(CARGO_TARGET_DIR),target)/release/openlynx)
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
