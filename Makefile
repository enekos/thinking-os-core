.DEFAULT_GOAL := help
.PHONY: help build build-tools test test-tools lint lint-tools fmt check check-tools e2e install
.PHONY: build-begira check-begira lint-begira test-begira
.PHONY: build-orri check-orri lint-orri test-orri
help:
	@echo 'build, test, lint, check: all Rust workspaces'
	@echo 'build-tools, test-tools, lint-tools, check-tools: graph/watcher/viewer'
	@echo 'build-begira, test-begira, lint-begira, check-begira: GitHub PR reader'
	@echo 'build-orri, test-orri, lint-orri, check-orri: Markdown reader and editor'
	@echo 'fmt: format all workspaces; e2e: watcher chains + live GitHub reads'
	@echo 'install: build and install (INSTALL_ARGS="--wiki DIR --no-timer")'
build: build-tools build-begira build-orri
build-orri:
	cargo build --locked --manifest-path orri/Cargo.toml --release
build-begira:
	cargo build --locked --manifest-path begira/Cargo.toml --release
build-tools:
	cargo build --manifest-path tools/Cargo.toml --release
test: test-tools test-begira test-orri
test-orri:
	cargo test --locked --manifest-path orri/Cargo.toml --workspace --all-features
test-begira:
	cargo test --locked --manifest-path begira/Cargo.toml --workspace --all-features
test-tools:
	cargo test --manifest-path tools/Cargo.toml --workspace --all-features
lint: lint-tools lint-begira lint-orri
lint-orri:
	cargo fmt --manifest-path orri/Cargo.toml --all --check
	cargo clippy --locked --manifest-path orri/Cargo.toml --workspace --all-targets --all-features -- -D warnings
lint-begira:
	cargo fmt --manifest-path begira/Cargo.toml --all --check
	cargo clippy --locked --manifest-path begira/Cargo.toml --workspace --all-targets --all-features -- -D warnings
lint-tools:
	cargo clippy --manifest-path tools/Cargo.toml --workspace --all-targets --all-features -- -D warnings
fmt:
	cargo fmt --manifest-path tools/Cargo.toml --all
	cargo fmt --manifest-path begira/Cargo.toml --all
	cargo fmt --manifest-path orri/Cargo.toml --all
check: check-tools check-begira check-orri
check-orri: lint-orri test-orri
	cargo machete orri
check-begira: lint-begira test-begira
	cargo machete begira
check-tools: lint-tools test-tools
	cargo machete tools
e2e:
	bash tools/e2e-zaindu.sh
install:
	./install.sh $(INSTALL_ARGS)
