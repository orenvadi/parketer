# Parket: local commands. Run `just` to see the list.

default:
    @just --list

# Full local check: build, tests, clippy (warnings are errors), formatting.
check:
    cargo build --workspace --all-targets
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo fmt --all --check

# Run the desktop application (release build for smooth scrolling).
run *ARGS:
    cargo run --release -p parket-app -- {{ARGS}}

# Generate test data into ~/parket-testdata (e.g. `just testdata --size 5GB`).
testdata *ARGS:
    cargo run --release -p gen-testdata -- {{ARGS}}

# Format the code.
fmt:
    cargo fmt --all

# Inspect a Parquet file: `just inspect info FILE`, `just inspect page FILE 3`, `just inspect bench FILE`.
inspect *ARGS:
    cargo run --release -q -p parket-inspect -- {{ARGS}}
