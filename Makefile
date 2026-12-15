.DEFAULT_GOAL := help
ARTALDE ?= cargo run --quiet --manifest-path artalde/Cargo.toml --bin artalde --
.PHONY: help build build-tools build-artalde test test-tools test-artalde lint lint-tools lint-artalde fmt check check-tools check-artalde e2e install
.PHONY: build-begira check-begira lint-begira test-begira
.PHONY: artalde artalde-check artalde-snapshot artalde-inbox artalde-commands
help:
	@echo 'build, test, lint, check: all Rust workspaces'
	@echo 'build-tools, test-tools, lint-tools, check-tools: graph/watcher/viewer'
	@echo 'build-artalde, test-artalde, lint-artalde, check-artalde: agent UI'
	@echo 'build-begira, test-begira, lint-begira, check-begira: GitHub PR reader'
	@echo 'fmt: format all workspaces; e2e: watcher chains + live GitHub reads'
	@echo 'install: build and install (INSTALL_ARGS="--wiki DIR --no-timer")'
	@echo 'artalde opens the dashboard from this checkout'
	@echo 'artalde-check validates the UI config, artalde-snapshot prints session JSON'
	@echo 'artalde-inbox lists your PR inbox, artalde-commands lists UI commands'
artalde:
	@$(ARTALDE) .
artalde-check:
	@$(ARTALDE) check
artalde-snapshot:
	@$(ARTALDE) snapshot
artalde-inbox:
	@$(ARTALDE) inbox
artalde-commands:
	@$(ARTALDE) commands
build: build-tools build-artalde build-begira
build-begira:
	cargo build --locked --manifest-path begira/Cargo.toml --release
build-tools:
	cargo build --manifest-path tools/Cargo.toml --release
build-artalde:
	cargo build --manifest-path artalde/Cargo.toml --workspace --release
test: test-tools test-artalde test-begira
test-begira:
	cargo test --locked --manifest-path begira/Cargo.toml --workspace --all-features
test-tools:
	cargo test --manifest-path tools/Cargo.toml --workspace --all-features
test-artalde:
	cargo test --manifest-path artalde/Cargo.toml --workspace
lint: lint-tools lint-artalde lint-begira
lint-begira:
	cargo fmt --manifest-path begira/Cargo.toml --all --check
	cargo clippy --locked --manifest-path begira/Cargo.toml --workspace --all-targets --all-features -- -D warnings
lint-tools:
	cargo clippy --manifest-path tools/Cargo.toml --workspace --all-targets --all-features -- -D warnings
lint-artalde:
	cargo fmt --manifest-path artalde/Cargo.toml --all --check
	cargo clippy --manifest-path artalde/Cargo.toml --workspace --all-targets -- -D warnings
fmt:
	cargo fmt --manifest-path tools/Cargo.toml --all
	cargo fmt --manifest-path artalde/Cargo.toml --all
	cargo fmt --manifest-path begira/Cargo.toml --all
check: check-tools check-artalde check-begira
check-begira: lint-begira test-begira
	cargo machete begira
check-tools: lint-tools test-tools
	cargo machete tools
check-artalde: lint-artalde test-artalde
e2e:
	bash tools/e2e-zaindu.sh
install:
	./install.sh $(INSTALL_ARGS)
