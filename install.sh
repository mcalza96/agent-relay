#!/bin/sh
# agent-relay installer — one line:
#
#   curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
#
# POSIX sh, no sudo, no gh, no token. Everything lives in main(),
# invoked on the last line, so a truncated download is a parse error
# and executes nothing. Pin a version with RELAY_VERSION (e.g. 0.3.0;
# a leading v is tolerated). The release base URL can be overridden
# with RELAY_RELEASE_BASE (used by the tests to serve a fake release).
# On Windows (experimental) the PowerShell installer does the install.

main() {
    set -eu

    tmp_root=""
    stage=""

    cleanup() {
        if [ -n "$tmp_root" ] && [ -d "$tmp_root" ]; then
            rm -rf "$tmp_root"
        fi
        if [ -n "$stage" ] && [ -d "$stage" ]; then
            rm -rf "$stage"
        fi
    }
    # A signal must end the install (nonzero), not merely clean up
    # around a script that keeps going.
    on_signal() {
        printf 'install.sh: interrupted (%s); cleaning up temporary files\n' "$1" >&2
        cleanup
        exit "$2"
    }
    trap cleanup 0
    trap 'on_signal HUP 129' HUP
    trap 'on_signal INT 130' INT
    trap 'on_signal TERM 143' TERM

    die() {
        printf 'install.sh: %s\n' "$1" >&2
        exit 1
    }

    command -v curl >/dev/null 2>&1 || die "curl is required but was not found in PATH"
    command -v tar >/dev/null 2>&1 || die "tar is required but was not found in PATH"

    # --- platform (before writing anything) ---------------------------
    os=$(uname -s)
    arch=$(uname -m)
    case "$os" in
        Darwin)
            pkg="relay-macos-universal.tar.gz"
            ;;
        Linux)
            case "$arch" in
                x86_64|amd64)
                    pkg="relay-linux-x86_64.tar.gz"
                    ;;
                *)
                    die "no package for Linux on $arch (only x86_64 is published)"
                    ;;
            esac
            ;;
        *MINGW*|*MSYS*|*CYGWIN*)
            die "Windows is experimental; install from PowerShell instead: irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex"
            ;;
        *)
            die "unsupported platform: $os on $arch (macOS and Linux x86_64 only; Windows is not supported)"
            ;;
    esac

    # --- refuse to touch an existing installation ---------------------
    skill_dir="$HOME/.agents/skills/agent-relay"
    if [ -e "$skill_dir/.git" ]; then
        die "$skill_dir is a git checkout; leaving it untouched (update it with git pull)"
    fi
    if [ -e "$skill_dir/bin/relay" ]; then
        # A first run can stop between moving the skill in and linking
        # it; a rerun must repair a missing or broken entry instead of
        # reporting a healthy install that `relay update` cannot fix.
        entry="$HOME/.local/bin/relay"
        target="$skill_dir/bin/relay"
        if [ -L "$entry" ] && [ ! -e "$entry" ]; then
            mkdir -p "$HOME/.local/bin"
            ln -sfn "$target" "$entry"
            printf 'install.sh: replaced the broken entry link %s -> %s\n' "$entry" "$target" >&2
        elif [ ! -e "$entry" ] && [ ! -L "$entry" ]; then
            mkdir -p "$HOME/.local/bin"
            ln -s "$target" "$entry"
            printf 'install.sh: recreated the missing entry link %s -> %s\n' "$entry" "$target" >&2
        elif [ -L "$entry" ] && [ "$(readlink "$entry")" = "$target" ]; then
            :
        else
            printf 'install.sh: %s already exists and does not point to %s; leaving it untouched\n' "$entry" "$target" >&2
        fi
        printf 'install.sh: agent-relay is already installed from a package at %s\n' "$skill_dir" >&2
        printf 'install.sh: run `relay update` to upgrade it.\n' >&2
        exit 0
    fi
    if [ -e "$skill_dir" ] || [ -L "$skill_dir" ]; then
        die "$skill_dir already exists and is not a package install; leaving it untouched"
    fi
    # A dangling pre-rename skill link pointing at $skill_dir is fine:
    # installing the folder again makes it resolve.

    # --- download + checksum (before touching anything) ---------------
    base="${RELAY_RELEASE_BASE:-https://github.com/mcalza96/agent-relay/releases}"
    if [ -n "${RELAY_VERSION:-}" ]; then
        version="${RELAY_VERSION#v}"
        url="$base/download/v$version/$pkg"
    else
        url="$base/latest/download/$pkg"
    fi

    tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/relay-install.XXXXXX")
    curl -fsSL -o "$tmp_root/$pkg" "$url" || die "download failed: $url"
    curl -fsSL -o "$tmp_root/$pkg.sha256" "$url.sha256" || die "download failed: $url.sha256"

    expected=$(awk '{print $1; exit}' "$tmp_root/$pkg.sha256")
    if command -v sha256sum >/dev/null 2>&1; then
        actual=$(sha256sum "$tmp_root/$pkg" | awk '{print $1}')
    elif command -v shasum >/dev/null 2>&1; then
        actual=$(shasum -a 256 "$tmp_root/$pkg" | awk '{print $1}')
    else
        die "no sha256 tool found (need sha256sum or shasum)"
    fi
    if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
        die "checksum mismatch for $pkg; nothing was installed"
    fi

    # --- extract to a staging dir next to the target, then one move ---
    parent="$HOME/.agents/skills"
    mkdir -p "$parent" "$HOME/.local/bin"
    stage=$(mktemp -d "$parent/.relay-install.XXXXXX")
    tar -xzf "$tmp_root/$pkg" -C "$stage" || die "could not extract $pkg"
    if [ ! -f "$stage/bin/relay" ]; then
        die "package $pkg has no bin/relay; nothing was installed"
    fi
    "$stage/bin/relay" --version >/dev/null 2>&1 || die "bin/relay in $pkg does not run on this machine; nothing was installed"
    mv "$stage" "$skill_dir"
    stage=""

    ln -sfn "$skill_dir/bin/relay" "$HOME/.local/bin/relay"

    # --- report ---------------------------------------------------------
    installed_version=$("$skill_dir/bin/relay" --version 2>/dev/null || printf 'unknown')
    printf 'Installed agent-relay (%s) at %s\n' "$installed_version" "$skill_dir"

    case ":${PATH:-}:" in
        *":$HOME/.local/bin:"*)
            ;;
        *)
            printf 'Add this line to your shell startup file so `relay` is on your PATH:\n' >&2
            printf '  export PATH="%s/.local/bin:$PATH"\n' "$HOME" >&2
            ;;
    esac

    printf 'Next step: relay setup\n'
}

main "$@"
