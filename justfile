import "recipes/release.just"

_default:
    @just --list

# Format code and tidy manifests
format:
    cargo +nightly fmt --all
    cargo sort
    cargo sort-derives

# Lint, and look for typos, unused dependencies, and advisories (as CI does)
check: format
    typos
    cargo machete
    cargo clippy --all-targets --locked -- -D warnings
    cargo deny check

# Fix lint warnings automatically
fix: && format
    cargo clippy --fix --allow-dirty --allow-staged --all-targets

# Unit tests
test: check
    cargo test --locked

# Coverage report
coverage: check
    cargo tarpaulin --out Html --output-dir coverage
