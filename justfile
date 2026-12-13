# Parketer: local commands. Run `just` to see the list.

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
    cargo run --release -p parketer-app -- {{ARGS}}

# Generate test data into ~/parketer-testdata (e.g. `just testdata --size 5GB`).
testdata *ARGS:
    cargo run --release -p gen-testdata -- {{ARGS}}

# Format the code.
fmt:
    cargo fmt --all

# Inspect a Parquet file: `just inspect info FILE`, `just inspect page FILE 3`, `just inspect bench FILE`.
inspect *ARGS:
    cargo run --release -q -p parketer-inspect -- {{ARGS}}

# Build dist/parketer-<version>-linux-x86_64.AppImage (in Ubuntu 22.04 via docker; --native: here).
appimage *ARGS:
    tools/package/appimage.sh {{ARGS}}

# Install the AppImage for this user (~/Applications, menu, icons, "Open with" for .parquet).
install-desktop *APPIMAGE:
    tools/package/install-desktop.sh {{APPIMAGE}}

# Remove what install-desktop put in place (settings are kept).
uninstall-desktop:
    tools/package/install-desktop.sh --uninstall
