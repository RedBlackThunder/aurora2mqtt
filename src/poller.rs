// SPDX-License-Identifier: GPL-2.0-or-later
//! Polls the configured inverters and publishes the results.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::config::{Config, Inverter};
use crate::discovery;
use crate::inverter::{Bus, Error, Info};
use crate::mqtt::{OFFLINE, ONLINE, Publisher};

type Port = Bus<Box<dyn serialport::SerialPort>>;

/// Open serial ports, shared by all inverters on the same bus.
#[derive(Default)]
pub struct Ports(HashMap<PathBuf, Port>);

impl Ports {
    fn open(&mut self, config: &Config, inverter: &Inverter) -> Result<&mut Port> {
        use std::collections::hash_map::Entry;
        match self.0.entry(inverter.device.clone()) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let timeout = Duration::from_millis(config.poll.response_timeout_ms);
                let device = inverter.device.to_string_lossy();
                let link = serialport::new(device.as_ref(), inverter.baud_rate)
                    .timeout(timeout)
                    .open()
                    .with_context(|| format!("cannot open {device}"))?;
                Ok(entry.insert(Bus {
                    link,
                    timeout,
                    attempts: config.poll.attempts,
                }))
            }
        }
    }

    /// Runs `f` on the inverter's bus. A failed device is closed, so that it
    /// is opened again next time (e.g. a replugged USB adapter).
    pub fn with<T>(
        &mut self,
        config: &Config,
        inverter: &Inverter,
        f: impl FnOnce(&mut Port) -> Result<T, Error>,
    ) -> Result<T> {
        let result = f(self.open(config, inverter)?);
        if matches!(result, Err(Error::Io(_))) {
            self.0.remove(&inverter.device);
        }
        Ok(result?)
    }
}

#[derive(Default)]
struct Status {
    /// `None` until the first poll.
    online: Option<bool>,
    info: Option<Info>,
    /// Broker session for which discovery has been published.
    announced: u64,
}

pub struct Poller<'a> {
    config: &'a Config,
    publisher: Publisher,
    ports: Ports,
    status: Vec<Status>,
}

impl<'a> Poller<'a> {
    pub fn new(config: &'a Config, publisher: Publisher) -> Self {
        let status = config.inverters.iter().map(|_| Status::default()).collect();
        Self {
            config,
            publisher,
            ports: Ports::default(),
            status,
        }
    }

    fn topic(&self, inverter: &Inverter) -> String {
        format!("{}/{}", self.config.mqtt.topic_prefix, inverter.name)
    }

    /// Polls one inverter and publishes what it returned.
    pub fn poll(&mut self, index: usize) {
        let Some(inverter) = self.config.inverters.get(index) else {
            return;
        };
        let name = &inverter.name;
        let was_online = self.status[index].online;
        match self.read_and_publish(index, inverter) {
            Ok(()) => {
                if was_online != Some(true) {
                    log::info!("{name}: online");
                }
                self.status[index].online = Some(true);
            }
            Err(e) => {
                // Inverters are off at night: report the change only.
                if was_online == Some(false) {
                    log::debug!("{name}: {e:#}");
                } else {
                    log::warn!("{name}: offline: {e:#}");
                }
                self.status[index].online = Some(false);
                self.status[index].info = None;
                self.status[index].announced = 0;
                self.publisher
                    .publish(&format!("{}/LWT", self.topic(inverter)), true, OFFLINE);
            }
        }
    }

    fn read_and_publish(&mut self, index: usize, inverter: &Inverter) -> Result<()> {
        let config = self.config;
        let address = inverter.address;
        let name = &inverter.name;
        let topic = self.topic(inverter);

        // The state request doubles as the check whether the inverter is there.
        let state = self
            .ports
            .with(config, inverter, |bus| bus.state(address))?;

        let clock = &config.clock_sync;
        if clock.enabled {
            let offset = i64::from(clock.utc_offset_minutes) * 60;
            match self.ports.with(config, inverter, |bus| {
                bus.sync_clock(address, offset, clock.max_drift_secs)
            }) {
                Ok(Some(drift)) => log::info!("{name}: clock set, it was off by {drift} s"),
                Ok(None) => {}
                Err(e) => log::warn!("{name}: cannot set the clock: {e:#}"),
            }
        }

        if self.status[index].info.is_none() {
            match self.ports.with(config, inverter, |bus| bus.info(address)) {
                Ok(info) => self.status[index].info = Some(info),
                Err(e) => log::warn!("{name}: cannot read device information: {e:#}"),
            }
        }
        let dsp = self.ports.with(config, inverter, |bus| bus.dsp(address))?;
        let energy = self
            .ports
            .with(config, inverter, |bus| bus.energy(address))?;

        let session = self.publisher.session();
        let status = &mut self.status[index];
        if config.homeassistant.discovery
            && status.announced != session
            && let Some(info) = &status.info
        {
            let prefix = &config.homeassistant.discovery_prefix;
            let bridge = self.publisher.bridge_topic();
            for (config_topic, payload) in discovery::messages(prefix, &topic, bridge, name, info) {
                self.publisher
                    .publish(&config_topic, true, payload.to_string());
            }
            status.announced = session;
        }

        self.publisher
            .publish(&format!("{topic}/LWT"), true, ONLINE);
        if let Some(info) = &status.info {
            publish_json(&self.publisher, &format!("{topic}/info"), true, info);
        }
        publish_json(&self.publisher, &format!("{topic}/state"), false, &state);
        publish_json(&self.publisher, &format!("{topic}/dsp"), false, &dsp);
        publish_json(&self.publisher, &format!("{topic}/energy"), true, &energy);
        Ok(())
    }

    /// Marks all inverters offline and closes the broker connection.
    pub fn shutdown(self) {
        for inverter in &self.config.inverters {
            self.publisher
                .publish(&format!("{}/LWT", self.topic(inverter)), true, OFFLINE);
        }
        self.publisher.disconnect();
    }
}

fn publish_json(publisher: &Publisher, topic: &str, retain: bool, value: &impl Serialize) {
    match serde_json::to_vec(value) {
        Ok(payload) => publisher.publish(topic, retain, payload),
        Err(e) => log::error!("cannot encode {topic}: {e}"),
    }
}
