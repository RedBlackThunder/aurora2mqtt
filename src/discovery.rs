// SPDX-License-Identifier: GPL-2.0-or-later
//! Home Assistant MQTT discovery messages.

use serde_json::{Value, json};

use crate::inverter::{COUNTERS, Info, MEASUREMENTS};

/// Returns `(topic, payload)` for every entity of one inverter.
///
/// `base` is the inverter's topic (`<prefix>/<name>`), `bridge` the daemon's
/// availability topic.
pub fn messages(
    discovery_prefix: &str,
    base: &str,
    bridge: &str,
    name: &str,
    info: &Info,
) -> Vec<(String, Value)> {
    let serial: String = info
        .serial
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    // Without a serial number there is no stable identity.
    if serial.is_empty() {
        return Vec::new();
    }
    let node = format!("aurora2mqtt_{serial}");
    let entity = |key: &str, entity_name: &str, source: &str, extra: Value| {
        let mut payload = json!({
            "name": entity_name,
            "unique_id": format!("{node}_{key}"),
            "state_topic": format!("{base}/{source}"),
            "value_template": format!("{{{{ value_json.{key} }}}}"),
            "availability_mode": "all",
            "availability": [
                { "topic": bridge, "payload_available": "Online", "payload_not_available": "Offline" },
                { "topic": format!("{base}/LWT"), "payload_available": "Online", "payload_not_available": "Offline" },
            ],
            "device": {
                "identifiers": [node],
                "name": format!("Aurora {name}"),
                "manufacturer": "Power-One / ABB",
                "model": info.model.typedesc,
                "serial_number": info.serial,
                "sw_version": info.fwversion,
            },
        });
        if let (Value::Object(payload), Value::Object(extra)) = (&mut payload, extra) {
            payload.extend(extra);
        }
        (
            format!("{discovery_prefix}/sensor/{node}/{key}/config"),
            payload,
        )
    };

    let measurements = MEASUREMENTS.iter().map(|m| {
        let mut extra = json!({ "state_class": "measurement", "unit_of_measurement": m.unit });
        if let Some(class) = m.device_class {
            extra["device_class"] = class.into();
        }
        entity(m.key, m.name, "dsp", extra)
    });
    let counters = COUNTERS.iter().map(|c| {
        let state_class = if c.key == "total" {
            "total"
        } else {
            "total_increasing"
        };
        let extra = json!({
            "device_class": "energy",
            "state_class": state_class,
            "unit_of_measurement": "kWh",
        });
        entity(c.key, c.name, "energy", extra)
    });
    let states = [("globaldesc", "State"), ("alarmdesc", "Alarm")]
        .into_iter()
        .map(|(key, entity_name)| {
            entity(
                key,
                entity_name,
                "state",
                json!({ "entity_category": "diagnostic" }),
            )
        });

    measurements.chain(counters).chain(states).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::inverter::Model;

    #[test]
    fn one_entity_per_value() {
        let model = Model {
            typeid: "1".into(),
            typedesc: "Aurora 3.0kW new",
            gridid: "E".into(),
            griddesc: "VDE0126",
            trafoid: "N".into(),
            trafodesc: "Transformerless Version",
            versionid: "N".into(),
            versiondesc: "Photovoltaic version",
        };
        let mut info = Info {
            model,
            partnumber: "P".into(),
            serial: "123456".into(),
            manudate: "2010-27".into(),
            fwversion: "C.0.2.2".into(),
        };
        let all = messages(
            "homeassistant",
            "aurora/WR1",
            "aurora/bridge/LWT",
            "WR1",
            &info,
        );
        assert_eq!(all.len(), MEASUREMENTS.len() + COUNTERS.len() + 2);
        let (topic, payload) = &all[0];
        assert_eq!(topic, "homeassistant/sensor/aurora2mqtt_123456/GV/config");
        assert_eq!(payload["value_template"], "{{ value_json.GV }}");
        assert_eq!(payload["state_topic"], "aurora/WR1/dsp");

        info.serial = "#/+".into();
        assert!(messages("homeassistant", "aurora/WR1", "b", "WR1", &info).is_empty());
    }
}
