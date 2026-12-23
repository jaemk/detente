#!/usr/bin/env sh
# detente installer: download the release binary for this platform and drop it on PATH.
#
#   curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh
#
# Honors:
#   DETENTE_VERSION       version to install (e.g. 0.14.0); default: latest release
#   DETENTE_INSTALL_DIR   install directory; default: ~/.local/bin
set -eu

REPO="jaemk/detente"
INSTALL_DIR="${DETENTE_INSTALL_DIR:-$HOME/.local/bin}"

err() {
	echo "detente-install: $*" >&2
	exit 1
}

CONNECT_TIMEOUT=15
MAX_TIME=600

# fetch <url> <dest-file>, with curl or wget, whichever exists.
fetch() {
	if command -v curl >/dev/null 2>&1; then
		curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL \
			--connect-timeout "$CONNECT_TIMEOUT" --max-time "$MAX_TIME" "$1" -o "$2"
	elif command -v wget >/dev/null 2>&1; then
		wget --https-only --tries=1 --timeout="$CONNECT_TIMEOUT" -qO "$2" "$1"
	else
		err "need curl or wget on PATH"
	fi
}

# Map uname to a release target triple.
os="$(uname -s)"
arch="$(uname -m)"
case "$os" in
Linux) os_part="unknown-linux-gnu" ;;
Darwin) os_part="apple-darwin" ;;
*) err "unsupported OS: $os (detente runs on macOS and Linux)" ;;
esac
case "$arch" in
x86_64 | amd64) arch_part="x86_64" ;;
aarch64 | arm64) arch_part="aarch64" ;;
*) err "unsupported architecture: $arch" ;;
esac
target="${arch_part}-${os_part}"

tmp="$(mktemp -d)"
staged=""
trap 'rm -rf "$tmp"; if [ -n "$staged" ]; then rm -f "$staged"; fi' EXIT
# dash skips the EXIT trap when a signal kills the shell; exit instead.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Resolve the version: explicit DETENTE_VERSION, else the latest release tag.
version="${DETENTE_VERSION:-}"
if [ -z "$version" ]; then
	fetch "https://api.github.com/repos/${REPO}/releases/latest" "$tmp/latest.json" ||
		err "could not look up the latest release; set DETENTE_VERSION"
	version="$(awk -F'"' '/"tag_name"/ { for (i = 2; i < NF; i++) if ($i == "tag_name") { print $(i + 2); exit } }' "$tmp/latest.json")"
	[ -n "$version" ] || err "could not determine the latest release; set DETENTE_VERSION"
fi
version="${version#v}"
# The version becomes part of a URL and of a local path, so it has a release
# tag's characters and nothing else.
case "$version" in
"" | *[!0-9A-Za-z.+-]* | .* | *..* | -*)
	err "invalid version: ${version} (expected e.g. 0.14.0)"
	;;
esac

asset="detente-${version}-${target}.tar.gz"
base="https://github.com/${REPO}/releases/download/v${version}"

echo "detente-install: downloading ${asset}"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || err "download failed: $base/SHA256SUMS"
fetch "$base/$asset" "$tmp/$asset" || err "download failed: $base/$asset"

# Verify the archive against the published checksums. awk compares the filename
# field exactly, so a similar asset name can never match.
expected="$(awk -v f="$asset" '$2 == f { print $1 }' "$tmp/SHA256SUMS")"
[ -n "$expected" ] || err "SHA256SUMS has no entry for ${asset}"
if command -v sha256sum >/dev/null 2>&1; then
	actual="$(sha256sum "$tmp/$asset" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
	actual="$(shasum -a 256 "$tmp/$asset" | awk '{ print $1 }')"
else
	err "need sha256sum or shasum to verify the download; install one and retry"
fi
[ "$expected" = "$actual" ] || err "checksum mismatch for ${asset}: expected ${expected}, got ${actual}"
echo "detente-install: checksum OK"

# Check the build provenance attestation when `gh` is available. It never fails
# the install: `gh` may be signed out or offline.
if command -v gh >/dev/null 2>&1; then
	if gh attestation verify "$tmp/$asset" --repo "$REPO" >/dev/null 2>&1; then
		echo "detente-install: build provenance verified"
	else
		echo "detente-install: build provenance could not be verified (continuing)" >&2
	fi
fi

tar -xzf "$tmp/$asset" -C "$tmp" || err "could not extract $asset"
[ -f "$tmp/detente" ] || err "archive did not contain a 'detente' binary"

mkdir -p "$INSTALL_DIR" || err "could not create install directory: ${INSTALL_DIR}"
destination="$INSTALL_DIR/detente"
[ ! -d "$destination" ] || err "${destination} is a directory; refusing to install"
# Stage beside the destination so the final rename is on the same filesystem.
# Never copy through an existing command symlink or truncate the old executable.
staged="$(mktemp "$INSTALL_DIR/.detente.XXXXXX")" || err "could not create temporary file in ${INSTALL_DIR}"
if ! { cp "$tmp/detente" "$staged" && chmod 0755 "$staged"; } 2>/dev/null; then
	err "could not write to ${INSTALL_DIR}; check permissions or set DETENTE_INSTALL_DIR to a writable directory"
fi

# The binary links the system's libraries. One that cannot start here must not
# replace one that does.
if ! "$staged" --version >/dev/null; then
	hint=""
	if [ "$os" = "Linux" ]; then
		hint="; see https://jaemk.github.io/detente/guide/install.html#linux-libraries"
	fi
	err "detente ${version} does not start here, so it was not installed${hint}"
fi

mv -f "$staged" "$destination" || err "could not replace ${destination}"
staged=""

echo "detente-install: installed detente ${version} to ${destination}"
case ":${PATH}:" in
*":${INSTALL_DIR}:"*) ;;
*) echo "detente-install: add ${INSTALL_DIR} to your PATH, e.g. export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
esac
