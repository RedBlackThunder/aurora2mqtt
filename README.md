# aurora2mqtt

Publishes the data of **Power-One / ABB Aurora** solar inverters to MQTT. It talks
the Aurora protocol (rel. 4.7) over RS485 or RS232, is a single static binary and
ships as a Debian package with a sandboxed systemd service.

This project is not affiliated with Power-One, ABB or FIMER.

- Several inverters, on one shared RS485 bus or on separate ports
- State, measurements, energy counters and device information as JSON
- Optional Home Assistant MQTT discovery
- MQTT with password and TLS, including client certificates
- Read-only towards the inverter unless you enable clock synchronisation

## Requirements

- Linux with systemd 250 or newer (Debian 12 / Raspberry Pi OS "bookworm" or later)
- An RS485 or RS232 connection to the inverter and its bus address
  (set on the inverter's display)
- An MQTT broker

| Package | Hardware |
|---|---|
| `amd64` | 64-bit x86 |
| `arm64` | Raspberry Pi 3 and newer with a 64-bit OS |
| `armhf` | 32-bit Raspberry Pi OS, all models including Pi 1 and Zero |

## Install

Download the package for your architecture (`dpkg --print-architecture`) from the
[latest release](https://github.com/RedBlackThunder/aurora2mqtt/releases/latest),
then:

```bash
# Optional: verify that the file was built by this repository's pipeline
gh attestation verify aurora2mqtt_*.deb --repo RedBlackThunder/aurora2mqtt
sha256sum --check --ignore-missing SHA256SUMS

sudo apt install ./aurora2mqtt_*.deb
```

The service is installed but not started. Then:

```bash
sudo nano /etc/aurora2mqtt/config.toml
sudo aurora2mqtt --check   # validate the configuration
sudo aurora2mqtt --once    # read the inverters once and print the values
sudo systemctl enable --now aurora2mqtt
journalctl -u aurora2mqtt -f
```

Stop the service before using `--once`: only one process can use a serial port.
After changing the configuration run `sudo systemctl restart aurora2mqtt`.

### Serial port

- **USB adapter:** use the stable path below `/dev/serial/by-id/`, as
  `/dev/ttyUSB0` may change after a reboot.
- **Raspberry Pi GPIO UART (`/dev/ttyAMA0`):** disable the serial login console
  and enable the port (`sudo raspi-config` → *Interface Options* → *Serial Port*).
- The service may access `ttyS*`, `ttyAMA*`, `ttyUSB*` and `ttyACM*` devices
  through the `dialout` group. For another device type add
  `DeviceAllow=char-<driver> rw` with `sudo systemctl edit aurora2mqtt`.

## Configuration

[`config.example.toml`](config.example.toml) documents every option. A minimal
configuration:

```toml
[mqtt]
host = "broker.example.org"

[[inverter]]
name = "WR1"
device = "/dev/ttyUSB0"
address = 2
```

Unknown keys are rejected, so typos do not go unnoticed. The log level is set
with the environment variable `RUST_LOG` (`debug`, `info`, `warn`).

### Credentials and TLS

`/etc/aurora2mqtt/config.toml` is readable by root only and handed to the
unprivileged service by systemd, so a password may be stored in it. Use TLS
whenever the broker is not on the same machine.

```toml
[mqtt]
host = "broker.example.org"
username = "aurora2mqtt"
password = "change-me"

[mqtt.tls]   # port 8883, system certificate store
```

The service cannot read other root-only files. Pass a client key or a separate
password file as a systemd credential (`sudo systemctl edit aurora2mqtt`):

```ini
[Service]
LoadCredential=client.key:/etc/aurora2mqtt/client.key
```

```toml
[mqtt.tls]
cert_file = "/etc/aurora2mqtt/client.pem"
key_file = "/run/credentials/aurora2mqtt.service/client.key"
```

The broker account needs to publish to `<topic_prefix>/#` and, with discovery
enabled, to `<discovery_prefix>/#`.

## Topics

With the default prefix `aurora` and an inverter named `WR1`. All messages use
QoS 1.

| Topic | Retained | Content |
|---|---|---|
| `aurora/bridge/LWT` | yes | `Online` / `Offline`: the daemon itself (MQTT last will) |
| `aurora/WR1/LWT` | yes | `Online` / `Offline`: the inverter answers |
| `aurora/WR1/info` | yes | model, part and serial number, manufacturing date, firmware |
| `aurora/WR1/state` | no | global, inverter, DC/DC and alarm state |
| `aurora/WR1/dsp` | no | current measurements |
| `aurora/WR1/energy` | yes | energy counters in kWh |

Inverters are usually off at night and then reported `Offline`.

If the daemon dies without shutting down, only `aurora/bridge/LWT` changes to
`Offline`; include it in your availability checks.

`dsp` keys (`null` if the inverter does not deliver a value):

| Key | Meaning | Unit |
|---|---|---|
| `GV`, `GC`, `GP`, `GF` | grid voltage, current, power, frequency | V, A, W, Hz |
| `I1V`, `I1C`, `I1P` | input 1 voltage, current, power | V, A, W |
| `I2V`, `I2C`, `I2P` | input 2 voltage, current, power | V, A, W |
| `IT`, `BT` | inverter and booster temperature | °C |
| `RISO` | isolation resistance | MΩ |
| `PEAK`, `PEAKTODAY` | peak power, overall and today | W |

`energy` keys: `daily`, `weekly`, `month`, `year`, `total`, `partial`.

## Home Assistant

Set `discovery = true` in `[homeassistant]` to create the devices and sensors
automatically. If you already define the sensors in YAML, leave it off or remove
those definitions to avoid duplicates. Disabling discovery later does not delete
the retained `config` messages from the broker.

## Clock synchronisation

With `[clock_sync] enabled = true`, the inverter clock is set whenever it differs
from the system clock by more than `max_drift_secs`. This **writes to the
inverter** with command 71, which is not part of the published protocol document.
Use it at your own risk and only on a host with a correct (NTP) time.

`utc_offset_minutes` is the fixed offset of the inverter clock, without daylight
saving time (`60` = CET).

## Migrating from the Python script "dlog"

Topic names and JSON keys are unchanged. Differences:

- TOML instead of YAML; inverter names are used as written (not upper-cased).
- Clock synchronisation is off by default.
- Some state descriptions were corrected to match the protocol document.
- New topic `aurora/bridge/LWT`.

## Build from source

[rustup](https://rustup.rs) installs the pinned toolchain automatically. A C
compiler, `make` and `perl` are needed for the bundled OpenSSL.

```bash
cargo test
cargo build --release
```

Debian packages for all architectures are built by
[`scripts/build-deb.sh`](scripts/build-deb.sh), which needs
[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild),
[cargo-deb](https://github.com/kornelski/cargo-deb) and zig; see
[`.github/workflows/ci.yml`](.github/workflows/ci.yml) for the versions.

### Release

Set `version` in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, commit,
and push a matching tag (`v1.2.3`). The pipeline tests, builds the packages and
publishes a GitHub release with checksums and a build provenance attestation.

OpenSSL is linked statically, so its security fixes reach users through a new
release, not through `apt upgrade`.

## License

[GPL-2.0](LICENSE) or (at your option) any later version. Binaries include
third-party libraries under their own licences, among them Apache-2.0, which
requires distributing the combined work under GPL-3.0.

The Aurora protocol document is the property of its authors and is not part of
this repository.
