// SPDX-License-Identifier: GPL-2.0-or-later
//! Aurora inverter protocol (rel. 4.7): framing, checksum and value tables.
//!
//! Requests are 8 bytes plus CRC, responses 6 bytes plus CRC. Responses carry no
//! address, so only one request may be outstanding on a bus.

use crc::{CRC_16_IBM_SDLC, Crc};

/// CRC-16/X-25, the "CCITT" checksum described in the protocol document.
const CRC: Crc<u16> = Crc::<u16>::new(&CRC_16_IBM_SDLC);

pub const REQUEST_LEN: usize = 10;
pub const RESPONSE_LEN: usize = 8;
/// Response payload without checksum.
pub type Payload = [u8; 6];

pub mod command {
    pub const STATE: u8 = 50;
    pub const PART_NUMBER: u8 = 52;
    pub const VERSION: u8 = 58;
    pub const DSP_MEASURE: u8 = 59;
    pub const SERIAL_NUMBER: u8 = 63;
    pub const MANUFACTURING_DATE: u8 = 65;
    pub const TIME_GET: u8 = 70;
    /// Not part of the published protocol document, but widely used.
    pub const TIME_SET: u8 = 71;
    pub const FIRMWARE: u8 = 72;
    pub const ENERGY: u8 = 78;
}

/// Transmission state "variable not available, retry".
pub const STATE_RETRY: u8 = 58;

pub fn request(address: u8, command: u8, params: &[u8]) -> [u8; REQUEST_LEN] {
    let mut frame = [0; REQUEST_LEN];
    frame[0] = address;
    frame[1] = command;
    for (dst, src) in frame[2..8].iter_mut().zip(params) {
        *dst = *src;
    }
    let crc = CRC.checksum(&frame[..8]).to_le_bytes();
    frame[8..].copy_from_slice(&crc);
    frame
}

/// Returns the payload if the checksum matches.
pub fn verify(response: &[u8; RESPONSE_LEN]) -> Option<Payload> {
    let [a, b, c, d, e, f, lo, hi] = *response;
    let payload = [a, b, c, d, e, f];
    (CRC.checksum(&payload).to_le_bytes() == [lo, hi]).then_some(payload)
}

/// Big-endian 32 bit value in payload bytes 2..6.
pub fn value_u32(p: &Payload) -> u32 {
    u32::from_be_bytes([p[2], p[3], p[4], p[5]])
}

/// Big-endian IEEE 754 float in payload bytes 2..6.
pub fn value_f32(p: &Payload) -> f32 {
    f32::from_bits(value_u32(p))
}

pub fn transmission_state(code: u8) -> &'static str {
    match code {
        0 => "Everything is OK",
        51 => "Command is not implemented",
        52 => "Variable does not exist",
        53 => "Variable value is out of range",
        54 => "EEprom not accessible",
        55 => "Not Toggled Service Mode",
        56 => "Can not send the command to internal micro",
        57 => "Command not Executed",
        58 => "The variable is not available, retry",
        _ => "unknown",
    }
}

pub fn global_state(code: u8) -> &'static str {
    match code {
        0 => "Sending Parameters",
        1 => "Wait Sun/Grid",
        2 => "Checking Grid",
        3 => "Measuring Riso",
        4 => "DcDc Start",
        5 => "Inverter Start",
        6 => "Run",
        7 => "Recovery",
        8 => "Pause",
        9 => "Ground Fault",
        10 => "OTH Fault",
        11 => "Address Setting",
        12 => "Self Test",
        13 => "Self Test Fail",
        14 => "Sensor Test + Measure Riso",
        15 => "Leak Fault",
        16 => "Waiting for manual reset",
        17 => "Internal Error E026",
        18 => "Internal Error E027",
        19 => "Internal Error E028",
        20 => "Internal Error E029",
        21 => "Internal Error E030",
        22 => "Sending Wind Table",
        23 => "Failed Sending Table",
        24 => "UTH Fault",
        25 => "Remote Off",
        26 => "Interlock Fail",
        27 => "Executing Autotest",
        30 => "Waiting Sun",
        31 => "Temperature Fault",
        32 => "Fan Stucked",
        33 => "Int. Com. Fail",
        34 => "Slave Insertion",
        35 => "DC Switch Open",
        36 => "TRAS Switch Open",
        37 => "MASTER Exclusion",
        38 => "Auto Exclusion",
        98 => "Erasing Internal EEprom",
        99 => "Erasing External EEprom",
        100 => "Counting EEprom",
        101 => "Freeze",
        _ => "unknown",
    }
}

pub fn dcdc_state(code: u8) -> &'static str {
    match code {
        0 => "DcDc Off",
        1 => "Ramp Start",
        2 => "MPPT",
        4 => "Input Over Current",
        5 => "Input Under Voltage",
        6 => "Input Over Voltage",
        7 => "Input Low",
        8 => "No Parameters",
        9 => "Bulk Over Voltage",
        10 => "Communication Error",
        11 => "Ramp Fail",
        12 => "Internal Error",
        13 => "Input mode Error",
        14 => "Ground Fault",
        15 => "Inverter Fail",
        16 => "DcDc IGBT Sat",
        17 => "DcDc ILEAK Fail",
        18 => "DcDc Grid Fail",
        19 => "DcDc Comm. Error",
        _ => "unknown",
    }
}

pub fn inverter_state(code: u8) -> &'static str {
    match code {
        0 => "Stand By",
        1 => "Checking Grid",
        2 => "Run",
        3 => "Bulk Over Voltage",
        4 => "Out Over Current",
        5 => "IGBT Sat",
        6 => "Bulk Under Voltage",
        7 => "Degauss Error",
        8 => "No Parameters",
        9 => "Bulk Low",
        10 => "Grid Over Voltage",
        11 => "Communication Error",
        12 => "Degaussing",
        13 => "Starting",
        14 => "Bulk Cap Fail",
        15 => "Leak Fail",
        16 => "DcDc Fail",
        17 => "Ileak Sensor Fail",
        18 => "SelfTest: relay inverter",
        19 => "SelfTest: wait for sensor test",
        20 => "SelfTest: test relay DcDc + sensor",
        21 => "SelfTest: relay inverter fail",
        22 => "SelfTest: timeout fail",
        23 => "SelfTest: relay DcDc fail",
        24 => "Self Test 1",
        25 => "Waiting self test start",
        26 => "Dc Injection",
        27 => "Self Test 2",
        28 => "Self Test 3",
        29 => "Self Test 4",
        30 | 31 => "Internal Error",
        40 => "Forbidden State",
        41 => "Input Under Current",
        42 => "Zero Power",
        43 => "Grid Not Present",
        44 => "Waiting Start",
        45 => "MPPT",
        46 => "Grid Fail",
        47 => "Input Over Current",
        _ => "unknown",
    }
}

pub fn alarm_state(code: u8) -> &'static str {
    match code {
        0 => "No Alarm",
        1 | 5 => "Sun Low (W001)",
        2 => "Input Over Current (E001)",
        3 => "Input Under Voltage (W002)",
        4 => "Input Over Voltage (E002)",
        6 => "No Parameters (E003)",
        7 => "Bulk Over Voltage (E004)",
        8 => "Comm. Error (E005)",
        9 => "Output Over Current (E006)",
        10 => "IGBT Sat (E007)",
        11 => "Bulk Under Voltage (W011)",
        12 => "Internal Error (E009)",
        13 => "Grid Fail (W003)",
        14 => "Bulk Low (E010)",
        15 => "Ramp Fail (E011)",
        16 | 26 => "DcDc Fail (E012)",
        17 => "Wrong Mode (E013)",
        18 => "Ground Fault",
        19 => "Over Temp. (E014)",
        20 => "Bulk Cap Fail (E015)",
        21 => "Inverter Fail (E016)",
        22 => "Start Timeout (E017)",
        23 => "Ground Fault (E018)",
        24 => "Degauss error",
        25 => "Ileak sens. fail (E019)",
        27 => "Self Test Error 1 (E020)",
        28 => "Self Test Error 2 (E021)",
        29 => "Self Test Error 3 (E019)",
        30 => "Self Test Error 4 (E022)",
        31 => "DC inj error (E023)",
        32 => "Grid Over Voltage (W004)",
        33 => "Grid Under Voltage (W005)",
        34 => "Grid Over Frequency (W006)",
        35 => "Grid Under Frequency (W007)",
        36 => "Z grid Hi (W008)",
        37 => "Internal error (E024)",
        38 => "Riso Low (E025)",
        39 => "Vref Error (E026)",
        40 => "Error Meas V (E027)",
        41 => "Error Meas F (E028)",
        42 => "Error Meas Z (E029)",
        43 => "Error Meas Ileak (E030)",
        44 => "Error Read V (E031)",
        45 => "Error Read I (E032)",
        46 => "Table fail (W009)",
        47 => "Fan fail (W010)",
        48 => "UTH (E033)",
        49 => "Interlock fail (E034)",
        50 => "Remote Off (E035)",
        51 => "Vout Avg error (E036)",
        52 => "Battery Low (W012)",
        53 => "Clk fail (W013)",
        54 => "Input UC (E037)",
        55 => "Zero Power (W014)",
        56 => "Fan Stucked (E038)",
        57 => "DC Switch Open (E039)",
        58 => "Tras Switch Open (E040)",
        59 => "AC Switch Open (E041)",
        60 => "Bulk UV (E042)",
        61 => "Autoexclusion (E043)",
        62 => "Grid df/dt (W015)",
        63 => "Den switch Open (W016)",
        64 => "Jbox fail (W017)",
        _ => "unknown",
    }
}

pub fn model_type(code: u8) -> &'static str {
    match code {
        b'i' => "Aurora 2kW indoor",
        b'o' => "Aurora 2kW outdoor",
        b'I' => "Aurora 3.6kW indoor",
        b'O' => "Aurora 3.0-3.6kW outdoor",
        b'5' => "Aurora 5.0kW outdoor",
        b'6' => "Aurora 6kW outdoor",
        b'P' => "3-phase interface (3G74)",
        b'C' => "Aurora 50kW module",
        b'4' => "Aurora 4.2kW new",
        b'3' => "Aurora 3.6kW new",
        b'2' => "Aurora 3.3kW new",
        b'1' => "Aurora 3.0kW new",
        b'D' => "Aurora 12.0kW",
        b'X' => "Aurora 10.0kW",
        _ => "unknown",
    }
}

pub fn grid_standard(code: u8) -> &'static str {
    match code {
        b'A' => "UL1741",
        b'E' => "VDE0126",
        b'S' => "DR 1663/2000",
        b'I' => "ENEL DK 5950",
        b'U' => "UK G83",
        b'K' => "AS 4777",
        b'F' => "VDE French Model",
        _ => "unknown",
    }
}

pub fn transformer(code: u8) -> &'static str {
    match code {
        b'N' => "Transformerless Version",
        b'T' => "Transformer Version",
        _ => "unknown",
    }
}

pub fn source_type(code: u8) -> &'static str {
    match code {
        b'W' => "Wind version",
        b'N' => "Photovoltaic version",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The algorithm exactly as printed in the protocol document.
    fn document_crc(data: &[u8]) -> [u8; 2] {
        let (mut lo, mut hi) = (0xffu8, 0xffu8);
        for &byte in data {
            let mut new = byte ^ lo;
            new ^= new << 4;
            let tmp = new >> 5;
            lo = hi;
            hi = new ^ tmp;
            lo ^= new << 3;
            lo ^= new >> 4;
        }
        [!lo, !hi]
    }

    #[test]
    fn crc_matches_the_protocol_document() {
        for data in [&b"123456789"[..], &[0; 8], &[2, 50, 0, 0, 0, 0, 0, 0]] {
            assert_eq!(CRC.checksum(data).to_le_bytes(), document_crc(data));
        }
        assert_eq!(CRC.checksum(b"123456789"), 0x906e);
    }

    #[test]
    fn request_is_padded_and_checksummed() {
        let frame = request(2, command::DSP_MEASURE, &[1]);
        assert_eq!(frame[..8], [2, 59, 1, 0, 0, 0, 0, 0]);
        assert_eq!(frame[8..], document_crc(&frame[..8]));
    }

    #[test]
    fn verify_rejects_corrupted_responses() {
        let mut response = [0, 6, 2, 2, 2, 0, 0, 0];
        let crc = document_crc(&response[..6]);
        response[6..].copy_from_slice(&crc);
        assert_eq!(verify(&response), Some([0, 6, 2, 2, 2, 0]));
        response[2] ^= 1;
        assert_eq!(verify(&response), None);
    }

    #[test]
    fn values_are_big_endian() {
        let p = [0, 6, 0x43, 0x66, 0x80, 0x00];
        assert_eq!(value_f32(&p), 230.5);
        assert_eq!(value_u32(&[0, 6, 0, 1, 0, 2]), 65_538);
    }
}
