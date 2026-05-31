#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTALL_DIR="${MIRAGE_INSTALL_DIR:-$HOME/.local/share/mirage-rs}"
BIN_DIR="${MIRAGE_BIN_DIR:-$HOME/.local/bin}"
CONFIG_DIR="${MIRAGE_CONFIG_DIR:-$HOME/.config/mirage-rs}"

mkdir -p "$INSTALL_DIR" "$BIN_DIR" "$CONFIG_DIR"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo not found. Install Rust stable first: https://rustup.rs" >&2
  exit 1
fi

echo "[1/4] Building Mirage binaries..."
cd "$ROOT_DIR"
cargo build --release --workspace

echo "[2/4] Installing binaries to $BIN_DIR ..."
cp target/release/mirage-client "$BIN_DIR/"
cp target/release/mirage-server "$BIN_DIR/"
cp target/release/mirage-cli "$BIN_DIR/"
chmod +x "$BIN_DIR/mirage-client" "$BIN_DIR/mirage-server" "$BIN_DIR/mirage-cli"

echo "[3/4] Initializing default config into $CONFIG_DIR ..."
"$BIN_DIR/mirage-cli" init --dir "$CONFIG_DIR"

cat > "$CONFIG_DIR/mirage-server.service" <<EOF
[Unit]
Description=Mirage Server
After=network.target

[Service]
Type=simple
ExecStart=$BIN_DIR/mirage-server -c $CONFIG_DIR/server.toml
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

cat > "$CONFIG_DIR/mirage-client.service" <<EOF
[Unit]
Description=Mirage Client
After=network.target

[Service]
Type=simple
ExecStart=$BIN_DIR/mirage-client -c $CONFIG_DIR/client.toml
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF

echo "[4/4] Done."
echo
echo "Installed binaries:"
echo "  $BIN_DIR/mirage-client"
echo "  $BIN_DIR/mirage-server"
echo "  $BIN_DIR/mirage-cli"
echo
echo "Config files:"
echo "  $CONFIG_DIR/client.toml"
echo "  $CONFIG_DIR/server.toml"
echo
echo "WebUI:"
echo "  $BIN_DIR/mirage-cli webui --listen 127.0.0.1:9080 --config-dir $CONFIG_DIR"
echo
echo "Optional systemd unit templates:"
echo "  $CONFIG_DIR/mirage-server.service"
echo "  $CONFIG_DIR/mirage-client.service"
echo
echo "Recommended next step: complete config and TLS setup in the local WebUI."
