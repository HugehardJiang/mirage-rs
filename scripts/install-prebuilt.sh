#!/usr/bin/env bash
set -euo pipefail

PACKAGE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${MIRAGE_BIN_DIR:-$HOME/.local/bin}"
CONFIG_DIR="${MIRAGE_CONFIG_DIR:-$HOME/.config/mirage-rs}"

mkdir -p "$BIN_DIR" "$CONFIG_DIR"

for bin in mirage-client mirage-server mirage-cli; do
  if [[ ! -x "$PACKAGE_ROOT/bin/$bin" ]]; then
    echo "missing binary: $PACKAGE_ROOT/bin/$bin" >&2
    exit 1
  fi
done

echo "[1/3] Installing binaries to $BIN_DIR ..."
cp "$PACKAGE_ROOT/bin/mirage-client" "$BIN_DIR/"
cp "$PACKAGE_ROOT/bin/mirage-server" "$BIN_DIR/"
cp "$PACKAGE_ROOT/bin/mirage-cli" "$BIN_DIR/"
chmod +x "$BIN_DIR/mirage-client" "$BIN_DIR/mirage-server" "$BIN_DIR/mirage-cli"

echo "[2/3] Initializing config to $CONFIG_DIR ..."
"$BIN_DIR/mirage-cli" init --dir "$CONFIG_DIR"

echo "[3/3] Done."
echo
echo "Installed:"
echo "  $BIN_DIR/mirage-client"
echo "  $BIN_DIR/mirage-server"
echo "  $BIN_DIR/mirage-cli"
echo
echo "Config:"
echo "  $CONFIG_DIR/client.toml"
echo "  $CONFIG_DIR/server.toml"
echo
echo "Start WebUI locally with:"
echo "  $BIN_DIR/mirage-cli webui --listen 127.0.0.1:9080 --config-dir $CONFIG_DIR"
echo
echo "Recommended flow:"
echo "  1. Start WebUI"
echo "  2. Open http://127.0.0.1:9080"
echo "  3. Paste or set TLS PEM/path in the UI"
echo "  4. Save client/server configs from the UI"
