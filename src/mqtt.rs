// SPDX-License-Identifier: GPL-2.0-or-later
//! MQTT connection, running its event loop on a separate thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use native_tls::{Certificate, Identity, Protocol, TlsConnector};
use rumqttc::{
    Client, ConnectReturnCode, Connection, Event, LastWill, MqttOptions, Outgoing, Packet, QoS,
    TlsConfiguration, Transport,
};

use crate::config;

pub const ONLINE: &str = "Online";
pub const OFFLINE: &str = "Offline";

const RECONNECT_DELAY: Duration = Duration::from_secs(5);

pub struct Publisher {
    client: Client,
    /// Number of the current broker session, 0 while disconnected.
    session: Arc<AtomicU64>,
    finished: mpsc::Receiver<()>,
    bridge_topic: String,
}

impl Publisher {
    pub fn connect(config: &config::Mqtt) -> Result<Self> {
        let bridge_topic = format!("{}/bridge/LWT", config.topic_prefix);
        let mut options = MqttOptions::new(&config.client_id, &config.host, config.port());
        options.set_keep_alive(Duration::from_secs(config.keep_alive_secs));
        options.set_last_will(LastWill::new(
            &bridge_topic,
            OFFLINE,
            QoS::AtLeastOnce,
            true,
        ));
        if let Some(username) = &config.username {
            options.set_credentials(username, config.resolve_password()?.unwrap_or_default());
        }
        if let Some(tls) = &config.tls {
            let connector = tls_connector(tls)?;
            options.set_transport(Transport::tls_with_config(
                TlsConfiguration::NativeConnector(connector),
            ));
        } else if config.username.is_some()
            && !matches!(config.host.as_str(), "localhost" | "127.0.0.1" | "::1")
        {
            log::warn!("MQTT credentials are sent unencrypted, consider [mqtt.tls]");
        }

        let (client, connection) = Client::new(options, 512);
        let session = Arc::new(AtomicU64::new(0));
        let (done, finished) = mpsc::channel();
        let broker = format!("{}:{}", config.host, config.port());
        let thread_client = client.clone();
        let thread_session = Arc::clone(&session);
        let topic = bridge_topic.clone();
        thread::Builder::new()
            .name("mqtt".into())
            .spawn(move || {
                event_loop(connection, &thread_client, &thread_session, &broker, &topic);
                // The receiver is gone if the main thread stopped waiting.
                let _ = done.send(());
            })
            .context("cannot start the MQTT thread")?;

        Ok(Self {
            client,
            session,
            finished,
            bridge_topic,
        })
    }

    pub fn session(&self) -> u64 {
        self.session.load(Ordering::Acquire)
    }

    /// Waits for the first connection, so that the first values are not lost.
    pub fn wait_connected(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.session() == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn bridge_topic(&self) -> &str {
        &self.bridge_topic
    }

    /// Publishes with QoS 1. Data is dropped while disconnected, so that no
    /// outdated values are delivered after a reconnect.
    pub fn publish(&self, topic: &str, retain: bool, payload: impl Into<Vec<u8>>) {
        if self.session() == 0 {
            return;
        }
        if let Err(e) = self
            .client
            .try_publish(topic, QoS::AtLeastOnce, retain, payload)
        {
            log::warn!("cannot publish {topic}: {e}");
        }
    }

    /// Announces the shutdown and waits briefly for the messages to be sent.
    pub fn disconnect(self) {
        if self.session() == 0 {
            return;
        }
        self.publish(&self.bridge_topic, true, OFFLINE);
        if self.client.try_disconnect().is_ok() {
            // Exit anyway if the broker does not take the messages.
            let _ = self.finished.recv_timeout(Duration::from_secs(3));
        }
    }
}

fn event_loop(
    mut connection: Connection,
    client: &Client,
    session: &AtomicU64,
    broker: &str,
    bridge_topic: &str,
) {
    let mut sessions = 0;
    let mut reported = false;
    for event in connection.iter() {
        match event {
            Ok(Event::Incoming(Packet::ConnAck(ack))) if ack.code == ConnectReturnCode::Success => {
                log::info!("connected to MQTT broker {broker}");
                reported = false;
                sessions += 1;
                session.store(sessions, Ordering::Release);
                if let Err(e) = client.try_publish(bridge_topic, QoS::AtLeastOnce, true, ONLINE) {
                    log::warn!("cannot publish {bridge_topic}: {e}");
                }
            }
            Ok(Event::Outgoing(Outgoing::Disconnect)) => {
                // One more poll flushes the DISCONNECT packet.
                let _ = connection.recv_timeout(Duration::from_secs(1));
                return;
            }
            Ok(_) => {}
            Err(e) => {
                session.store(0, Ordering::Release);
                if reported {
                    log::debug!("MQTT broker {broker}: {e}");
                } else {
                    log::warn!("MQTT broker {broker}: {e}; retrying");
                    reported = true;
                }
                thread::sleep(RECONNECT_DELAY);
            }
        }
    }
}

fn tls_connector(tls: &config::Tls) -> Result<TlsConnector> {
    let read = |path: &Path| {
        std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))
    };
    let mut builder = TlsConnector::builder();
    builder.min_protocol_version(Some(Protocol::Tlsv12));
    if let Some(path) = &tls.ca_file {
        let ca = Certificate::from_pem(&read(path)?).context("invalid ca_file")?;
        builder
            .add_root_certificate(ca)
            .disable_built_in_roots(true);
    }
    if let (Some(cert), Some(key)) = (&tls.cert_file, &tls.key_file) {
        let identity = Identity::from_pkcs8(&read(cert)?, &read(key)?)
            .context("invalid cert_file or key_file (PEM, unencrypted PKCS#8 key)")?;
        builder.identity(identity);
    }
    builder.build().context("cannot set up TLS")
}
