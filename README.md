# mirage-rs

Mirage is a TCP-first proxy research prototype built in Rust for lawful privacy, enterprise remote access, and transport experimentation. The default transport path is `TCP -> TLS 1.3 -> HTTP/2`, with `WebSocket over TLS / HTTP/1.1 Upgrade` as the fallback path. UDP is not the primary transport and is only reserved as optional UDP-over-stream for future use.

## Architecture

```text
App -> SOCKS5 / HTTP CONNECT -> mirage-client
    -> TCP -> TLS 1.3 -> HTTP/2 stream
    -> Mirage frames / logical streams
    -> mirage-server -> target TCP service

Fallback:
App -> mirage-client -> TCP -> TLS 1.3 -> WebSocket
```

## TCP-First Design

Mirage deliberately prioritizes TCP/TLS/HTTP/2 because it aligns better with existing infrastructure, CDN-adjacent deployment patterns, enterprise egress policies, and mature cross-platform libraries. This MVP keeps the transport stack maintainable and observable without making UDP or QUIC a mandatory dependency.

## Why Not UDP/QUIC First

- The project goal is a maintainable TCP-first research framework.
- HTTP/2 is easier to integrate with common reverse proxy and TLS termination patterns.
- UDP availability is inconsistent across networks and is intentionally not the default path.
- QUIC, HTTP/3, H3 DATAGRAM, TUIC, and Hysteria-style designs are explicitly out of scope for the MVP transport path.

## Configuration

Client example: [examples/client.toml](/Users/mac/Desktop/Project/fgw/mirage-rs/examples/client.toml)

Server example: [examples/server.toml](/Users/mac/Desktop/Project/fgw/mirage-rs/examples/server.toml)

## `ss://` URI Example

```text
ss://2022-blake3-aes-256-gcm:BASE64_PSK@example.com:443/?plugin=mirage-client%3Btransport%3Dh2%3Bfallback%3Dws%3Bpath%3D%2F._m%2FOPAQUE%3BserverName%3Dwww.example.com%3Budp%3Dstream%3Bpad%3Dadaptive#Mirage
```

## Run Locally

```bash
cargo run -p mirage-server -- -c examples/server.toml
cargo run -p mirage-client -- -c examples/client.toml
```

## Easy Install

```bash
chmod +x scripts/install.sh
./scripts/install.sh
```

The installer will:

- build release binaries
- copy them into `~/.local/bin`
- initialize `~/.config/mirage-rs/client.toml` and `server.toml`
- create example `systemd` unit templates

## Prebuilt Package

If you want the simplest deployment flow, build a precompiled package once and ship that package to the target machine:

```bash
chmod +x scripts/package-release.sh
./scripts/package-release.sh
```

That produces a tarball under `dist/`, for example:

```text
dist/mirage-rs-aarch64-apple-darwin.tar.gz
```

On the target machine:

```bash
tar -xzf mirage-rs-<target>.tar.gz
cd mirage-rs-<target>
./scripts/install-prebuilt.sh
```

This path avoids needing Rust or `cargo` on the target machine. The target machine only needs binaries built for the correct OS and CPU architecture.

## WebUI

Run the local-only management UI:

```bash
cargo run -p mirage-cli -- webui --listen 127.0.0.1:9080 --config-dir ~/.config/mirage-rs
```

Then open [http://127.0.0.1:9080](http://127.0.0.1:9080).

The WebUI can:

- generate a random `auth_key_base64`
- generate a random secret path
- load current `client.toml` and `server.toml` from a real config directory
- fill a simple form and output ready-to-edit `client.toml` and `server.toml`
- save both configs directly to disk
- paste TLS certificate PEM and private key PEM, then save them as files
- stay local-only by default

Recommended deployment flow:

1. Run the prebuilt installer or source installer
2. Start `mirage-cli webui`
3. Open the local page in a browser
4. Configure hostnames, path, auth key, and TLS files visually
5. Save configs to disk
6. Start `mirage-server` and `mirage-client`

## CLI

```bash
cargo run -p mirage-cli -- gen-key
cargo run -p mirage-cli -- gen-path
cargo run -p mirage-cli -- parse-uri 'ss://...'
cargo run -p mirage-cli -- check -c examples/client.toml
cargo run -p mirage-cli -- init --dir ./mirage-data
cargo run -p mirage-cli -- webui --listen 127.0.0.1:9080 --config-dir ./mirage-data
```

## Tests

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Security And Compliance

- For lawful, compliant, and authorized privacy or remote-access use only.
- Default logging avoids target hostnames, full tokens, and plaintext payloads.
- Authentication uses timestamp, nonce, and keyed MAC with replay protection.
- Invalid requests are served a normal fallback response instead of explicit proxy error text.
