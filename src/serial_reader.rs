use std::{
    io::{self, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use regex::Regex;

#[derive(Debug, Clone)]
pub struct SensorReading {
    pub bpm: f32,
    pub spo2: Option<f32>,
    pub ir: Option<f32>,
    pub avg_bpm: Option<f32>,
    pub raw_line: String,
    pub received_at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSensorReading {
    pub bpm: f32,
    pub spo2: Option<f32>,
    pub ir: Option<f32>,
    pub avg_bpm: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HapticStatus {
    pub enabled: Option<bool>,
    pub active: Option<bool>,
    pub intensity: Option<f32>,
}

#[derive(Debug, Clone)]
pub enum SerialEvent {
    Connected(String),
    Reading(SensorReading),
    HapticStatus(HapticStatus),
    Log(String),
    Disconnected(String),
}

pub fn spawn_serial_reader(
    port_name: String,
    baud_rate: u32,
    stop: Arc<AtomicBool>,
    command_rx: Receiver<String>,
    tx: Sender<SerialEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let port_result = serialport::new(&port_name, baud_rate)
            .timeout(Duration::from_millis(100))
            .open();

        let Ok(mut port) = port_result else {
            let error = port_result
                .err()
                .map_or_else(|| "unknown serial error".to_owned(), |err| err.to_string());
            let _ = tx.send(SerialEvent::Disconnected(format!(
                "Could not open {port_name}: {error}"
            )));
            return;
        };

        let _ = tx.send(SerialEvent::Connected(format!(
            "Connected to {port_name} at {baud_rate} baud"
        )));

        let mut read_buf = [0_u8; 128];
        let mut line = String::new();

        while !stop.load(Ordering::Relaxed) {
            loop {
                match command_rx.try_recv() {
                    Ok(mut command) => {
                        if !command.ends_with('\n') {
                            command.push('\n');
                        }

                        if let Err(err) = port.write_all(command.as_bytes()) {
                            let _ = tx.send(SerialEvent::Disconnected(format!(
                                "Serial write failed on {port_name}: {err}"
                            )));
                            return;
                        }

                        let _ = tx.send(SerialEvent::Log(format!(
                            "Sent command: {}",
                            command.trim()
                        )));
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break,
                }
            }

            match port.read(&mut read_buf) {
                Ok(bytes_read) => {
                    for byte in &read_buf[..bytes_read] {
                        match *byte {
                            b'\n' => {
                                let candidate = line.trim().to_owned();
                                line.clear();

                                if candidate.is_empty() {
                                    continue;
                                }

                                match parse_sensor_line(&candidate) {
                                    Some(parsed) => {
                                        let _ = tx.send(SerialEvent::Reading(SensorReading {
                                            bpm: parsed.bpm,
                                            spo2: parsed.spo2,
                                            ir: parsed.ir,
                                            avg_bpm: parsed.avg_bpm,
                                            raw_line: candidate,
                                            received_at: Instant::now(),
                                        }));
                                    }
                                    None => {
                                        if let Some(status) = parse_haptic_status_line(&candidate) {
                                            let _ = tx.send(SerialEvent::HapticStatus(status));
                                        } else {
                                            let _ = tx.send(SerialEvent::Log(format!(
                                                "Ignored serial line: {candidate}"
                                            )));
                                        }
                                    }
                                }
                            }
                            b'\r' => {}
                            byte if !byte.is_ascii_control() => {
                                line.push(byte as char);
                                if line.len() > 512 {
                                    line.clear();
                                    let _ = tx.send(SerialEvent::Log(
                                        "Serial line was too long and was discarded".to_owned(),
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(ref err) if err.kind() == io::ErrorKind::TimedOut => {}
                Err(err) => {
                    let _ = tx.send(SerialEvent::Disconnected(format!(
                        "Serial read failed on {port_name}: {err}"
                    )));
                    return;
                }
            }
        }

        let _ = tx.send(SerialEvent::Disconnected(format!(
            "Disconnected from {port_name}"
        )));
    })
}

pub fn parse_sensor_line(line: &str) -> Option<ParsedSensorReading> {
    if let Some(parsed) = parse_json_sensor_line(line) {
        return Some(parsed);
    }

    let labeled_bpm =
        Regex::new(r"(?i)\b(?:bpm|hr|heart\s*rate|pulse)\b\s*[:=]?\s*(-?\d+(?:\.\d+)?)").ok()?;
    let labeled_spo2 =
        Regex::new(r"(?i)\b(?:spo2|sp02|o2|oxygen)\b\s*[:=]?\s*(-?\d+(?:\.\d+)?)").ok()?;
    let numbers = Regex::new(r"-?\d+(?:\.\d+)?").ok()?;

    let bpm = labeled_bpm
        .captures(line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<f32>().ok());
    let spo2 = labeled_spo2
        .captures(line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<f32>().ok());

    match (bpm, spo2) {
        (Some(bpm), Some(spo2)) if plausible(bpm, spo2) => Some(ParsedSensorReading {
            bpm,
            spo2: Some(spo2),
            ir: None,
            avg_bpm: None,
        }),
        _ => {
            let parsed: Vec<f32> = numbers
                .find_iter(line)
                .filter_map(|m| m.as_str().parse::<f32>().ok())
                .collect();

            if parsed.len() >= 2 && plausible(parsed[0], parsed[1]) {
                Some(ParsedSensorReading {
                    bpm: parsed[0],
                    spo2: Some(parsed[1]),
                    ir: None,
                    avg_bpm: None,
                })
            } else {
                None
            }
        }
    }
}

pub fn parse_haptic_status_line(line: &str) -> Option<HapticStatus> {
    let enabled = json_bool(line, "haptic_enabled");
    let active = json_bool(line, "haptic_active");
    let intensity = json_number(line, "haptic_intensity");

    if enabled.is_none() && active.is_none() && intensity.is_none() {
        return None;
    }

    Some(HapticStatus {
        enabled,
        active,
        intensity,
    })
}

fn parse_json_sensor_line(line: &str) -> Option<ParsedSensorReading> {
    let bpm = json_number(line, "bpm").filter(|value| plausible_bpm(*value));
    let avg_bpm = json_number(line, "avg_bpm").filter(|value| plausible_bpm(*value));
    let spo2 = json_number(line, "spo2").filter(|value| plausible_spo2(*value));
    let ir = json_number(line, "ir");

    let bpm = bpm.or(avg_bpm)?;

    Some(ParsedSensorReading {
        bpm,
        spo2,
        ir,
        avg_bpm,
    })
}

fn json_bool(line: &str, key: &str) -> Option<bool> {
    let pattern = format!(
        r#"(?i)(?:^|[{{,]\s*)"?{}"?\s*:\s*(true|false|0|1)"#,
        regex::escape(key)
    );
    Regex::new(&pattern)
        .ok()?
        .captures(line)
        .and_then(|caps| caps.get(1))
        .map(|m| matches!(m.as_str().to_ascii_lowercase().as_str(), "true" | "1"))
}

fn json_number(line: &str, key: &str) -> Option<f32> {
    let pattern = format!(
        r#"(?i)(?:^|[{{,]\s*)"?{}"?\s*:\s*(-?\d+(?:\.\d+)?)"#,
        regex::escape(key)
    );
    Regex::new(&pattern)
        .ok()?
        .captures(line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<f32>().ok())
}

fn plausible(bpm: f32, spo2: f32) -> bool {
    plausible_bpm(bpm) && plausible_spo2(spo2)
}

fn plausible_bpm(bpm: f32) -> bool {
    (20.0..=240.0).contains(&bpm)
}

fn plausible_spo2(spo2: f32) -> bool {
    (50.0..=100.0).contains(&spo2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(
        bpm: f32,
        spo2: Option<f32>,
        ir: Option<f32>,
        avg_bpm: Option<f32>,
    ) -> Option<ParsedSensorReading> {
        Some(ParsedSensorReading {
            bpm,
            spo2,
            ir,
            avg_bpm,
        })
    }

    #[test]
    fn parses_common_labeled_formats() {
        assert_eq!(
            parse_sensor_line("BPM: 74, SpO2: 98"),
            parsed(74.0, Some(98.0), None, None)
        );
        assert_eq!(
            parse_sensor_line("HR=82 SPO2=97"),
            parsed(82.0, Some(97.0), None, None)
        );
        assert_eq!(
            parse_sensor_line("Heart rate: 91.5 bpm / oxygen: 96%"),
            parsed(91.5, Some(96.0), None, None)
        );
    }

    #[test]
    fn parses_csv_fallback() {
        assert_eq!(
            parse_sensor_line("72,99"),
            parsed(72.0, Some(99.0), None, None)
        );
    }

    #[test]
    fn parses_current_arduino_json_format() {
        assert_eq!(
            parse_sensor_line(r#"{"ir":50123,"bpm":76.4,"avg_bpm":74}"#),
            parsed(76.4, None, Some(50123.0), Some(74.0))
        );
    }

    #[test]
    fn uses_average_bpm_when_instant_bpm_is_not_ready() {
        assert_eq!(
            parse_sensor_line(r#"{"ir":50123,"bpm":0.0,"avg_bpm":74}"#),
            parsed(74.0, None, Some(50123.0), Some(74.0))
        );
    }

    #[test]
    fn prefers_valid_instant_bpm_over_average() {
        assert_eq!(
            parse_sensor_line(r#"{"bpm":81,"avg_bpm":74,"spo2":97}"#),
            parsed(81.0, Some(97.0), None, Some(74.0))
        );
    }

    #[test]
    fn accepts_case_insensitive_labels_and_decimal_values() {
        assert_eq!(
            parse_sensor_line("pulse = 63.5 OXYGEN = 95.5"),
            parsed(63.5, Some(95.5), None, None)
        );
    }

    #[test]
    fn rejects_implausible_values() {
        assert_eq!(parse_sensor_line("BPM: 5, SpO2: 120"), None);
        assert_eq!(parse_sensor_line("19,98"), None);
        assert_eq!(parse_sensor_line("75,49"), None);
        assert_eq!(parse_sensor_line("no sensor values here"), None);
    }

    #[test]
    fn json_without_a_valid_bpm_is_rejected() {
        assert_eq!(parse_sensor_line(r#"{"ir":50123,"bpm":0}"#), None);
    }

    #[test]
    fn parses_haptic_status_json() {
        assert_eq!(
            parse_haptic_status_line(
                r#"{"haptic_enabled":true,"haptic_active":false,"haptic_intensity":160}"#
            ),
            Some(HapticStatus {
                enabled: Some(true),
                active: Some(false),
                intensity: Some(160.0),
            })
        );
    }

    #[test]
    fn parses_numeric_haptic_booleans_and_partial_updates() {
        assert_eq!(
            parse_haptic_status_line(r#"{"haptic_enabled":1}"#),
            Some(HapticStatus {
                enabled: Some(true),
                active: None,
                intensity: None,
            })
        );
        assert_eq!(
            parse_haptic_status_line(r#"{"haptic_active":0,"haptic_intensity":42.5}"#),
            Some(HapticStatus {
                enabled: None,
                active: Some(false),
                intensity: Some(42.5),
            })
        );
    }

    #[test]
    fn ignores_lines_without_haptic_fields() {
        assert_eq!(parse_haptic_status_line(r#"{"bpm":76}"#), None);
    }
}
