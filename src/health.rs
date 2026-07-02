use std::time::{Duration, Instant};

use crate::serial_reader::SensorReading;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HealthLevel {
    Waiting,
    Normal,
    Watch,
    Alert,
    Critical,
}

impl HealthLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for sensor",
            Self::Normal => "Stable",
            Self::Watch => "Watch",
            Self::Alert => "Alert",
            Self::Critical => "Critical",
        }
    }

    pub fn is_notifiable(self) -> bool {
        matches!(self, Self::Alert | Self::Critical)
    }
}

#[derive(Debug, Clone)]
pub struct HealthThresholds {
    pub stale_after: Duration,
    pub spo2_watch: f32,
    pub spo2_alert: f32,
    pub spo2_critical: f32,
    pub bpm_low_watch: f32,
    pub bpm_low_alert: f32,
    pub bpm_low_critical: f32,
    pub bpm_high_watch: f32,
    pub bpm_high_alert: f32,
    pub bpm_high_critical: f32,
}

impl Default for HealthThresholds {
    fn default() -> Self {
        Self {
            stale_after: Duration::from_secs(8),
            spo2_watch: 95.0,
            spo2_alert: 92.0,
            spo2_critical: 88.0,
            bpm_low_watch: 60.0,
            bpm_low_alert: 50.0,
            bpm_low_critical: 45.0,
            bpm_high_watch: 100.0,
            bpm_high_alert: 120.0,
            bpm_high_critical: 140.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HealthCondition {
    pub level: HealthLevel,
    pub title: String,
    pub detail: String,
}

impl HealthCondition {
    pub fn waiting() -> Self {
        Self {
            level: HealthLevel::Waiting,
            title: "No live pulse oximeter data yet".to_owned(),
            detail: "Connect the Arduino serial port and keep the sensor steady.".to_owned(),
        }
    }
}

pub fn evaluate(
    reading: Option<&SensorReading>,
    now: Instant,
    thresholds: &HealthThresholds,
) -> HealthCondition {
    let Some(reading) = reading else {
        return HealthCondition::waiting();
    };

    if now.duration_since(reading.received_at) > thresholds.stale_after {
        return HealthCondition {
            level: HealthLevel::Alert,
            title: "Sensor signal lost".to_owned(),
            detail: "No fresh Arduino reading has arrived. Check USB, wiring, and finger contact."
                .to_owned(),
        };
    }

    let mut level = HealthLevel::Normal;
    let mut reasons = Vec::new();

    if let Some(spo2) = reading.spo2 {
        if spo2 <= thresholds.spo2_critical {
            level = HealthLevel::Critical;
            reasons.push(format!("SpO2 is critically low at {:.0}%", spo2));
        } else if spo2 <= thresholds.spo2_alert {
            level = level.max(HealthLevel::Alert);
            reasons.push(format!("SpO2 is low at {:.0}%", spo2));
        } else if spo2 < thresholds.spo2_watch {
            level = level.max(HealthLevel::Watch);
            reasons.push(format!("SpO2 is below the usual range at {:.0}%", spo2));
        }
    }

    if reading.bpm <= thresholds.bpm_low_critical {
        level = HealthLevel::Critical;
        reasons.push(format!("Pulse is very low at {:.0} BPM", reading.bpm));
    } else if reading.bpm <= thresholds.bpm_low_alert {
        level = level.max(HealthLevel::Alert);
        reasons.push(format!("Pulse is low at {:.0} BPM", reading.bpm));
    } else if reading.bpm < thresholds.bpm_low_watch {
        level = level.max(HealthLevel::Watch);
        reasons.push(format!(
            "Pulse is below resting range at {:.0} BPM",
            reading.bpm
        ));
    }

    if reading.bpm >= thresholds.bpm_high_critical {
        level = HealthLevel::Critical;
        reasons.push(format!("Pulse is very high at {:.0} BPM", reading.bpm));
    } else if reading.bpm >= thresholds.bpm_high_alert {
        level = level.max(HealthLevel::Alert);
        reasons.push(format!("Pulse is high at {:.0} BPM", reading.bpm));
    } else if reading.bpm > thresholds.bpm_high_watch {
        level = level.max(HealthLevel::Watch);
        reasons.push(format!(
            "Pulse is above resting range at {:.0} BPM",
            reading.bpm
        ));
    }

    if reasons.is_empty() {
        let detail = match reading.spo2 {
            Some(spo2) => format!(
                "SpO2 {:.0}% and pulse {:.0} BPM are inside the configured target range.",
                spo2, reading.bpm
            ),
            None => format!(
                "Pulse {:.0} BPM is inside the configured target range. This Arduino sketch is not sending SpO2.",
                reading.bpm
            ),
        };

        HealthCondition {
            level,
            title: "Vitals look stable".to_owned(),
            detail,
        }
    } else {
        HealthCondition {
            level,
            title: level.label().to_owned(),
            detail: reasons.join(". "),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(bpm: f32, spo2: f32) -> SensorReading {
        SensorReading {
            bpm,
            spo2: Some(spo2),
            ir: None,
            avg_bpm: None,
            raw_line: String::new(),
            received_at: Instant::now(),
        }
    }

    #[test]
    fn normal_reading_is_stable() {
        let now = Instant::now();
        let r = SensorReading {
            received_at: now,
            ..reading(76.0, 98.0)
        };

        let condition = evaluate(Some(&r), now, &HealthThresholds::default());

        assert_eq!(condition.level, HealthLevel::Normal);
    }

    #[test]
    fn low_oxygen_escalates() {
        let now = Instant::now();
        let r = SensorReading {
            received_at: now,
            ..reading(80.0, 88.0)
        };

        let condition = evaluate(Some(&r), now, &HealthThresholds::default());

        assert_eq!(condition.level, HealthLevel::Critical);
    }

    #[test]
    fn missing_oxygen_still_allows_pulse_evaluation() {
        let now = Instant::now();
        let r = SensorReading {
            bpm: 76.0,
            spo2: None,
            ir: Some(50123.0),
            avg_bpm: Some(74.0),
            raw_line: String::new(),
            received_at: now,
        };

        let condition = evaluate(Some(&r), now, &HealthThresholds::default());

        assert_eq!(condition.level, HealthLevel::Normal);
    }
}
