use std::time::{Duration, Instant};

#[cfg(windows)]
use std::process::Command;

use device_query::{DeviceQuery, DeviceState, MouseState};

#[derive(Debug, Clone)]
pub struct MouseSnapshot {
    pub coords: (i32, i32),
    pub movement_delta: (i32, i32),
    pub last_distance: f32,
    pub buttons_down: usize,
    pub pressed_buttons: Vec<String>,
    pub tracked_buttons: usize,
    pub distance_per_second: f32,
    pub average_distance_per_second: f32,
    pub max_distance_per_second: f32,
    pub clicks_per_minute: f32,
    pub total_clicks: usize,
    pub session_distance: f32,
    pub sample_interval: Duration,
    pub idle_for: Duration,
    pub session_for: Duration,
}

#[derive(Debug, Clone)]
pub struct MouseDeviceInfo {
    pub name: String,
    pub manufacturer: String,
    pub hardware_type: String,
    pub number_of_buttons: Option<u32>,
    pub status: String,
    pub device_id: String,
    pub pnp_device_id: String,
    pub vendor_id: Option<String>,
    pub product_id: Option<String>,
}

pub struct MouseMonitor {
    device: DeviceState,
    previous: MouseState,
    previous_time: Instant,
    session_started: Instant,
    last_activity: Instant,
    distance_per_second: f32,
    max_distance_per_second: f32,
    session_distance: f32,
    total_clicks: usize,
    click_events: Vec<Instant>,
}

impl MouseMonitor {
    pub fn new() -> Self {
        let device = DeviceState::new();
        let previous = device.get_mouse();
        let now = Instant::now();

        Self {
            device,
            previous,
            previous_time: now,
            session_started: now,
            last_activity: now,
            distance_per_second: 0.0,
            max_distance_per_second: 0.0,
            session_distance: 0.0,
            total_clicks: 0,
            click_events: Vec::new(),
        }
    }

    pub fn sample(&mut self) -> MouseSnapshot {
        let now = Instant::now();
        let current = self.device.get_mouse();
        let elapsed = now
            .duration_since(self.previous_time)
            .as_secs_f32()
            .max(0.001);
        let dx = current.coords.0 - self.previous.coords.0;
        let dy = current.coords.1 - self.previous.coords.1;
        let distance = ((dx * dx + dy * dy) as f32).sqrt();
        let instant_speed = distance / elapsed;

        self.distance_per_second = self.distance_per_second * 0.82 + instant_speed * 0.18;
        self.max_distance_per_second = self.max_distance_per_second.max(instant_speed);
        self.session_distance += distance;

        let clicks = current
            .button_pressed
            .iter()
            .zip(self.previous.button_pressed.iter())
            .filter(|(now_down, was_down)| **now_down && !**was_down)
            .count();

        if distance > 0.0 || clicks > 0 {
            self.last_activity = now;
        }

        self.total_clicks += clicks;
        for _ in 0..clicks {
            self.click_events.push(now);
        }

        self.click_events
            .retain(|event_time| now.duration_since(*event_time) <= Duration::from_secs(60));

        let buttons_down = current
            .button_pressed
            .iter()
            .filter(|is_pressed| **is_pressed)
            .count();
        let pressed_buttons = current
            .button_pressed
            .iter()
            .enumerate()
            .filter_map(|(index, is_pressed)| {
                is_pressed.then(|| mouse_button_label(index).to_owned())
            })
            .collect();
        let session_for = now.duration_since(self.session_started);
        let average_distance_per_second =
            self.session_distance / session_for.as_secs_f32().max(0.001);

        self.previous = current.clone();
        self.previous_time = now;

        MouseSnapshot {
            coords: current.coords,
            movement_delta: (dx, dy),
            last_distance: distance,
            buttons_down,
            pressed_buttons,
            tracked_buttons: current.button_pressed.len(),
            distance_per_second: self.distance_per_second,
            average_distance_per_second,
            max_distance_per_second: self.max_distance_per_second,
            clicks_per_minute: self.click_events.len() as f32,
            total_clicks: self.total_clicks,
            session_distance: self.session_distance,
            sample_interval: Duration::from_secs_f32(elapsed),
            idle_for: now.duration_since(self.last_activity),
            session_for,
        }
    }
}

pub fn detect_mouse_devices() -> Vec<MouseDeviceInfo> {
    detect_mouse_devices_impl()
}

#[cfg(windows)]
fn detect_mouse_devices_impl() -> Vec<MouseDeviceInfo> {
    let command = "$ErrorActionPreference='SilentlyContinue'; Get-CimInstance Win32_PointingDevice | ForEach-Object { @($_.Name,$_.Manufacturer,$_.HardwareType,$_.NumberOfButtons,$_.Status,$_.DeviceID,$_.PNPDeviceID) -join \"`t\" }";
    let Ok(output) = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            command,
        ])
        .output()
    else {
        return Vec::new();
    };

    if !output.status.success() {
        return Vec::new();
    }

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_mouse_device_line)
        .collect()
}

#[cfg(not(windows))]
fn detect_mouse_devices_impl() -> Vec<MouseDeviceInfo> {
    Vec::new()
}

#[cfg(windows)]
fn parse_mouse_device_line(line: &str) -> Option<MouseDeviceInfo> {
    let fields: Vec<_> = line.split('\t').map(clean_field).collect();
    if fields.len() < 7 {
        return None;
    }

    let device_id = fields[5].clone();
    let pnp_device_id = fields[6].clone();
    let id_source = if pnp_device_id == "Unknown" {
        &device_id
    } else {
        &pnp_device_id
    };
    let vendor_id = extract_id_part(id_source, "VID_");
    let product_id = extract_id_part(id_source, "PID_");

    Some(MouseDeviceInfo {
        name: fields[0].clone(),
        manufacturer: fields[1].clone(),
        hardware_type: fields[2].clone(),
        number_of_buttons: fields[3].parse::<u32>().ok(),
        status: fields[4].clone(),
        device_id,
        pnp_device_id,
        vendor_id,
        product_id,
    })
}

#[cfg(windows)]
fn clean_field(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "Unknown".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(windows)]
fn extract_id_part(value: &str, prefix: &str) -> Option<String> {
    let start = value.find(prefix)? + prefix.len();
    let id: String = value[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_hexdigit())
        .collect();

    (!id.is_empty()).then(|| id.to_ascii_uppercase())
}

fn mouse_button_label(index: usize) -> &'static str {
    match index {
        0 => "Left",
        1 => "Right",
        2 => "Middle",
        3 => "Back",
        4 => "Forward",
        _ => "Extra",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_standard_and_extra_mouse_buttons() {
        assert_eq!(mouse_button_label(0), "Left");
        assert_eq!(mouse_button_label(1), "Right");
        assert_eq!(mouse_button_label(2), "Middle");
        assert_eq!(mouse_button_label(3), "Back");
        assert_eq!(mouse_button_label(4), "Forward");
        assert_eq!(mouse_button_label(5), "Extra");
    }

    #[cfg(windows)]
    #[test]
    fn parses_windows_mouse_device_details() {
        let line = "Gaming Mouse\tXiphos\tUSB Mouse\t7\tOK\tUSB\\DEVICE\tUSB\\VID_1A2B&PID_3C4D";
        let device = parse_mouse_device_line(line).expect("valid device line");

        assert_eq!(device.name, "Gaming Mouse");
        assert_eq!(device.number_of_buttons, Some(7));
        assert_eq!(device.vendor_id.as_deref(), Some("1A2B"));
        assert_eq!(device.product_id.as_deref(), Some("3C4D"));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_incomplete_windows_device_lines() {
        assert!(parse_mouse_device_line("Mouse\tVendor").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_empty_windows_fields() {
        assert_eq!(clean_field("  "), "Unknown");
        assert_eq!(clean_field("  USB Mouse  "), "USB Mouse");
    }
}
