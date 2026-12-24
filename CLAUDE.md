# aurora2mqtt

Rust tool that publishes Aurora inverters (RS485) via MQTT; successor of the Python script `dlog`. Runs as a `.deb` with a systemd service.

## Public repository
- Never commit private data (email, hostnames, IPs, serial numbers, credentials), not even in examples or tests. The Power-One protocol PDF stays out (copyright).
- Commit with the noreply address: `git -c user.name='Florian Frank' -c user.email='824287+RedBlackThunder@users.noreply.github.com'`; it is also the package maintainer.
- README, comments and log messages in English. License `GPL-2.0-or-later`.

## Checks
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, `cargo deny check` (toolchain in `rust-toolchain.toml`; set `CARGO_TARGET_DIR` outside the workspace).
- Build the package: `scripts/build-deb.sh <target>` (needs `cargo-zigbuild`, `cargo-deb`, `ziglang`; versions in `.github/workflows/ci.yml`).

## Release
Bump `version` in `Cargo.toml`, run `cargo build` (for `Cargo.lock`), commit; the user pushes and tags `vX.Y.Z`. GitHub Actions publishes only the three `.deb` (`amd64`, `arm64`, `armhf`) and `SHA256SUMS`. **No** binary archives in releases.

## Pitfalls
- Topics and JSON keys (`<prefix>/<name>/{LWT,info,state,dsp,energy}`, `<prefix>/bridge/LWT`) are an interface to Home Assistant: do not change without agreement.
- `rumqttc` with `use-native-tls` and vendored OpenSSL, **not** `rustls` (0.25.1 pulls a `rustls-webpki` with open advisories). OpenSSL fixes reach users only through a new release.
- Setting the inverter clock (`clock_sync`, command 71, not in the protocol PDF) stays off by default.
