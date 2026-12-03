#!/bin/sh
# Install quran-tty (the `qtty` command) on Linux, macOS or WSL.
#
#   curl -fsSL https://raw.githubusercontent.com/Zulaiy/quran-tty/main/install.sh | sh
#
# What it does:
#   1. installs what is missing to build it: a C compiler, git and Python 3
#      through your package manager (it shows the command and asks before
#      running it with sudo), and Rust through rustup into your home folder;
#   2. gets the source and builds `qtty` with cargo (into cargo's bin folder);
#   3. builds the Quran database and fetches the mushaf page fonts into the
#      data folder (~/.local/share/quran-tty), unless they are already there;
#   4. on WSL, checks that Windows Terminal is new enough to show the pages
#      sharply (1.22 or later, for sixel images) and says how to update it;
#   5. if you ask for them, sets up the optional features:
#        --audio    listening to a reciter (a player, on Linux)
#        --recite   following your own recitation (the recogniser and its
#                   model, about 110 MB; a recorder, on Linux; and Node.js
#                   in the data folder, about 200 MB, when the system has
#                   none new enough)
#
# Apart from the package-manager step it does not use sudo and writes nowhere
# outside your home folder.
#
# Options (after `sh -s --` when piping, e.g. `... | sh -s -- --all --yes`):
#   --audio       also set up listening
#   --recite      also set up reciting
#   --all         both
#   --yes, -y     do not ask: run the package-manager command, skip the
#                 questions about optional features
#   --no-sudo     never run the package manager: print the command and stop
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
# Reciting needs Node.js 20.12 or newer. When the system has none, the
# newest release of this line is put in the data folder.
NODE_LINE="latest-v22.x"
NODE_DIST="${QTTY_NODE_DIST:-https://nodejs.org/dist}"
RUSTUP_URL="https://sh.rustup.rs"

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

  sh install.sh [--audio] [--recite] [--all] [--yes] [--no-sudo] [--no-data]
  sh install.sh --uninstall [--purge]

  --audio       also set up listening to a reciter
  --recite      also set up following your own recitation (110 to 310 MB)
  --all         both
  --yes, -y     do not ask before running the package manager
  --no-sudo     never run the package manager: print the command and stop
  --no-data     install the command only
  --uninstall   remove the command
  --purge       with --uninstall: also remove the data and your saved state

Missing tools are installed for you: a C compiler, git and Python 3 through
your package manager (shown first, run with sudo only if you agree), Rust
through rustup, and for --recite a Node.js in quran-tty's data folder.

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

# -- asking -------------------------------------------------------------------

# Whether there is a person to ask. Under `curl ... | sh` the script's own
# input is the script, so questions go to the terminal directly.
can_ask() {
    [ "${QTTY_NO_TTY:-}" != 1 ] && (: </dev/tty) 2>/dev/null && (: >/dev/tty) 2>/dev/null
}

# ask QUESTION: succeeds on yes. `default_yes` (y or n) is what an empty
# answer means.
ask() {
    if [ "$default_yes" = y ]; then hint="[Y/n]"; else hint="[y/N]"; fi
    printf '%s %s ' "$1" "$hint" >/dev/tty
    answer=""
    read -r answer </dev/tty || answer=""
    case "$answer" in
    [Yy]*) return 0 ;;
    [Nn]*) return 1 ;;
    *) [ "$default_yes" = y ] ;;
    esac
}

# -- system packages ----------------------------------------------------------

package_manager() {
    if [ "$(uname -s)" = Darwin ]; then
        if have brew; then echo brew; else echo none; fi
    elif have apt-get; then
        echo apt
    elif have dnf; then
        echo dnf
    elif have pacman; then
        echo pacman
    elif have zypper; then
        echo zypper
    else
        echo none
    fi
}

# packages_for MANAGER NEED: the package names that provide a need.
packages_for() {
    case "$1:$2" in
    apt:cc) echo "build-essential" ;;
    apt:git) echo "git" ;;
    apt:python) echo "python3" ;;
    apt:curl) echo "curl ca-certificates" ;;
    apt:player) echo "mpv" ;;
    apt:recorder) echo "pulseaudio-utils" ;;
    dnf:cc | zypper:cc) echo "gcc" ;;
    dnf:git | zypper:git | pacman:git | brew:git) echo "git" ;;
    dnf:python | zypper:python) echo "python3" ;;
    dnf:curl | zypper:curl | pacman:curl | brew:curl) echo "curl" ;;
    dnf:player | zypper:player | pacman:player) echo "mpv" ;;
    dnf:recorder | zypper:recorder) echo "pulseaudio-utils" ;;
    pacman:cc) echo "base-devel" ;;
    pacman:python | brew:python) echo "python" ;;
    pacman:recorder) echo "libpulse" ;;
    *) echo "" ;;
    esac
}

install_command() {
    manager=$1
    shift
    case "$manager" in
    apt) echo "apt-get update && ${SUDO}apt-get install -y $*" ;;
    dnf) echo "dnf install -y $*" ;;
    pacman) echo "pacman -S --needed --noconfirm $*" ;;
    zypper) echo "zypper install -y $*" ;;
    brew) echo "brew install $*" ;;
    esac
}

what_is() {
    case "$1" in
    cc) echo "a C compiler" ;;
    git) echo "git" ;;
    python) echo "Python 3" ;;
    curl) echo "curl" ;;
    player) echo "an audio player (mpv)" ;;
    recorder) echo "a recorder for the microphone (parec)" ;;
    esac
}

# install_system NEED...: get the missing system tools through the package
# manager, asking first.
install_system() {
    manager=$(package_manager)
    names=""
    packages=""
    for need in "$@"; do
        names="$names${names:+, }$(what_is "$need")"
        found=$(packages_for "$manager" "$need")
        if [ -z "$found" ]; then
            if [ "$(uname -s)" = Darwin ] && [ "$need" = cc ]; then
                die "no C compiler. Run: xcode-select --install   then run this again."
            fi
            die "missing: $(what_is "$need"). Install it with your system's package manager and run this again."
        fi
        packages="$packages${packages:+ }$found"
    done
    say "    missing: $names"

    # Homebrew runs as you; the others need root.
    SUDO=""
    if [ "$manager" != brew ] && [ "$(id -u)" != 0 ]; then
        SUDO="sudo "
    fi
    command=$(install_command "$manager" "$packages")
    command="$SUDO$command"
    say "    to install them:"
    say "        $command"
    if [ "$no_sudo" = 1 ]; then
        die "run that command, then run this installer again (--no-sudo was given)"
    fi
    if [ -n "$SUDO" ] && ! have sudo; then
        die "sudo is not available. Run that command as root, then run this installer again."
    fi
    if [ "$assume_yes" != 1 ]; then
        can_ask || die "nobody to ask. Run that command yourself, or run this installer with --yes."
        default_yes=y
        ask "    Run it now?" || die "stopped. Run that command yourself, then run this installer again."
    fi
    sh -c "$command" || die "the package manager failed (see above)"
}

# -- Rust ---------------------------------------------------------------------

ensure_cargo() {
    if have cargo; then
        return 0
    fi
    # Installed before, but this shell has not picked it up.
    cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
    if [ ! -x "$cargo_bin/cargo" ]; then
        step "Installing Rust with rustup (into your home folder, no sudo)"
        say "    from $RUSTUP_URL"
        curl --proto '=https' --tlsv1.2 -sSf "$RUSTUP_URL" | sh -s -- -y --profile minimal ||
            die "rustup failed (see above). Install Rust from https://rustup.rs and run this again."
        rust_installed=1
    fi
    PATH="$cargo_bin:$PATH"
    export PATH
    have cargo || die "Rust was installed but cargo is still not found in $cargo_bin"
}

# -- Node.js, for reciting ----------------------------------------------------

# node_ok PATH: whether that node is 20.12 or newer.
node_ok() {
    version=$("$1" --version 2>/dev/null) || return 1
    version=${version#v}
    major=${version%%.*}
    rest=${version#*.}
    minor=${rest%%.*}
    case "$major$minor" in
    '' | *[!0-9]*) return 1 ;;
    esac
    [ "$major" -gt 20 ] || { [ "$major" -eq 20 ] && [ "$minor" -ge 12 ]; }
}

sha256_of() {
    if have sha256sum; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif have shasum; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        die "neither sha256sum nor shasum found; cannot check the Node.js download"
    fi
}

# fetch_node DIR: download the official Node.js for this machine, check it
# against the published checksum and unpack it into DIR.
fetch_node() {
    target=$1
    case "$(uname -s):$(uname -m)" in
    Linux:x86_64) platform=linux-x64 ;;
    Linux:aarch64 | Linux:arm64) platform=linux-arm64 ;;
    Darwin:arm64) platform=darwin-arm64 ;;
    Darwin:x86_64) platform=darwin-x64 ;;
    *) die "no Node.js download for $(uname -s) $(uname -m); install Node.js 20.12 or newer yourself" ;;
    esac
    work=$(mktemp -d "${TMPDIR:-/tmp}/quran-tty-node.XXXXXX")
    node_work=$work
    curl -fsSL "$NODE_DIST/$NODE_LINE/SHASUMS256.txt" -o "$work/SHASUMS256.txt" ||
        die "could not reach $NODE_DIST"
    # A line is "<sha256>  node-v22.1.0-linux-x64.tar.gz".
    line=$(grep -E "^[0-9a-f]{64}  node-v[0-9.]+-$platform\.tar\.gz\$" "$work/SHASUMS256.txt" | head -n 1) || true
    [ -n "$line" ] || die "the Node.js release list has no $platform build"
    want=${line%% *}
    file=${line##* }
    say "    $file"
    curl -fSL --progress-bar "$NODE_DIST/$NODE_LINE/$file" -o "$work/$file" || die "the Node.js download failed"
    got=$(sha256_of "$work/$file")
    [ "$got" = "$want" ] || die "the Node.js download does not match its published checksum; nothing was installed"
    rm -rf -- "$target.part"
    mkdir -p "$target.part"
    tar -xzf "$work/$file" -C "$target.part" --strip-components=1 || die "could not unpack Node.js"
    [ -f "$target.part/bin/node" ] || die "the Node.js archive has no bin/node"
    rm -rf -- "$target"
    mv "$target.part" "$target"
    rm -rf -- "$work"
    node_work=""
}

# ensure_node DATA: a Node.js qtty can use, on PATH or in the data folder.
ensure_node() {
    own="$1/node/bin/node"
    if have node && node_ok "$(command -v node)"; then
        say "    Node.js: $(command -v node) ($(node --version))"
    elif [ -x "$own" ] && node_ok "$own"; then
        say "    Node.js: $own (quran-tty's own)"
    else
        if have node; then
            say "    Node.js on this system is $(node --version 2>/dev/null || echo unusable); reciting needs 20.12 or newer."
        fi
        say "    Fetching Node.js into $1/node (for quran-tty only; your system is not changed)"
        fetch_node "$1/node"
    fi
}

# -- the terminal -------------------------------------------------------------

# version_at_least VERSION MAJOR MINOR: whether a dotted version is at least
# MAJOR.MINOR.
version_at_least() {
    major=${1%%.*}
    rest=${1#*.}
    minor=${rest%%.*}
    case "$major$minor" in
    '' | *[!0-9]*) return 1 ;;
    esac
    [ "$major" -gt "$2" ] || { [ "$major" -eq "$2" ] && [ "$minor" -ge "$3" ]; }
}

is_wsl() {
    [ -n "${WSL_DISTRO_NAME:-}" ] || grep -qi microsoft /proc/version 2>/dev/null
}

# Under WSL, the versions of Windows Terminal installed on the Windows side,
# one a line (stable and preview may both be there). Empty when Windows
# cannot be asked.
windows_terminal_versions() {
    have powershell.exe || return 0
    powershell.exe -NoProfile -NonInteractive -Command \
        "Get-AppxPackage -Name 'Microsoft.WindowsTerminal*' | ForEach-Object { \$_.Version }" 2>/dev/null |
        tr -d '\r' | grep -E '^[0-9]+\.[0-9]+' || true
}

# check_terminal: say whether the terminal will show the pages sharply.
# Windows Terminal draws sixel images from 1.22 on; older ones fall back to
# coarse blocks. Nothing is changed: updating Windows Terminal from inside it
# would close the window this installer runs in.
check_terminal() {
    is_wsl || return 0
    step "Checking Windows Terminal"
    versions=$(windows_terminal_versions)
    if [ -z "$versions" ]; then
        if [ -n "${WT_SESSION:-}" ]; then
            say "    could not ask Windows which version is installed."
            terminal_note="Windows Terminal shows sharp pages from version 1.22 (Settings → About)."
        fi
        return 0
    fi
    newest=$(printf '%s\n' "$versions" | sort -t . -k 1,1n -k 2,2n | tail -n 1)
    if version_at_least "$newest" 1 22; then
        say "    Windows Terminal $newest: sharp pages (sixel images)"
    else
        say "    Windows Terminal $newest: too old for sharp pages; qtty will draw coarse blocks."
        terminal_note="Update Windows Terminal to 1.22 or later for sharp pages, after this window is closed:
        winget upgrade --id Microsoft.WindowsTerminal --exact
    (in PowerShell or cmd), or from the Microsoft Store. WezTerm works too."
    fi
}

# -- removing -----------------------------------------------------------------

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
    [ -x "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" ] && PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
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
    say
    say "Rust and any system packages this installer added were left in place;"
    say "other programs may use them."
}

# -- installing ---------------------------------------------------------------

main() {
    want_data=1
    want_audio=0
    want_recite=0
    features_given=0
    assume_yes=0
    no_sudo=0
    do_uninstall=0
    purge=0
    rust_installed=0
    node_work=""
    terminal_note=""
    for arg in "$@"; do
        case "$arg" in
        --no-data) want_data=0 ;;
        --audio) want_audio=1 features_given=1 ;;
        --recite) want_recite=1 features_given=1 ;;
        --all) want_audio=1 want_recite=1 features_given=1 ;;
        -y | --yes) assume_yes=1 ;;
        --no-sudo) no_sudo=1 ;;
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
    [ "$want_recite" = 0 ] || [ "$want_data" = 1 ] || die "--recite needs the data; leave out --no-data"

    # The optional features: by flag, or by asking when someone is there.
    if [ "$features_given" = 0 ] && [ "$assume_yes" = 0 ] && [ "$want_data" = 1 ] && can_ask; then
        say
        say "Two optional features can be set up now or later:"
        default_yes=n
        if ask "  Listening to a reciter?"; then want_audio=1; fi
        if ask "  Following your own recitation (110 to 310 MB)?"; then want_recite=1; fi
    fi

    step "Checking what is needed"
    os=$(uname -s)
    data=$(data_dir)
    need_data=0
    if [ "$want_data" = 1 ] && [ ! -f "$data/quran-tty.db" ]; then
        need_data=1
    fi
    cargo_there=0
    if have cargo || [ -x "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" ]; then cargo_there=1; fi
    node_there=0
    if { have node && node_ok "$(command -v node)"; } || { [ -x "$data/node/bin/node" ] && node_ok "$data/node/bin/node"; }; then
        node_there=1
    fi

    missing=""
    if [ "$os" = Darwin ]; then
        # /usr/bin/cc exists on every Mac; it only works once the command
        # line tools are installed.
        xcode-select -p >/dev/null 2>&1 || missing="$missing cc"
    else
        have cc || have gcc || have clang || missing="$missing cc"
    fi
    if [ -z "${QTTY_SRC:-}" ]; then have git || missing="$missing git"; fi
    if [ "$need_data" = 1 ]; then have python3 || missing="$missing python"; fi
    # curl fetches rustup and Node.js; not needed when both are here.
    if [ "$cargo_there" = 0 ] || { [ "$want_recite" = 1 ] && [ "$node_there" = 0 ]; }; then
        have curl || missing="$missing curl"
    fi
    # On macOS quran-tty plays and records through the system itself.
    if [ "$os" != Darwin ]; then
        if [ "$want_audio" = 1 ]; then have mpv || have ffplay || missing="$missing player"; fi
        if [ "$want_recite" = 1 ]; then have parec || have arecord || have ffmpeg || missing="$missing recorder"; fi
    fi
    if [ -n "$missing" ]; then
        # shellcheck disable=SC2086 # a list of words, split on purpose
        install_system $missing
    fi
    ensure_cargo
    say "    cargo: $(cargo --version)"

    # The source: a checkout you point at, or a fresh shallow clone that is
    # removed again at the end.
    tmp=""
    cleanup() {
        [ -z "$tmp" ] || rm -rf -- "$tmp"
        [ -z "$node_work" ] || rm -rf -- "$node_work"
    }
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    if [ -n "${QTTY_SRC:-}" ]; then
        src=$QTTY_SRC
        [ -f "$src/crates/quran-tty/Cargo.toml" ] || die "QTTY_SRC=$src is not a quran-tty checkout"
        say "    source: $src"
    else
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

    check_terminal

    recite_ready=0
    if [ "$want_recite" = 1 ]; then
        step "Setting up reciting"
        ensure_node "$data"
        if QURAN_TTY_DATA_DIR=$data "$bin" setup recite; then
            recite_ready=1
        else
            say
            say "Reciting is not ready (see above). Everything else is installed;"
            say "run \`qtty setup recite\` to try that part again."
        fi
    fi

    step "Done"
    say "    command: $bin"
    [ "$want_data" = 0 ] || say "    data:    $data"
    if [ "$want_audio" = 1 ]; then say "    listening: ready (space plays the selected ayah)"; fi
    if [ "$recite_ready" = 1 ]; then say "    reciting:  ready (press r and recite)"; fi
    path_note=0
    case ":$PATH:" in
    *":$(bin_dir):"*) ;;
    *) path_note=1 ;;
    esac
    if [ "$rust_installed" = 1 ] || [ "$path_note" = 1 ]; then
        say
        say "Open a new terminal so \`qtty\` is found, or add this line to your shell profile:"
        say "    export PATH=\"$(bin_dir):\$PATH\""
    fi
    if [ -n "$terminal_note" ]; then
        say
        say "$terminal_note"
    fi
    say
    say "Run it in a terminal that shows images: kitty, WezTerm, Ghostty or Konsole"
    say "(kitty graphics), or Windows Terminal 1.22 or later (sixel). Elsewhere it"
    say "draws coarse blocks. Click, or use the keys (? lists them)."
    say "    qtty            read"
    say "    qtty doctor     check the terminal and the data"
    if [ "$want_recite" = 0 ]; then
        say "    qtty setup recite   optional: follow your own recitation (needs Node.js)"
    fi
}

main "$@"
