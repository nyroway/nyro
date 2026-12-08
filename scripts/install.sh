#!/bin/sh
# Install the OpenLynx CLI on Linux or macOS.
# Set VERSION to X.Y.Z or vX.Y.Z, OPENLYNX_INSTALL_DIR to the destination,
# or DRY_RUN=1 to preview the download without installing.
set -eu

fail() { printf '%s\n' "$*" >&2; exit 1; }

case "${1:-}" in
    -h|--help)
        printf '%s\n' 'Install OpenLynx for the current user.' \
            '  curl -fsSL https://get.lemconn.com/openlynx.sh | sh' \
            'VERSION=X.Y.Z selects a release (default: latest).' \
            'OPENLYNX_INSTALL_DIR selects the directory (default: ~/.local/bin).' \
            'DRY_RUN=1 prints the download and install paths.'
        exit 0 ;;
    '') ;;
    *) fail "Unknown argument: $1" ;;
esac

case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) fail "Unsupported architecture: $(uname -m)" ;;
esac
case "$(uname -s)" in
    # The static Linux build also runs on distributions older than the build host.
    Linux) asset="openlynx-linux-$arch-musl" ;;
    Darwin) asset="openlynx-macos-$arch" ;;
    *) fail "Use install.sh on Linux or macOS, or install.ps1 on Windows." ;;
esac

base=https://github.com/lemconn/openlynx/releases
if [ -n "${VERSION:-}" ]; then
    tag=v${VERSION#v}
    expr "$tag" : 'v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*$' >/dev/null ||
        fail "VERSION must be X.Y.Z or vX.Y.Z"
    base="$base/download/$tag"
else
    base="$base/latest/download"
fi
install_dir=${OPENLYNX_INSTALL_DIR:-"$HOME/.local/bin"}
if [ "${DRY_RUN:-0}" = 1 ]; then
    printf 'Would verify %s/%s against %s/SHA256SUMS.txt and install %s/openlynx\n' \
        "$base" "$asset" "$base" "$install_dir"
    exit 0
fi

install_binary() {
    mkdir -p "$install_dir"
    [ ! -d "$install_dir/openlynx" ] || fail "Install destination is a directory: $install_dir/openlynx"
    stage=$(mktemp -d "$install_dir/.openlynx.XXXXXXXX")
    trap 'rm -rf "$stage"' 0
    trap 'exit 1' HUP INT TERM
    for file in SHA256SUMS.txt "$asset"; do
        curl -fsSL --retry 3 --proto '=https' --proto-redir '=https' -o "$stage/$file" "$base/$file"
    done
    expected=$(awk -v name="$asset" 'NF == 2 && $2 == name { print $1 }' "$stage/SHA256SUMS.txt")
    if command -v sha256sum >/dev/null 2>&1; then
        actual=$(sha256sum < "$stage/$asset")
    else
        actual=$(shasum -a 256 < "$stage/$asset")
    fi
    [ "$expected" = "${actual%% *}" ] || fail "SHA-256 verification failed for $asset"
    chmod 755 "$stage/$asset"
    mv -f "$stage/$asset" "$install_dir/openlynx"
    printf 'Installed OpenLynx at %s/openlynx\n' "$install_dir"
    case ":$PATH:" in
        *:"$install_dir":*) ;;
        *) printf 'Add %s to your PATH to run openlynx from any directory.\n' "$install_dir" ;;
    esac
}

# Start only after sh has read the complete installer from the pipe.
install_binary
