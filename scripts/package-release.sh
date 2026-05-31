#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
HOST_TRIPLE="$(rustc -vV | awk '/host:/ {print $2}')"
TARGET_TRIPLE="${1:-$HOST_TRIPLE}"
PACKAGE_NAME="mirage-rs-${TARGET_TRIPLE}"
PACKAGE_DIR="$DIST_DIR/$PACKAGE_NAME"

cd "$ROOT_DIR"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo not found. Install Rust stable first." >&2
  exit 1
fi

echo "[1/5] Building release binaries for $TARGET_TRIPLE ..."
BUILD_TOOL="cargo"
BUILD_SUBCOMMAND="build"
if [[ "$TARGET_TRIPLE" == *"linux-musl"* ]] && command -v cargo-zigbuild >/dev/null 2>&1; then
  BUILD_SUBCOMMAND="zigbuild"
fi
BUILD_ARGS=("$BUILD_SUBCOMMAND" --release --workspace)
if [[ "$TARGET_TRIPLE" != "$HOST_TRIPLE" ]]; then
  BUILD_ARGS+=(--target "$TARGET_TRIPLE")
fi
"$BUILD_TOOL" "${BUILD_ARGS[@]}"

BIN_SOURCE="target/${TARGET_TRIPLE}/release"
if [[ "$TARGET_TRIPLE" == "$HOST_TRIPLE" ]]; then
  BIN_SOURCE="target/release"
fi

echo "[2/5] Preparing package directory ..."
rm -rf "$PACKAGE_DIR"
mkdir -p "$PACKAGE_DIR/bin" "$PACKAGE_DIR/examples" "$PACKAGE_DIR/scripts"

echo "[3/5] Copying binaries and templates ..."
cp "$BIN_SOURCE/mirage-client" "$PACKAGE_DIR/bin/"
cp "$BIN_SOURCE/mirage-server" "$PACKAGE_DIR/bin/"
cp "$BIN_SOURCE/mirage-cli" "$PACKAGE_DIR/bin/"
cp "$ROOT_DIR/examples/client.toml" "$PACKAGE_DIR/examples/"
cp "$ROOT_DIR/examples/server.toml" "$PACKAGE_DIR/examples/"
cp "$ROOT_DIR/scripts/install-prebuilt.sh" "$PACKAGE_DIR/scripts/"
chmod +x "$PACKAGE_DIR/scripts/install-prebuilt.sh"

echo "[4/5] Writing package notes ..."
cat > "$PACKAGE_DIR/README.txt" <<EOF
Mirage prebuilt package for: $TARGET_TRIPLE

Quick install:
  ./scripts/install-prebuilt.sh

This package contains:
  - bin/mirage-client
  - bin/mirage-server
  - bin/mirage-cli
  - examples/client.toml
  - examples/server.toml

After install, run:
  mirage-cli webui --listen 127.0.0.1:9080
EOF

echo "[5/5] Creating tarball ..."
mkdir -p "$DIST_DIR"
tar -C "$DIST_DIR" -czf "$DIST_DIR/$PACKAGE_NAME.tar.gz" "$PACKAGE_NAME"

echo
echo "Created:"
echo "  $DIST_DIR/$PACKAGE_NAME"
echo "  $DIST_DIR/$PACKAGE_NAME.tar.gz"
