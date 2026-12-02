#!/bin/sh
# Install quran-tty (the `qtty` command) on Linux, macOS or WSL.
#
#   curl -fsSL https://raw.githubusercontent.com/Zulaiy/quran-tty/main/install.sh | sh
#
# What it does:
#   1. gets the source and builds `qtty` with cargo (into cargo's bin folder);
#   2. builds the Quran database and fetches the mushaf page fonts into the
#      data folder (~/.local/share/quran-tty), unless they are already there.
#
# It needs: git, cargo (Rust, from https://rustup.rs), a C compiler, python3.
# It does not use sudo and writes nowhere outside your home folder.
#
# Options (after `sh -s --` when piping, e.g. `... | sh -s -- --uninstall`):
#   --no-data     install the command only
#   --uninstall   remove the command
#   --purge       with --uninstall: also remove the data and your saved state
#   --help
#
# Environment:
#   QTTY_REPO   where to clone from (default: the GitHub repository)
#   QTTY_REF    branch or tag to install (default: the default branch)
#   QTTY_SRC    use this existing checkout instead of cloning

set -eu

REPO_DEFAULT="https://github.com/Zulaiy/quran-tty"

say() { printf '%s\n' "$*"; }
step() { printf '\n==> %s\n' "$*"; }
die() {
    printf 'install: %s\n' "$*" >&2
    exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
    cat <<'USAGE'
Install quran-tty (the `qtty` command) on Linux, macOS or WSL.

  sh install.sh [--no-data]
  sh install.sh --uninstall [--purge]

  --no-data     install the command only
  --uninstall   remove the command
  --purge       with --uninstall: also remove the data and your saved state

Environment:
  QTTY_REPO   where to clone from (default: the GitHub repository)
  QTTY_REF    branch or tag to install (default: the default branch)
  QTTY_SRC    use this existing checkout instead of cloning
USAGE
}

data_dir() {
    if [ -n "${QURAN_TTY_DATA_DIR:-}" ]; then
        printf '%s\n' "$QURAN_TTY_DATA_DIR"
    elif [ -n "${XDG_DATA_HOME:-}" ]; then
        printf '%s\n' "$XDG_DATA_HOME/quran-tty"
    else
        printf '%s\n' "$HOME/.local/share/quran-tty"
    fi
}

config_dir() {
    if [ -n "${QURAN_TTY_CONFIG_DIR:-}" ]; then
        printf '%s\n' "$QURAN_TTY_CONFIG_DIR"
    elif [ -n "${XDG_CONFIG_HOME:-}" ]; then
        printf '%s\n' "$XDG_CONFIG_HOME/quran-tty"
    else
        printf '%s\n' "$HOME/.config/quran-tty"
    fi
}

bin_dir() {
    if [ -n "${CARGO_INSTALL_ROOT:-}" ]; then
        printf '%s\n' "$CARGO_INSTALL_ROOT/bin"
    else
        printf '%s\n' "${CARGO_HOME:-$HOME/.cargo}/bin"
    fi
}

# Remove a folder, but only one that is plainly quran-tty's own.
remove_dir() {
    case "$1" in
    */quran-tty | */quran-tty/) ;;
    *)
        say "    left alone (not named quran-tty): $1"
        return 0
        ;;
    esac
    if [ -d "$1" ]; then
        rm -rf -- "$1"
        say "    removed $1"
    else
        say "    not there: $1"
    fi
}

uninstall() {
    purge=$1
    step "Removing the qtty command"
    if have cargo && cargo uninstall quran-tty >/dev/null 2>&1; then
        say "    removed $(bin_dir)/qtty"
    elif [ -f "$(bin_dir)/qtty" ]; then
        rm -f -- "$(bin_dir)/qtty"
        say "    removed $(bin_dir)/qtty"
    else
        say "    not installed"
    fi
    if [ "$purge" = 1 ]; then
        step "Removing the data and your saved state"
        remove_dir "$(data_dir)"
        remove_dir "$(config_dir)"
    else
        say
        say "The data ($(data_dir)) and your saved state ($(config_dir)) were kept."
        say "Add --purge to remove them too."
    fi
}

main() {
    want_data=1
    do_uninstall=0
    purge=0
    for arg in "$@"; do
        case "$arg" in
        --no-data) want_data=0 ;;
        --uninstall) do_uninstall=1 ;;
        --purge) purge=1 ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option $arg (try --help)" ;;
        esac
    done
    [ -n "${HOME:-}" ] || die "HOME is not set"

    if [ "$do_uninstall" = 1 ]; then
        uninstall "$purge"
        exit 0
    fi
    [ "$purge" = 0 ] || die "--purge goes with --uninstall"

    step "Checking what is needed"
    have cargo || die "cargo not found. Install Rust from https://rustup.rs and run this again."
    have cc || have gcc || have clang || die "no C compiler found (install gcc or clang; on Debian/Ubuntu: sudo apt install build-essential)"
    data=$(data_dir)
    need_data=0
    if [ "$want_data" = 1 ] && [ ! -f "$data/quran-tty.db" ]; then
        need_data=1
        have python3 || die "python3 not found; it builds the Quran database (or run with --no-data)"
    fi
    say "    cargo: $(cargo --version)"

    # The source: a checkout you point at, or a fresh shallow clone that is
    # removed again at the end.
    tmp=""
    cleanup() { [ -z "$tmp" ] || rm -rf -- "$tmp"; }
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    if [ -n "${QTTY_SRC:-}" ]; then
        src=$QTTY_SRC
        [ -f "$src/crates/quran-tty/Cargo.toml" ] || die "QTTY_SRC=$src is not a quran-tty checkout"
        say "    source: $src"
    else
        have git || die "git not found"
        repo=${QTTY_REPO:-$REPO_DEFAULT}
        tmp=$(mktemp -d "${TMPDIR:-/tmp}/quran-tty-install.XXXXXX")
        src=$tmp/quran-tty
        step "Getting the source from $repo"
        if [ -n "${QTTY_REF:-}" ]; then
            git clone --quiet --depth 1 --branch "$QTTY_REF" -- "$repo" "$src"
        else
            git clone --quiet --depth 1 -- "$repo" "$src"
        fi || die "could not clone $repo (a private repository needs your GitHub sign-in set up for git)"
    fi

    step "Building qtty (a few minutes the first time)"
    cargo install --path "$src/crates/quran-tty" --locked --force
    bin=$(bin_dir)/qtty
    [ -x "$bin" ] || die "cargo finished but $bin is not there"

    if [ "$want_data" = 0 ]; then
        say
        say "Installed $bin, without data: it will draw with the built-in font"
        say "until a database is in $data."
    else
        if [ "$need_data" = 1 ]; then
            step "Building the Quran database (about 3 minutes, from quran.com and others)"
            # Standard library only; -I keeps Python from loading anything
            # from the current folder.
            python3 -I "$src/scripts/fetch_extras.py" --root "$src"
            python3 -I "$src/scripts/build_db.py" --root "$src" all
            [ -f "$src/data/quran-tty.db" ] || die "the database was not built"
            mkdir -p "$data"
            cp "$src/data/quran-tty.db" "$data/quran-tty.db.part"
            mv "$data/quran-tty.db.part" "$data/quran-tty.db"
            [ ! -f "$src/data/SOURCES.md" ] || cp "$src/data/SOURCES.md" "$data/"
            if [ -d "$src/data/fonts" ]; then
                mkdir -p "$data/fonts"
                cp -R "$src/data/fonts/." "$data/fonts/"
            fi
        else
            say
            say "The database is already in $data; keeping it."
        fi
        step "Checking the mushaf page fonts"
        QURAN_TTY_DATA_DIR=$data "$bin" setup
    fi

    step "Done"
    say "    command: $bin"
    [ "$want_data" = 0 ] || say "    data:    $data"
    case ":$PATH:" in
    *":$(bin_dir):"*) ;;
    *)
        say
        say "$(bin_dir) is not on your PATH. Add this line to your shell profile:"
        say "    export PATH=\"$(bin_dir):\$PATH\""
        ;;
    esac
    say
    say "Run it in a terminal with kitty graphics (kitty, WezTerm, Ghostty, Konsole):"
    say "    qtty            read"
    say "    qtty doctor     check the terminal and the data"
    say "    qtty setup recite   optional: follow your own recitation (needs Node.js)"
}

main "$@"
