use crate::{health::HealthCondition, serial_reader::SensorReading};

const APP_NAME: &str = "Xiphos Labs Pulse Mouse Guard";

pub fn show_health_notification(
    condition: &HealthCondition,
    reading: Option<&SensorReading>,
) -> bool {
    let body = match reading {
        Some(reading) => {
            let spo2 = reading
                .spo2
                .map(|value| format!("SpO2 {:.0}%", value))
                .unwrap_or_else(|| "SpO2 not sent".to_owned());
            format!(
                "{} | {} | Pulse {:.0} BPM",
                condition.detail, spo2, reading.bpm
            )
        }
        None => condition.detail.clone(),
    };

    show_notification(APP_NAME, &body, condition.level.label())
}

pub fn show_test_notification() -> bool {
    show_notification(
        APP_NAME,
        "Notifications are working. Alert and critical health events will appear here.",
        "Test notification",
    )
}

#[cfg(windows)]
fn show_notification(title: &str, body: &str, group: &str) -> bool {
    use std::path::Path;
    use winrt_notification::{Duration, IconCrop, Scenario, Sound, Toast};

    let logo_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/xiphoslabs-logo.png");
    let mut toast = Toast::new(Toast::POWERSHELL_APP_ID)
        .title(title)
        .text1(group)
        .text2(body)
        .icon(&logo_path, IconCrop::Square, "Xiphos Labs logo")
        .duration(Duration::Long)
        .sound(Some(Sound::Reminder));

    if group == "Critical" {
        toast = toast.scenario(Scenario::Alarm);
    }

    toast.show().is_ok()
}

#[cfg(not(windows))]
fn show_notification(_title: &str, body: &str, group: &str) -> bool {
    eprintln!("[{APP_NAME} {group}] {body}");
    true
}
