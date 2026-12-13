// SPDX-License-Identifier: GPL-2.0-or-later
//! Request/response handling on a serial bus and decoding of inverter data.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::protocol::{self as proto, Payload, command};

/// Unix time of 2000-01-01T00:00:00Z, the inverter clock's epoch.
const EPOCH_2000: i64 = 946_684_800;

/// A byte stream to one or more inverters.
pub trait Link: Read + Write {
    /// Discards stale input so a late answer is not taken for the next one.
    fn flush_input(&mut self) -> io::Result<()>;
}

impl Link for Box<dyn serialport::SerialPort> {
    fn flush_input(&mut self) -> io::Result<()> {
        Ok(self.clear(serialport::ClearBuffer::Input)?)
    }
}

#[derive(Debug)]
pub enum Error {
    /// The serial device itself failed; it should be reopened.
    Io(io::Error),
    /// No answer with a valid checksum.
    NoResponse,
    /// The inverter refused the request.
    Refused(u8),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "serial I/O error: {e}"),
            Self::NoResponse => f.write_str("no valid response"),
            Self::Refused(code) => {
                write!(
                    f,
                    "request refused: {} ({code})",
                    proto::transmission_state(*code)
                )
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub struct Bus<L> {
    pub link: L,
    pub timeout: Duration,
    pub attempts: u32,
}

impl<L: Link> Bus<L> {
    /// Sends a request and returns the first answer with a valid checksum.
    fn exchange(&mut self, address: u8, command: u8, params: &[u8]) -> Result<Payload, Error> {
        let frame = proto::request(address, command, params);
        for _ in 0..self.attempts {
            self.link.flush_input()?;
            self.link.write_all(&frame)?;
            self.link.flush()?;
            if let Some(payload) = self.receive()?.as_ref().and_then(proto::verify) {
                return Ok(payload);
            }
            log::debug!("address {address}, command {command}: no valid response");
        }
        Err(Error::NoResponse)
    }

    fn receive(&mut self) -> Result<Option<[u8; proto::RESPONSE_LEN]>, Error> {
        let mut buf = [0; proto::RESPONSE_LEN];
        let mut len = 0;
        let deadline = Instant::now() + self.timeout;
        while len < buf.len() && Instant::now() < deadline {
            match self.link.read(&mut buf[len..]) {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(e) if e.kind() == io::ErrorKind::TimedOut => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok((len == buf.len()).then_some(buf))
    }

    /// Like `exchange`, for commands whose first byte is a transmission state.
    fn query(&mut self, address: u8, command: u8, params: &[u8]) -> Result<Payload, Error> {
        let mut refused = proto::STATE_RETRY;
        for _ in 0..self.attempts {
            let payload = self.exchange(address, command, params)?;
            match payload[0] {
                0 => return Ok(payload),
                proto::STATE_RETRY => {}
                code => {
                    refused = code;
                    break;
                }
            }
        }
        Err(Error::Refused(refused))
    }

    pub fn state(&mut self, address: u8) -> Result<State, Error> {
        let p = self.query(address, command::STATE, &[])?;
        Ok(State {
            globalid: p[1],
            globaldesc: proto::global_state(p[1]),
            inverterid: p[2],
            inverterdesc: proto::inverter_state(p[2]),
            dcdc1id: p[3],
            dcdc1desc: proto::dcdc_state(p[3]),
            dcdc2id: p[4],
            dcdc2desc: proto::dcdc_state(p[4]),
            alarmid: p[5],
            alarmdesc: proto::alarm_state(p[5]),
        })
    }

    pub fn info(&mut self, address: u8) -> Result<Info, Error> {
        let m = self.query(address, command::VERSION, &[])?;
        let model = Model {
            typeid: ascii(&m[2..3]),
            typedesc: proto::model_type(m[2]),
            gridid: ascii(&m[3..4]),
            griddesc: proto::grid_standard(m[3]),
            trafoid: ascii(&m[4..5]),
            trafodesc: proto::transformer(m[4]),
            versionid: ascii(&m[5..6]),
            versiondesc: proto::source_type(m[5]),
        };
        // Part and serial number answers are six characters, without a state byte.
        let partnumber = ascii(&self.exchange(address, command::PART_NUMBER, &[])?);
        let serial = ascii(&self.exchange(address, command::SERIAL_NUMBER, &[])?);
        let d = self.query(address, command::MANUFACTURING_DATE, &[])?;
        let manudate = format!("20{}-{}", ascii(&d[4..6]), ascii(&d[2..4]));
        let f = self.query(address, command::FIRMWARE, &[])?;
        let fwversion = [2, 3, 4, 5].map(|i| ascii(&f[i..=i])).join(".");
        Ok(Info {
            model,
            partnumber,
            serial,
            manudate,
            fwversion,
        })
    }

    /// Reads all measurements. A value the inverter does not deliver is `null`.
    pub fn dsp(&mut self, address: u8) -> Result<Map<String, Value>, Error> {
        let mut values = Map::new();
        for m in MEASUREMENTS {
            // Second parameter 0: values of this module, not of a whole system.
            let answer = self.query(address, command::DSP_MEASURE, &[m.id, 0]);
            let value =
                optional(answer)?.map(|p| round(f64::from(proto::value_f32(&p)), m.decimals));
            values.insert(m.key.into(), value.into());
        }
        Ok(values)
    }

    /// Reads the energy counters in kWh.
    pub fn energy(&mut self, address: u8) -> Result<Map<String, Value>, Error> {
        let mut values = Map::new();
        for c in COUNTERS {
            let answer = self.query(address, command::ENERGY, &[c.id]);
            let value =
                optional(answer)?.map(|p| round(f64::from(proto::value_u32(&p)) / 1000.0, 3));
            values.insert(c.key.into(), value.into());
        }
        Ok(values)
    }

    /// Sets the inverter clock if it is off by more than `max_drift` seconds.
    /// Returns the deviation in seconds if the clock was changed.
    pub fn sync_clock(
        &mut self,
        address: u8,
        utc_offset: i64,
        max_drift: u64,
    ) -> Result<Option<i64>, Error> {
        let p = self.query(address, command::TIME_GET, &[])?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or_default();
        let wanted = now - EPOCH_2000 + utc_offset;
        let drift = i64::from(proto::value_u32(&p)) - wanted;
        if drift.unsigned_abs() <= max_drift {
            return Ok(None);
        }
        // A host clock before 2000 (no RTC, no NTP yet) must not be written.
        let Ok(seconds) = u32::try_from(wanted) else {
            return Ok(None);
        };
        self.query(address, command::TIME_SET, &seconds.to_be_bytes())?;
        Ok(Some(drift))
    }
}

/// Turns a missing or refused value into `None`; device failures stay errors.
fn optional(answer: Result<Payload, Error>) -> Result<Option<Payload>, Error> {
    match answer {
        Ok(p) => Ok(Some(p)),
        Err(Error::Io(e)) => Err(Error::Io(e)),
        Err(e) => {
            log::debug!("value not available: {e}");
            Ok(None)
        }
    }
}

/// Printable ASCII only: these strings end up in MQTT payloads and logs.
fn ascii(bytes: &[u8]) -> String {
    bytes
        .iter()
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|&b| char::from(b))
        .collect::<String>()
        .trim()
        .to_owned()
}

fn round(value: f64, decimals: i32) -> f64 {
    let factor = 10f64.powi(decimals);
    (value * factor).round() / factor
}

pub struct Measurement {
    pub key: &'static str,
    id: u8,
    decimals: i32,
    pub name: &'static str,
    pub unit: &'static str,
    pub device_class: Option<&'static str>,
}

const fn measurement(
    key: &'static str,
    id: u8,
    decimals: i32,
    name: &'static str,
    unit: &'static str,
    device_class: Option<&'static str>,
) -> Measurement {
    Measurement {
        key,
        id,
        decimals,
        name,
        unit,
        device_class,
    }
}

const V: Option<&str> = Some("voltage");
const A: Option<&str> = Some("current");
const W: Option<&str> = Some("power");
const C: Option<&str> = Some("temperature");

pub const MEASUREMENTS: &[Measurement] = &[
    measurement("GV", 1, 0, "Grid voltage", "V", V),
    measurement("GC", 2, 3, "Grid current", "A", A),
    measurement("GP", 3, 0, "Grid power", "W", W),
    measurement("GF", 4, 3, "Grid frequency", "Hz", Some("frequency")),
    measurement("I1P", 8, 0, "Input 1 power", "W", W),
    measurement("I2P", 9, 0, "Input 2 power", "W", W),
    measurement("IT", 21, 2, "Inverter temperature", "°C", C),
    measurement("BT", 22, 2, "Booster temperature", "°C", C),
    measurement("I1V", 23, 0, "Input 1 voltage", "V", V),
    measurement("I1C", 25, 3, "Input 1 current", "A", A),
    measurement("I2V", 26, 0, "Input 2 voltage", "V", V),
    measurement("I2C", 27, 3, "Input 2 current", "A", A),
    measurement("RISO", 30, 3, "Isolation resistance", "MΩ", None),
    measurement("PEAK", 34, 0, "Peak power", "W", W),
    measurement("PEAKTODAY", 35, 0, "Peak power today", "W", W),
];

pub struct Counter {
    pub key: &'static str,
    id: u8,
    pub name: &'static str,
}

pub const COUNTERS: &[Counter] = &[
    Counter {
        key: "daily",
        id: 0,
        name: "Daily energy",
    },
    Counter {
        key: "weekly",
        id: 1,
        name: "Weekly energy",
    },
    Counter {
        key: "month",
        id: 3,
        name: "Month energy",
    },
    Counter {
        key: "year",
        id: 4,
        name: "Year energy",
    },
    Counter {
        key: "total",
        id: 5,
        name: "Total energy",
    },
    Counter {
        key: "partial",
        id: 6,
        name: "Partial energy",
    },
];

#[derive(Serialize)]
pub struct State {
    pub globalid: u8,
    pub globaldesc: &'static str,
    pub inverterid: u8,
    pub inverterdesc: &'static str,
    pub dcdc1id: u8,
    pub dcdc1desc: &'static str,
    pub dcdc2id: u8,
    pub dcdc2desc: &'static str,
    pub alarmid: u8,
    pub alarmdesc: &'static str,
}

#[derive(Serialize, Clone)]
pub struct Model {
    pub typeid: String,
    pub typedesc: &'static str,
    pub gridid: String,
    pub griddesc: &'static str,
    pub trafoid: String,
    pub trafodesc: &'static str,
    pub versionid: String,
    pub versiondesc: &'static str,
}

#[derive(Serialize, Clone)]
pub struct Info {
    pub model: Model,
    pub partnumber: String,
    pub serial: String,
    pub manudate: String,
    pub fwversion: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Answers each request with the next scripted response; `None` stays silent.
    #[derive(Default)]
    struct Script {
        answers: VecDeque<Option<[u8; 8]>>,
        pending: VecDeque<u8>,
        sent: Vec<Vec<u8>>,
    }

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pending.is_empty() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            // Deliver in small chunks, as a real UART does.
            let n = buf.len().min(3).min(self.pending.len());
            for (dst, src) in buf.iter_mut().zip(self.pending.drain(..n)) {
                *dst = src;
            }
            Ok(n)
        }
    }

    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.push(buf.to_vec());
            if let Some(Some(answer)) = self.answers.pop_front() {
                self.pending.extend(answer);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Link for Script {
        fn flush_input(&mut self) -> io::Result<()> {
            self.pending.clear();
            Ok(())
        }
    }

    fn answer(payload: Payload) -> Option<[u8; 8]> {
        let crc = crc::Crc::<u16>::new(&crc::CRC_16_IBM_SDLC)
            .checksum(&payload)
            .to_le_bytes();
        let mut frame = [0; 8];
        frame[..6].copy_from_slice(&payload);
        frame[6..].copy_from_slice(&crc);
        Some(frame)
    }

    fn bus(answers: Vec<Option<[u8; 8]>>) -> Bus<Script> {
        Bus {
            link: Script {
                answers: answers.into(),
                ..Script::default()
            },
            timeout: Duration::from_millis(50),
            attempts: 3,
        }
    }

    #[test]
    fn retries_after_silence_and_bad_checksum() {
        let mut bad = answer([0, 6, 2, 2, 2, 0]).unwrap();
        bad[7] ^= 0xff;
        let mut bus = bus(vec![None, Some(bad), answer([0, 6, 2, 2, 2, 0])]);
        let state = bus.state(2).unwrap();
        assert_eq!(state.globaldesc, "Run");
        assert_eq!(state.dcdc1desc, "MPPT");
        assert_eq!(bus.link.sent.len(), 3);
    }

    #[test]
    fn gives_up_after_the_configured_attempts() {
        let mut bus = bus(vec![None; 5]);
        assert!(matches!(bus.state(2), Err(Error::NoResponse)));
        assert_eq!(bus.link.sent.len(), 3);
    }

    #[test]
    fn refusal_is_reported_and_retry_state_is_retried() {
        let mut refused = bus(vec![answer([51, 0, 0, 0, 0, 0])]);
        assert!(matches!(refused.state(2), Err(Error::Refused(51))));

        let mut retried = bus(vec![
            answer([58, 0, 0, 0, 0, 0]),
            answer([0, 6, 2, 2, 2, 0]),
        ]);
        assert!(retried.state(2).is_ok());
    }

    #[test]
    fn decodes_device_information() {
        let mut bus = bus(vec![
            answer([0, 6, b'1', b'E', b'N', b'N']),
            answer(*b"-3G79-"),
            answer(*b"123456"),
            answer([0, 6, b'2', b'7', b'1', b'0']),
            answer([0, 6, b'C', b'0', b'2', b'2']),
        ]);
        let info = bus.info(2).unwrap();
        assert_eq!(info.model.typedesc, "Aurora 3.0kW new");
        assert_eq!(info.model.griddesc, "VDE0126");
        assert_eq!(info.partnumber, "-3G79-");
        assert_eq!(info.serial, "123456");
        assert_eq!(info.manudate, "2010-27");
        assert_eq!(info.fwversion, "C.0.2.2");
    }

    #[test]
    fn missing_measurements_become_null() {
        let mut answers = vec![answer([0, 6, 0x43, 0x66, 0x80, 0x00])];
        answers.push(answer([52, 6, 0, 0, 0, 0]));
        let mut bus = bus(answers);
        let values = bus.dsp(2).unwrap();
        assert_eq!(values["GV"], 231.0);
        assert!(values["GC"].is_null());
        assert_eq!(values.len(), MEASUREMENTS.len());
    }

    #[test]
    fn energy_is_converted_to_kwh() {
        let mut bus = bus(vec![answer([0, 6, 0x00, 0x00, 0x30, 0x39])]);
        assert_eq!(bus.energy(2).unwrap()["daily"], 12.345);
    }

    #[test]
    fn clock_is_only_written_when_it_drifts() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let now = u32::try_from(i64::try_from(now).unwrap() - EPOCH_2000 + 3600).unwrap();
        let time = |t: u32| {
            let [a, b, c, d] = t.to_be_bytes();
            answer([0, 6, a, b, c, d])
        };

        let mut in_sync = bus(vec![time(now - 5)]);
        assert_eq!(in_sync.sync_clock(2, 3600, 60).unwrap(), None);
        assert_eq!(in_sync.link.sent.len(), 1);

        let mut behind = bus(vec![time(now - 600), answer([0, 6, 0, 0, 0, 0])]);
        assert!(behind.sync_clock(2, 3600, 60).unwrap().unwrap() <= -600);
        assert_eq!(behind.link.sent[1][1], command::TIME_SET);
    }
}
