# Keeps Rust and everything it downloads inside this folder. Usage: source env.sh
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]:-${(%):-%x}}")" && pwd)"
export CARGO_HOME="$ROOT/.tools/cargo" RUSTUP_HOME="$ROOT/.tools/rustup" CARGO_TARGET_DIR="$ROOT/target"
export PATH="$CARGO_HOME/bin:$PATH"
