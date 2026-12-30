#!/bin/sh
# agent-relay installer — one line:
#
#   curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
#
# POSIX sh, no sudo, no gh, no token. Everything lives in main(),
# invoked on the last line, so a truncated download is a parse error
# and executes nothing. Pin a version with RELAY_VERSION (e.g. 0.3.0;
# a leading v is tolerated): a pinned version without a package for
# this system fails rather than installing a different version, while
# unpinned installs fall back to the newest version that has one.
# The release base URL can be overridden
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

    # Version tags (`vX.Y.Z`) from stdin, newest first.
    ordena_versiones() {
        awk '{ tag = $0; v = tag; sub(/^v/, "", v); print v "\t" tag }' \
            | sort -t. -k1,1nr -k2,2nr -k3,3nr -k4,4nr -k5,5nr \
            | awk -F '\t' '{ print $2 }'
    }

    # Candidate tags for the fallback below, newest first: every `v*`
    # folder of a local mirror, the stable releases carrying $pkg on
    # GitHub, or the version folders a plain HTTP listing exposes.
    candidatos_con_paquete() {
        case "$base" in
            file://*)
                espejo="${base#file://}"
                for d in "$espejo"/download/v*; do
                    [ -d "$d" ] || continue
                    printf '%s\n' "${d##*/}"
                done | ordena_versiones
                ;;
            https://github.com/*)
                repo="${base#https://github.com/}"
                repo="${repo%/}"
                repo="${repo%/releases}"
                curl -fsSL -H 'Accept: application/vnd.github+json' \
                    "https://api.github.com/repos/$repo/releases?per_page=100" 2>/dev/null \
                | awk -v pkg="$pkg" '
                    /"tag_name":/ {
                        tag = $0
                        sub(/.*"tag_name": "/, "", tag)
                        sub(/".*/, "", tag)
                        saltar = 0
                        ultimo = ""
                    }
                    /"draft": true/ { saltar = 1 }
                    /"prerelease": true/ { saltar = 1 }
                    /"name": / {
                        nombre = $0
                        sub(/.*"name": "/, "", nombre)
                        sub(/".*/, "", nombre)
                        if (!saltar && nombre == pkg && tag != "" && tag != ultimo) {
                            print tag
                            ultimo = tag
                        }
                    }'
                ;;
            *)
                curl -fsSL "$base/download/" 2>/dev/null \
                    | grep -o 'v[0-9][0-9.]*[0-9]' \
                    | sort -u \
                    | ordena_versiones
                ;;
        esac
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
        die "$skill_dir is a git checkout; leaving it untouched (update it with: $skill_dir/bin/relay update)"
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
    # A release is published per system, so the latest one may carry no
    # package for this system yet. Unpinned, the install then says so
    # and takes the most recent version that does carry $pkg; pinned
    # with RELAY_VERSION it fails instead (the version never changes).
    base="${RELAY_RELEASE_BASE:-https://github.com/mcalza96/agent-relay/releases}"
    tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/relay-install.XXXXXX")

    if [ -n "${RELAY_VERSION:-}" ]; then
        version="${RELAY_VERSION#v}"
        url="$base/download/v$version/$pkg"
        curl -fsSL -o "$tmp_root/$pkg" "$url" \
            || die "RELAY_VERSION pins v$version, which has no package for this system ($pkg): download failed for $url; refusing to change the pinned version, nothing was installed (unset RELAY_VERSION to install the latest version that does carry $pkg)"
        curl -fsSL -o "$tmp_root/$pkg.sha256" "$url.sha256" \
            || die "RELAY_VERSION pins v$version, which has no complete package for this system ($pkg + .sha256): download failed for $url.sha256; refusing to change the pinned version, nothing was installed"
    elif curl -fsSL -o "$tmp_root/$pkg" "$base/latest/download/$pkg" \
        && curl -fsSL -o "$tmp_root/$pkg.sha256" "$base/latest/download/$pkg.sha256"; then
        url="$base/latest/download/$pkg"
    else
        printf 'install.sh: the latest release has no package for this system (%s) (or no complete package: missing its .sha256); looking for the most recent version that does\n' "$pkg" >&2
        url=""
        for tag in $(candidatos_con_paquete); do
            [ -n "$tag" ] || continue
            if curl -fsSL -o "$tmp_root/$pkg" "$base/download/$tag/$pkg" \
                && curl -fsSL -o "$tmp_root/$pkg.sha256" "$base/download/$tag/$pkg.sha256"; then
                url="$base/download/$tag/$pkg"
                printf 'install.sh: the most recent version with a package for this system is %s; installing that version instead of the latest\n' "$tag" >&2
                break
            fi
        done
        [ -n "$url" ] || die "no published version carries a package for this system ($pkg): the latest release has none and no earlier version does either; nothing was installed"
    fi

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
