#!/usr/bin/env bash
#
# install.sh — build sifter from source and install (or remove) the binary.
#
# Usage:
#   ./install.sh install   [--system] [--no-build]
#   ./install.sh uninstall [--system]
#   ./install.sh --help
#
# Modes (standard local-from-source locations):
#   user (default) — binary in ~/.local/bin.
#   --system       — binary in /usr/local/bin. Requires root (run with sudo).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

info() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
install.sh — build sifter from source and install (or remove) the binary.

Usage:
  ./install.sh install   [--system] [--no-build]
  ./install.sh uninstall [--system]
  ./install.sh --help

Modes (standard local-from-source locations):
  user (default) — binary in ~/.local/bin.
  --system       — binary in /usr/local/bin. Requires root (run with sudo).

Options:
  --no-build   install the existing target/release/sifter without rebuilding.
EOF
    exit "${1:-0}"
}

# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------

COMMAND=""
SYSTEM=0
NO_BUILD=0

for arg in "$@"; do
    case "$arg" in
        install|uninstall) COMMAND="$arg" ;;
        --system)          SYSTEM=1 ;;
        --no-build)        NO_BUILD=1 ;;
        -h|--help)         usage 0 ;;
        *)                 die "unknown argument: $arg (see --help)" ;;
    esac
done

[ -n "$COMMAND" ] || usage 1

# ---------------------------------------------------------------------------
# Mode-dependent locations
# ---------------------------------------------------------------------------

if [ "$SYSTEM" -eq 1 ]; then
    [ "$(id -u)" -eq 0 ] || die "--system requires root; re-run with sudo"
    BINDIR="/usr/local/bin"
else
    BINDIR="$HOME/.local/bin"
fi

BIN="$BINDIR/sifter"

# ---------------------------------------------------------------------------
# install
# ---------------------------------------------------------------------------

do_install() {
    local src="$SCRIPT_DIR/target/release/sifter"

    if [ "$NO_BUILD" -eq 0 ]; then
        command -v cargo >/dev/null 2>&1 || die "cargo not found; install Rust or pass --no-build"
        info "Building sifter (release)"
        ( cd "$SCRIPT_DIR" && cargo build --release )
    fi
    [ -f "$src" ] || die "binary not found at $src (build it, or drop --no-build)"

    info "Installing binary → $BIN"
    install -Dm755 "$src" "$BIN"

    cat <<EOF

sifter installed. Try it:
  sifter organize --help
  sifter organize ~/DCIM ~/Pictures --dry-run -r
EOF
    if [ "$SYSTEM" -eq 0 ] && ! printf '%s' ":$PATH:" | grep -q ":$BINDIR:"; then
        warn "$BINDIR is not on your PATH; add it so you can run 'sifter'"
    fi
}

# ---------------------------------------------------------------------------
# uninstall
# ---------------------------------------------------------------------------

do_uninstall() {
    info "Removing binary → $BIN"
    rm -f "$BIN"
    echo
    echo "sifter uninstalled."
}

# ---------------------------------------------------------------------------

case "$COMMAND" in
    install)   do_install ;;
    uninstall) do_uninstall ;;
esac
