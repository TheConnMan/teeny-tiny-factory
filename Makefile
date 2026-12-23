# CARGO_TARGET_DIR is honoured automatically by cargo when set in the environment.
CARGO ?= cargo

.PHONY: check test

check:
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(CARGO) check --workspace

test:
	$(CARGO) test --workspace
