// SPDX-License-Identifier: GPL-2.0-or-later
//! TOML configuration file, see `config.example.toml`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub mqtt: Mqtt,
    #[serde(default)]
    pub poll: Poll,
    #[serde(default)]
    pub clock_sync: ClockSync,
    #[serde(default)]
    pub homeassistant: HomeAssistant,
    #[serde(rename = "inverter", default)]
    pub inverters: Vec<Inverter>,
}

// No `Debug`: the structure holds the MQTT password.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Mqtt {
    pub host: String,
    pub port: Option<u16>,
    pub client_id: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub password_file: Option<PathBuf>,
    pub topic_prefix: String,
    pub keep_alive_secs: u64,
    pub tls: Option<Tls>,
}

impl Default for Mqtt {
    fn default() -> Self {
        Self {
            host: "localhost".into(),
            port: None,
            client_id: "aurora2mqtt".into(),
            username: None,
            password: None,
            password_file: None,
            topic_prefix: "aurora".into(),
            keep_alive_secs: 60,
            tls: None,
        }
    }
}

impl Mqtt {
    pub fn port(&self) -> u16 {
        self.port
            .unwrap_or(if self.tls.is_some() { 8883 } else { 1883 })
    }

    /// The password from `password_file` or `password`.
    pub fn resolve_password(&self) -> Result<Option<String>> {
        let Some(path) = &self.password_file else {
            return Ok(self.password.clone());
        };
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read password_file {}", path.display()))?;
        Ok(Some(text.trim_end_matches(['\r', '\n']).to_owned()))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tls {
    /// Trust only this CA instead of the system store.
    pub ca_file: Option<PathBuf>,
    pub cert_file: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Poll {
    pub interval_secs: u64,
    pub response_timeout_ms: u64,
    pub attempts: u32,
}

impl Default for Poll {
    fn default() -> Self {
        Self {
            interval_secs: 10,
            response_timeout_ms: 300,
            attempts: 3,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ClockSync {
    pub enabled: bool,
    pub max_drift_secs: u64,
    pub utc_offset_minutes: i32,
}

impl Default for ClockSync {
    fn default() -> Self {
        Self {
            enabled: false,
            max_drift_secs: 60,
            utc_offset_minutes: 60,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HomeAssistant {
    pub discovery: bool,
    pub discovery_prefix: String,
}

impl Default for HomeAssistant {
    fn default() -> Self {
        Self {
            discovery: false,
            discovery_prefix: "homeassistant".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inverter {
    pub name: String,
    pub device: PathBuf,
    pub address: u8,
    #[serde(default = "default_baud_rate")]
    pub baud_rate: u32,
}

fn default_baud_rate() -> u32 {
    19_200
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid configuration {}", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        // The parser's error would quote the offending line, possibly the password.
        let config: Self = toml::from_str(text).map_err(|e| {
            let line = e
                .span()
                .map_or(0, |s| text[..s.start].matches('\n').count() + 1);
            anyhow::anyhow!("line {line}: {}", e.message())
        })?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        let mqtt = &self.mqtt;
        ensure!(!mqtt.host.is_empty(), "mqtt.host must not be empty");
        ensure!(
            !mqtt.client_id.is_empty(),
            "mqtt.client_id must not be empty"
        );
        ensure!(
            mqtt.keep_alive_secs >= 5,
            "mqtt.keep_alive_secs must be at least 5"
        );
        ensure!(
            mqtt.password.is_none() || mqtt.password_file.is_none(),
            "set either mqtt.password or mqtt.password_file"
        );
        ensure!(
            mqtt.username.is_some() || (mqtt.password.is_none() && mqtt.password_file.is_none()),
            "a password needs mqtt.username"
        );
        if let Some(tls) = &mqtt.tls {
            ensure!(
                tls.cert_file.is_some() == tls.key_file.is_some(),
                "mqtt.tls.cert_file and key_file belong together"
            );
        }
        check_topic("mqtt.topic_prefix", &mqtt.topic_prefix)?;
        check_topic(
            "homeassistant.discovery_prefix",
            &self.homeassistant.discovery_prefix,
        )?;

        ensure!(
            self.poll.interval_secs >= 1,
            "poll.interval_secs must be at least 1"
        );
        ensure!(
            (50..=10_000).contains(&self.poll.response_timeout_ms),
            "poll.response_timeout_ms must be between 50 and 10000"
        );
        ensure!(
            (1..=10).contains(&self.poll.attempts),
            "poll.attempts must be between 1 and 10"
        );
        ensure!(
            (-720..=840).contains(&self.clock_sync.utc_offset_minutes),
            "clock_sync.utc_offset_minutes is not a UTC offset"
        );

        if self.inverters.is_empty() {
            bail!("no [[inverter]] configured");
        }
        let mut names = HashSet::new();
        let mut addresses = HashSet::new();
        for inverter in &self.inverters {
            let name = &inverter.name;
            ensure!(
                (1..=32).contains(&name.len())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                "inverter name {name:?}: use 1-32 characters out of A-Z a-z 0-9 _ -"
            );
            ensure!(name != "bridge", "inverter name \"bridge\" is reserved");
            ensure!(names.insert(name), "inverter name {name:?} is used twice");
            // 252 to 254 are the broadcast commands used for addressing.
            ensure!(
                inverter.address < 252,
                "inverter {name}: address must be below 252"
            );
            ensure!(
                addresses.insert((&inverter.device, inverter.address)),
                "inverter {name}: address {} is used twice on {}",
                inverter.address,
                inverter.device.display()
            );
            ensure!(
                [2400, 4800, 9600, 19_200].contains(&inverter.baud_rate),
                "inverter {name}: baud_rate must be 2400, 4800, 9600 or 19200"
            );
            ensure!(
                self.inverters
                    .iter()
                    .all(|o| o.device != inverter.device || o.baud_rate == inverter.baud_rate),
                "inverters on {} need the same baud_rate",
                inverter.device.display()
            );
        }
        Ok(())
    }
}

fn check_topic(key: &str, topic: &str) -> Result<()> {
    ensure!(
        !topic.is_empty()
            && !topic.starts_with(['/', '$'])
            && !topic.ends_with('/')
            && !topic
                .chars()
                .any(|c| c == '+' || c == '#' || c.is_control()),
        "{key} is not a valid MQTT topic prefix"
    );
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const INVERTER: &str = "[[inverter]]\nname = \"WR1\"\ndevice = \"/dev/ttyUSB0\"\naddress = 2\n";

    fn error(text: &str) -> String {
        format!("{:#}", Config::parse(text).err().unwrap())
    }

    #[test]
    fn example_configuration_is_valid() {
        let config = Config::parse(include_str!("../config.example.toml")).unwrap();
        assert!(!config.clock_sync.enabled);
        assert!(!config.homeassistant.discovery);
    }

    #[test]
    fn defaults() {
        let config = Config::parse(INVERTER).unwrap();
        assert_eq!(config.mqtt.port(), 1883);
        assert_eq!(config.inverters[0].baud_rate, 19_200);
        let tls = Config::parse(&format!("[mqtt.tls]\n{INVERTER}")).unwrap();
        assert_eq!(tls.mqtt.port(), 8883);
    }

    #[test]
    fn rejects_mistakes() {
        assert!(error("").contains("no [[inverter]]"));
        assert!(error(&format!("{INVERTER}{INVERTER}")).contains("used twice"));
        assert!(error(&INVERTER.replace("WR1", "a/#")).contains("inverter name"));
        assert!(error(&INVERTER.replace("= 2", "= 253")).contains("below 252"));
        assert!(error(&format!("[mqtt]\ntopic_prefix = \"a/+\"\n{INVERTER}")).contains("topic"));
        assert!(error(&format!("[mqtt]\nhots = \"x\"\n{INVERTER}")).contains("unknown field"));
        assert!(error(&format!("[mqtt]\npassword = \"x\"\n{INVERTER}")).contains("username"));
    }

    #[test]
    fn parse_errors_do_not_leak_secrets() {
        let message = error("[mqtt]\npassword = \"hunter2\n");
        assert!(!message.contains("hunter2"), "{message}");
        assert!(message.contains("line 2"), "{message}");
    }
}
