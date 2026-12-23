#!/usr/bin/env bash
# Builds inside the dev container. Default: the Windows exe into bin/.
#   --windows   Windows x86_64 exe (default when no platform flag is given)
#   --linux     Linux binary
#   --test      cargo test
#   --clippy    cargo clippy -D warnings for Linux and Windows targets
#   --wasm      cargo check of the core crate for wasm32-unknown-unknown
#   --full      fmt check + clippy + core wasm check + test + Windows exe
set -euo pipefail
cd "$(dirname "$0")"

build_windows=0
build_linux=0
run_test=0
run_clippy=0
run_fmt=0
run_wasm=0

for arg in "$@"; do
	case "$arg" in
		--windows) build_windows=1 ;;
		--linux) build_linux=1 ;;
		--test) run_test=1 ;;
		--clippy) run_clippy=1 ;;
		--wasm) run_wasm=1 ;;
		--full) build_windows=1; run_fmt=1; run_wasm=1; run_clippy=1; run_test=1 ;;
		*) echo "unknown flag: $arg" >&2; exit 2 ;;
	esac
done
if [ "$build_windows" = 0 ] && [ "$build_linux" = 0 ]; then
	build_windows=1
fi

win_target=x86_64-pc-windows-gnu
wasm_target=wasm32-unknown-unknown
target_dir=${CARGO_TARGET_DIR:-target}

SPIN_WHEEL_VERSION=${SPIN_WHEEL_VERSION:-$(git describe --tags --always --dirty 2>/dev/null || echo dev)}
export SPIN_WHEEL_VERSION
echo "Version: $SPIN_WHEEL_VERSION"

if [ "$run_fmt" = 1 ]; then
	echo "cargo fmt --check"
	cargo fmt --all --check
fi

if [ "$run_clippy" = 1 ]; then
	echo "cargo clippy (linux)"
	cargo clippy --locked --all-targets -- -D warnings
	echo "cargo clippy ($win_target)"
	cargo clippy --locked --all-targets --target "$win_target" -- -D warnings
fi

if [ "$run_wasm" = 1 ]; then
	echo "cargo check core ($wasm_target)"
	cargo check --locked -p spin-wheel-core --target "$wasm_target"
fi

if [ "$run_test" = 1 ]; then
	echo "cargo test"
	cargo test --locked
fi

mkdir -p bin

# Copy then rename, so a half-written binary never sits in bin/.
install_bin() { # install_bin <src> <name>
	cp "$1" "bin/.$2.tmp"
	mv -f "bin/.$2.tmp" "bin/$2"
}

if [ "$build_windows" = 1 ]; then
	echo "Building Windows ($win_target)..."
	cargo build --locked --release --target "$win_target" -p spin-wheel
	install_bin "$target_dir/$win_target/release/spin-wheel.exe" spin-wheel.exe
fi

if [ "$build_linux" = 1 ]; then
	echo "Building Linux..."
	cargo build --locked --release -p spin-wheel
	install_bin "$target_dir/release/spin-wheel" spin-wheel
fi

echo "Done."
ls -lh bin/
