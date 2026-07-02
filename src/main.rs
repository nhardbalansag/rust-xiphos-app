mod health;
mod mouse_monitor;
mod notifications;
mod serial_reader;

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Color32, ComboBox, CornerRadius, FontId, Frame, Layout, RichText, ScrollArea,
    Sense, Slider, Stroke, Ui, Vec2, pos2, vec2,
};
use health::{HealthCondition, HealthLevel, HealthThresholds, evaluate};
use mouse_monitor::{MouseDeviceInfo, MouseMonitor, MouseSnapshot, detect_mouse_devices};
use serial_reader::{SensorReading, SerialEvent, spawn_serial_reader};

const MAX_HISTORY: usize = 180;
const WINDOW_WIDTH: f32 = 960.0;
const WINDOW_HEIGHT: f32 = 640.0;
const LEFT_PANEL_WIDTH: f32 = 300.0;
const LOGO_SIZE: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HapticPattern {
    SoftPulse,
    WarningPulse,
    CriticalBuzz,
    ClickTick,
}

impl HapticPattern {
    fn label(self) -> &'static str {
        match self {
            Self::SoftPulse => "Soft pulse",
            Self::WarningPulse => "Warning pulse",
            Self::CriticalBuzz => "Critical buzz",
            Self::ClickTick => "Click tick",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::SoftPulse => "SOFT",
            Self::WarningPulse => "WARN",
            Self::CriticalBuzz => "CRITICAL",
            Self::ClickTick => "TICK",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MouseActivitySample {
    speed: f32,
    clicks_per_minute: f32,
    buttons_down: f32,
}

#[derive(Debug, Clone, Copy)]
struct HapticSample {
    intensity: f32,
    active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppMode {
    Prototype,
    Production,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThemeMode {
    Dark,
    Light,
}

impl AppMode {
    fn label(self) -> &'static str {
        match self {
            Self::Prototype => "Prototype mode",
            Self::Production => "Production mode",
        }
    }
}

impl ThemeMode {
    fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    fn visuals(self) -> egui::Visuals {
        match self {
            Self::Dark => egui::Visuals::dark(),
            Self::Light => egui::Visuals::light(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    bg: Color32,
    panel: Color32,
    tile: Color32,
    chart: Color32,
    border: Color32,
    primary: Color32,
    secondary: Color32,
    muted: Color32,
    activity_track: Color32,
}

fn palette(theme: ThemeMode) -> Palette {
    match theme {
        ThemeMode::Dark => Palette {
            bg: Color32::from_rgb(10, 14, 20),
            panel: Color32::from_rgb(17, 23, 33),
            tile: Color32::from_rgb(12, 18, 27),
            chart: Color32::from_rgb(12, 18, 27),
            border: Color32::from_rgb(35, 47, 64),
            primary: Color32::from_rgb(237, 245, 255),
            secondary: Color32::from_rgb(180, 194, 214),
            muted: Color32::from_rgb(126, 142, 162),
            activity_track: Color32::from_rgb(28, 36, 48),
        },
        ThemeMode::Light => Palette {
            bg: Color32::from_rgb(242, 246, 251),
            panel: Color32::from_rgb(255, 255, 255),
            tile: Color32::from_rgb(247, 250, 254),
            chart: Color32::from_rgb(250, 252, 255),
            border: Color32::from_rgb(210, 219, 231),
            primary: Color32::from_rgb(24, 32, 45),
            secondary: Color32::from_rgb(60, 74, 95),
            muted: Color32::from_rgb(92, 109, 132),
            activity_track: Color32::from_rgb(218, 226, 237),
        },
    }
}

fn load_brand_logo(cc: &eframe::CreationContext<'_>) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../assets/xiphoslabs-logo.png");
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let pixels = rgba.into_raw();
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);

    Some(
        cc.egui_ctx
            .load_texture("xiphoslabs-logo", image, egui::TextureOptions::LINEAR),
    )
}

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([WINDOW_WIDTH, WINDOW_HEIGHT])
            .with_min_inner_size([WINDOW_WIDTH, WINDOW_HEIGHT])
            .with_max_inner_size([WINDOW_WIDTH, WINDOW_HEIGHT])
            .with_resizable(false)
            .with_maximized(false)
            .with_maximize_button(false),
        ..Default::default()
    };

    eframe::run_native(
        "Pulse Mouse Guard",
        native_options,
        Box::new(|cc| Ok(Box::new(PulseMouseGuardApp::new(cc)))),
    )
}

struct PulseMouseGuardApp {
    brand_logo: Option<egui::TextureHandle>,
    mode: AppMode,
    theme: ThemeMode,
    selected_port: Option<String>,
    available_ports: Vec<String>,
    baud_rate: u32,
    serial_rx: Option<Receiver<SerialEvent>>,
    haptic_tx: Option<Sender<String>>,
    serial_stop: Option<Arc<AtomicBool>>,
    serial_thread: Option<JoinHandle<()>>,
    connected: bool,
    logs: VecDeque<String>,
    latest_reading: Option<SensorReading>,
    history: VecDeque<SensorReading>,
    thresholds: HealthThresholds,
    current_condition: HealthCondition,
    last_condition: HealthLevel,
    last_notification_at: Option<Instant>,
    notifications_enabled: bool,
    run_in_background: bool,
    background_paused: bool,
    pulse_graph_maximized: bool,
    haptic_enabled: bool,
    auto_haptics_enabled: bool,
    haptic_intensity: u8,
    haptic_duration_ms: u16,
    haptic_pattern: HapticPattern,
    haptic_active_until: Option<Instant>,
    last_haptic_alert_at: Option<Instant>,
    last_haptic_level: HealthLevel,
    haptic_history: VecDeque<HapticSample>,
    mouse_history: VecDeque<MouseActivitySample>,
    mouse_monitor: MouseMonitor,
    mouse_snapshot: MouseSnapshot,
    mouse_devices: Vec<MouseDeviceInfo>,
    simulated: bool,
    simulator_started: Instant,
}

impl PulseMouseGuardApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let mut app = Self {
            brand_logo: load_brand_logo(cc),
            mode: AppMode::Prototype,
            theme: ThemeMode::Dark,
            selected_port: None,
            available_ports: Vec::new(),
            baud_rate: 115_200,
            serial_rx: None,
            haptic_tx: None,
            serial_stop: None,
            serial_thread: None,
            connected: false,
            logs: VecDeque::new(),
            latest_reading: None,
            history: VecDeque::new(),
            thresholds: HealthThresholds::default(),
            current_condition: HealthCondition::waiting(),
            last_condition: HealthLevel::Waiting,
            last_notification_at: None,
            notifications_enabled: true,
            run_in_background: true,
            background_paused: false,
            pulse_graph_maximized: false,
            haptic_enabled: false,
            auto_haptics_enabled: true,
            haptic_intensity: 160,
            haptic_duration_ms: 180,
            haptic_pattern: HapticPattern::SoftPulse,
            haptic_active_until: None,
            last_haptic_alert_at: None,
            last_haptic_level: HealthLevel::Waiting,
            haptic_history: VecDeque::new(),
            mouse_history: VecDeque::new(),
            mouse_monitor: MouseMonitor::new(),
            mouse_snapshot: MouseSnapshot {
                coords: (0, 0),
                movement_delta: (0, 0),
                last_distance: 0.0,
                buttons_down: 0,
                pressed_buttons: Vec::new(),
                tracked_buttons: 0,
                distance_per_second: 0.0,
                average_distance_per_second: 0.0,
                max_distance_per_second: 0.0,
                clicks_per_minute: 0.0,
                total_clicks: 0,
                session_distance: 0.0,
                sample_interval: Duration::ZERO,
                idle_for: Duration::ZERO,
                session_for: Duration::ZERO,
            },
            mouse_devices: detect_mouse_devices(),
            simulated: false,
            simulator_started: Instant::now(),
        };

        app.refresh_ports();
        app
    }

    fn refresh_ports(&mut self) {
        self.available_ports = serialport::available_ports()
            .map(|ports| ports.into_iter().map(|port| port.port_name).collect())
            .unwrap_or_default();

        if self.selected_port.is_none() {
            self.selected_port = self.available_ports.first().cloned();
        }

        if self.available_ports.is_empty() {
            self.push_log("No serial ports found. Plug in the Arduino UNO and press Refresh.");
        }
    }

    fn connect(&mut self) {
        let Some(port_name) = self.selected_port.clone() else {
            self.push_log("Choose a serial port before connecting.");
            return;
        };

        self.disconnect();

        let (tx, rx) = mpsc::channel();
        let (command_tx, command_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spawn_serial_reader(port_name, self.baud_rate, stop.clone(), command_rx, tx);

        self.serial_rx = Some(rx);
        self.haptic_tx = Some(command_tx);
        self.serial_stop = Some(stop);
        self.serial_thread = Some(handle);
        self.connected = true;
        self.simulated = false;
        self.send_haptic_enable();
    }

    fn set_mode(&mut self, mode: AppMode) {
        if self.mode == mode {
            return;
        }

        self.mode = mode;
        match mode {
            AppMode::Prototype => {
                self.push_log(
                    "Prototype mode enabled. Simulator and raw diagnostics are available.",
                );
            }
            AppMode::Production => {
                if self.simulated {
                    self.simulated = false;
                    self.latest_reading = None;
                    self.history.clear();
                }
                self.push_log("Production mode enabled. Simulator stopped and diagnostics hidden.");
            }
        }
    }

    fn set_theme(&mut self, theme: ThemeMode) {
        if self.theme == theme {
            return;
        }

        self.theme = theme;
        self.push_log(format!("{} mode enabled.", theme.label()));
    }

    fn disconnect(&mut self) {
        if let Some(stop) = &self.serial_stop {
            stop.store(true, Ordering::Relaxed);
        }

        if let Some(handle) = self.serial_thread.take() {
            let _ = handle.join();
        }

        self.serial_rx = None;
        self.haptic_tx = None;
        self.serial_stop = None;
        self.connected = false;
    }

    fn push_log(&mut self, message: impl Into<String>) {
        self.logs.push_front(message.into());
        while self.logs.len() > 4 {
            self.logs.pop_back();
        }
    }

    fn drain_serial_events(&mut self, record_readings: bool) {
        let mut events = Vec::new();
        if let Some(rx) = &self.serial_rx {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }

        for event in events {
            match event {
                SerialEvent::Connected(message) => {
                    self.connected = true;
                    self.push_log(message);
                }
                SerialEvent::Reading(reading) => {
                    if record_readings {
                        self.record_reading(reading);
                    }
                }
                SerialEvent::HapticStatus(status) => {
                    if let Some(enabled) = status.enabled {
                        self.haptic_enabled = enabled;
                    }
                    if let Some(intensity) = status.intensity {
                        self.haptic_intensity = intensity.round().clamp(0.0, 255.0) as u8;
                    }
                    if let Some(active) = status.active {
                        self.haptic_active_until =
                            active.then(|| Instant::now() + Duration::from_millis(140));
                    }
                }
                SerialEvent::Log(message) => self.push_log(message),
                SerialEvent::Disconnected(message) => {
                    self.connected = false;
                    self.push_log(message);
                }
            }
        }
    }

    fn record_reading(&mut self, reading: SensorReading) {
        self.latest_reading = Some(reading.clone());
        self.history.push_back(reading);
        while self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
    }

    fn record_monitoring_samples(&mut self) {
        self.mouse_history.push_back(MouseActivitySample {
            speed: self.mouse_snapshot.distance_per_second,
            clicks_per_minute: self.mouse_snapshot.clicks_per_minute,
            buttons_down: self.mouse_snapshot.buttons_down as f32,
        });
        while self.mouse_history.len() > MAX_HISTORY {
            self.mouse_history.pop_front();
        }

        let haptic_active = self
            .haptic_active_until
            .map(|until| until > Instant::now())
            .unwrap_or(false);
        self.haptic_history.push_back(HapticSample {
            intensity: if haptic_active {
                self.haptic_intensity as f32
            } else {
                0.0
            },
            active: haptic_active,
        });
        while self.haptic_history.len() > MAX_HISTORY {
            self.haptic_history.pop_front();
        }
    }

    fn tick_simulator(&mut self) {
        if !self.simulated {
            return;
        }

        let elapsed = self.simulator_started.elapsed().as_secs_f32();
        let bpm = 82.0 + (elapsed * 0.9).sin() * 11.0 + (elapsed * 0.21).cos() * 4.0;
        let spo2 = 97.0 + (elapsed * 0.4).sin() * 1.5;

        let should_push = self
            .latest_reading
            .as_ref()
            .map(|reading| reading.received_at.elapsed() > Duration::from_millis(850))
            .unwrap_or(true);

        if should_push {
            self.record_reading(SensorReading {
                bpm,
                spo2: Some(spo2),
                ir: None,
                avg_bpm: None,
                raw_line: "SIMULATED".to_owned(),
                received_at: Instant::now(),
            });
        }
    }

    fn maybe_notify(&mut self, condition: &HealthCondition) {
        let escalated = condition.level > self.last_condition;
        let cooled_down = self
            .last_notification_at
            .map(|instant| instant.elapsed() > Duration::from_secs(60))
            .unwrap_or(true);

        if condition.level.is_notifiable() && (escalated || cooled_down) {
            if self.notifications_enabled {
                if !notifications::show_health_notification(condition, self.latest_reading.as_ref())
                {
                    self.push_log(
                        "Windows did not show the notification. Check Do Not Disturb and notification permissions.",
                    );
                }
            }
            self.last_notification_at = Some(Instant::now());
        }

        self.last_condition = condition.level;
    }

    fn send_haptic_command(&mut self, command: impl Into<String>) {
        let command = command.into();

        if let Some(tx) = &self.haptic_tx {
            if tx.send(command.clone()).is_ok() {
                self.push_log(format!("Queued haptic command: {command}"));
                return;
            }
        }

        if self.simulated {
            self.push_log(format!("Simulated haptic command: {command}"));
        } else {
            self.push_log("Connect the Arduino before sending haptic commands.");
        }
    }

    fn send_haptic_enable(&mut self) {
        let enabled = if self.haptic_enabled { 1 } else { 0 };
        self.send_haptic_command(format!("HAPTIC ENABLE {enabled}"));

        if !self.haptic_enabled {
            self.haptic_active_until = None;
            self.send_haptic_command("HAPTIC STOP");
        }
    }

    fn send_haptic_settings(&mut self) {
        self.send_haptic_command(format!(
            "HAPTIC SET {} {} {}",
            self.haptic_intensity,
            self.haptic_duration_ms,
            self.haptic_pattern.command()
        ));
    }

    fn test_haptic(&mut self) {
        self.haptic_enabled = true;
        self.send_haptic_enable();
        self.send_haptic_command(format!(
            "HAPTIC TEST {} {} {}",
            self.haptic_intensity,
            self.haptic_duration_ms,
            self.haptic_pattern.command()
        ));
        self.haptic_active_until =
            Some(Instant::now() + Duration::from_millis(self.haptic_duration_ms as u64));
    }

    fn stop_haptic(&mut self) {
        self.haptic_active_until = None;
        self.send_haptic_command("HAPTIC STOP");
    }

    fn maybe_drive_haptics(&mut self, condition: &HealthCondition) {
        if !self.haptic_enabled || !self.auto_haptics_enabled || !condition.level.is_notifiable() {
            if !condition.level.is_notifiable() {
                self.last_haptic_level = condition.level;
            }
            return;
        }

        let cooled_down = self
            .last_haptic_alert_at
            .map(|instant| instant.elapsed() > Duration::from_secs(8))
            .unwrap_or(true);
        let changed_level = condition.level != self.last_haptic_level;

        if !cooled_down && !changed_level {
            return;
        }

        let (intensity, duration_ms, pattern) = match condition.level {
            HealthLevel::Critical => (230, 420, HapticPattern::CriticalBuzz),
            HealthLevel::Alert => (200, 280, HapticPattern::WarningPulse),
            HealthLevel::Watch => (150, 160, HapticPattern::SoftPulse),
            HealthLevel::Waiting | HealthLevel::Normal => return,
        };

        self.send_haptic_command(format!(
            "HAPTIC TEST {intensity} {duration_ms} {}",
            pattern.command()
        ));
        self.haptic_active_until = Some(Instant::now() + Duration::from_millis(duration_ms));
        self.last_haptic_alert_at = Some(Instant::now());
        self.last_haptic_level = condition.level;
    }
}

impl Drop for PulseMouseGuardApp {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl eframe::App for PulseMouseGuardApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.set_visuals(self.theme.visuals());
        let window_active = ctx.input(|input| {
            let viewport = input.viewport();
            let focused = viewport.focused.unwrap_or(input.focused);
            let minimized = viewport.minimized.unwrap_or(false);
            focused && !minimized
        });
        let should_monitor = self.run_in_background || window_active;

        self.background_paused = !should_monitor;
        if self.background_paused {
            self.drain_serial_events(false);
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }

        self.drain_serial_events(true);
        self.tick_simulator();
        self.mouse_snapshot = self.mouse_monitor.sample();
        self.record_monitoring_samples();

        let condition = evaluate(
            self.latest_reading.as_ref(),
            Instant::now(),
            &self.thresholds,
        );
        self.maybe_notify(&condition);
        self.maybe_drive_haptics(&condition);
        self.current_condition = condition;

        ctx.request_repaint_after(Duration::from_millis(80));
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let condition = self.current_condition.clone();
        let palette = palette(self.theme);
        Frame::default()
            .fill(palette.bg)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("main_dashboard_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.render(ui, &condition, palette);
                    });
            });
    }
}

impl PulseMouseGuardApp {
    fn render(&mut self, ui: &mut Ui, condition: &HealthCondition, palette: Palette) {
        ui.add_space(4.0);
        self.header(ui, condition, palette);
        ui.add_space(8.0);
        self.overview_strip(ui, condition, palette);
        ui.add_space(8.0);

        if self.pulse_graph_maximized {
            self.maximized_graph_panel(ui, palette);
            ui.add_space(8.0);
        }

        ui.columns(2, |columns| {
            columns[0].set_width(LEFT_PANEL_WIDTH);
            self.connection_panel(&mut columns[0], palette);

            self.vitals_panel(&mut columns[1], condition, palette);
        });
    }

    fn header(&mut self, ui: &mut Ui, condition: &HealthCondition, palette: Palette) {
        ui.horizontal(|ui| {
            ui.horizontal(|ui| {
                if let Some(logo) = &self.brand_logo {
                    ui.add(
                        egui::Image::from_texture(logo)
                            .fit_to_exact_size(vec2(LOGO_SIZE, LOGO_SIZE)),
                    );
                    ui.add_space(8.0);
                }

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Xiphos Labs")
                            .font(FontId::proportional(28.0))
                            .strong()
                            .color(palette.primary),
                    );
                    ui.label(
                        RichText::new("Pulse Mouse Guard")
                            .font(FontId::proportional(15.0))
                            .color(palette.muted),
                    );
                });
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let color = level_color(condition.level);
                status_badge(ui, condition.level.label(), color);
                ui.add_space(8.0);
                self.mode_selector(ui, palette);
                ui.add_space(8.0);
                self.theme_selector(ui, palette);
            });
        });
    }

    fn mode_selector(&mut self, ui: &mut Ui, palette: Palette) {
        Frame::default()
            .fill(palette.tile)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(6, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.mode == AppMode::Prototype, "Prototype")
                        .clicked()
                    {
                        self.set_mode(AppMode::Prototype);
                    }
                    if ui
                        .selectable_label(self.mode == AppMode::Production, "Production")
                        .clicked()
                    {
                        self.set_mode(AppMode::Production);
                    }
                });
            });
    }

    fn theme_selector(&mut self, ui: &mut Ui, palette: Palette) {
        Frame::default()
            .fill(palette.tile)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(6, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.theme == ThemeMode::Dark, "Dark")
                        .clicked()
                    {
                        self.set_theme(ThemeMode::Dark);
                    }
                    if ui
                        .selectable_label(self.theme == ThemeMode::Light, "Light")
                        .clicked()
                    {
                        self.set_theme(ThemeMode::Light);
                    }
                });
            });
    }

    fn overview_strip(&self, ui: &mut Ui, condition: &HealthCondition, palette: Palette) {
        ui.columns(4, |columns| {
            summary_tile(
                &mut columns[0],
                "Mode",
                self.mode.label(),
                mode_color(self.mode),
                palette,
            );
            summary_tile(
                &mut columns[1],
                "Sensor",
                self.sensor_status(),
                sensor_color(self.connected, self.simulated),
                palette,
            );
            summary_tile(
                &mut columns[2],
                "Sample",
                self.sample_age_label(),
                Color32::from_rgb(86, 156, 255),
                palette,
            );
            summary_tile(
                &mut columns[3],
                "Alert",
                condition.level.label(),
                level_color(condition.level),
                palette,
            );
        });
    }

    fn sensor_status(&self) -> &'static str {
        if self.simulated {
            "Simulator"
        } else if self.connected {
            "Live serial"
        } else {
            "Disconnected"
        }
    }

    fn sample_age_label(&self) -> String {
        self.latest_reading
            .as_ref()
            .map(|reading| format!("{:.1}s ago", reading.received_at.elapsed().as_secs_f32()))
            .unwrap_or_else(|| "No sample".to_owned())
    }

    fn connection_panel(&mut self, ui: &mut Ui, palette: Palette) {
        panel(ui, palette, |ui| {
            section_title(ui, "Sensor Link", palette);

            ui.horizontal(|ui| {
                if ui.button("Refresh").clicked() {
                    self.refresh_ports();
                }

                if self.connected {
                    if ui.button("Disconnect").clicked() {
                        self.disconnect();
                    }
                } else if ui.button("Connect").clicked() {
                    self.connect();
                }
            });

            ComboBox::from_label("Arduino serial port")
                .selected_text(
                    self.selected_port
                        .clone()
                        .unwrap_or_else(|| "No port selected".to_owned()),
                )
                .show_ui(ui, |ui| {
                    for port in &self.available_ports {
                        ui.selectable_value(&mut self.selected_port, Some(port.clone()), port);
                    }
                });

            ui.add(Slider::new(&mut self.baud_rate, 9_600..=230_400).text("baud"));

            if self.mode == AppMode::Prototype {
                if ui.button("Run sensor simulator").clicked() {
                    self.disconnect();
                    self.simulated = true;
                    self.simulator_started = Instant::now();
                    self.push_log("Simulator started. Connect Arduino when ready for real data.");
                }
            }

            if self.mode == AppMode::Prototype {
                ui.separator();
                ui.label(RichText::new("Recent serial activity").strong());
                for log in &self.logs {
                    ui.label(
                        RichText::new(trim_middle(log, 34).to_owned())
                            .small()
                            .color(palette.muted),
                    );
                }
            } else {
                ui.separator();
                metric_row(ui, "Runtime mode", self.mode.label().to_owned(), palette);
                metric_row(ui, "Diagnostics", "Hidden".to_owned(), palette);
            }

            ui.separator();
            let safety_note = match self.mode {
                AppMode::Prototype => {
                    "Prototype only. Use this mode for development, simulator checks, and threshold tuning."
                }
                AppMode::Production => {
                    "Production mode is for cleaner live monitoring. This is still not a medical device."
                }
            };
            ui.label(
                RichText::new(safety_note)
                    .small()
                    .color(Color32::from_rgb(244, 190, 105)),
            );

            ui.separator();
            self.notification_controls(ui, palette);

            ui.separator();
            self.haptic_controls(ui, palette);

            ui.separator();
            self.mouse_metrics(ui, palette);
        });
    }

    fn vitals_panel(&mut self, ui: &mut Ui, condition: &HealthCondition, palette: Palette) {
        panel(ui, palette, |ui| {
            self.vitals_header(ui, palette);

            ui.label(
                RichText::new(&condition.title)
                    .font(FontId::proportional(22.0))
                    .strong()
                    .color(level_color(condition.level)),
            );
            ui.label(RichText::new(&condition.detail).color(palette.secondary));
            ui.add_space(12.0);

            ui.columns(2, |columns| {
                vital_tile(
                    &mut columns[0],
                    "SpO2",
                    self.latest_reading
                        .as_ref()
                        .and_then(|reading| reading.spo2)
                        .map(|spo2| format!("{:.0}%", spo2))
                        .unwrap_or_else(|| "--".to_owned()),
                    "blood oxygen",
                    Color32::from_rgb(72, 199, 142),
                    palette,
                );
                vital_tile(
                    &mut columns[1],
                    "Pulse",
                    self.latest_reading
                        .as_ref()
                        .map(|reading| format!("{:.0} BPM", reading.bpm))
                        .unwrap_or_else(|| "--".to_owned()),
                    "heart rate",
                    Color32::from_rgb(255, 102, 126),
                    palette,
                );
            });

            if self.mode == AppMode::Prototype {
                if let Some(reading) = &self.latest_reading {
                    let avg_bpm = reading
                        .avg_bpm
                        .map(|value| format!("{:.0} BPM", value))
                        .unwrap_or_else(|| "--".to_owned());
                    let ir = reading
                        .ir
                        .map(|value| format!("{:.0}", value))
                        .unwrap_or_else(|| "--".to_owned());

                    ui.add_space(6.0);
                    metric_row(ui, "Average BPM", avg_bpm, palette);
                    metric_row(ui, "IR signal", ir, palette);
                    metric_row(
                        ui,
                        "Raw sample",
                        trim_middle(&reading.raw_line, 42).to_owned(),
                        palette,
                    );
                }
            } else if let Some(reading) = &self.latest_reading {
                let avg_bpm = reading
                    .avg_bpm
                    .map(|value| format!("{:.0} BPM", value))
                    .unwrap_or_else(|| "--".to_owned());
                let ir = reading
                    .ir
                    .map(|value| format!("{:.0}", value))
                    .unwrap_or_else(|| "--".to_owned());

                ui.add_space(6.0);
                metric_row(ui, "Average BPM", avg_bpm, palette);
                metric_row(ui, "Signal", ir, palette);
            }

            ui.add_space(12.0);
            if self.pulse_graph_maximized {
                ui.label(
                    RichText::new("Monitoring graphs are maximized above.")
                        .small()
                        .color(palette.muted),
                );
            } else {
                trend_chart(ui, &self.history, &self.thresholds, palette, 166.0);
                ui.add_space(8.0);
                monitoring_graphs(ui, &self.mouse_history, &self.haptic_history, palette, 92.0);
            }

            if self.mode == AppMode::Prototype {
                ui.separator();
                ui.label(RichText::new("Alert tuning").strong());
                ui.add(
                    Slider::new(&mut self.thresholds.spo2_alert, 88.0..=96.0)
                        .text("SpO2 alert <= %"),
                );
                ui.add(
                    Slider::new(&mut self.thresholds.bpm_high_alert, 100.0..=170.0)
                        .text("high pulse alert >= BPM"),
                );
                ui.add(
                    Slider::new(&mut self.thresholds.bpm_low_alert, 35.0..=65.0)
                        .text("low pulse alert <= BPM"),
                );
            } else {
                ui.separator();
                ui.label(
                    RichText::new("Production mode keeps threshold tuning locked from this view.")
                        .small()
                        .color(palette.muted),
                );
            }
        });
    }

    fn vitals_header(&mut self, ui: &mut Ui, palette: Palette) {
        ui.horizontal(|ui| {
            section_title(ui, "Live Condition", palette);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if self.pulse_graph_maximized {
                    "Restore graph"
                } else {
                    "Maximize graph"
                };

                if ui.button(label).clicked() {
                    self.pulse_graph_maximized = !self.pulse_graph_maximized;
                }
            });
        });
    }

    fn maximized_graph_panel(&mut self, ui: &mut Ui, palette: Palette) {
        panel(ui, palette, |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "Monitoring Graphs", palette);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Restore graph").clicked() {
                        self.pulse_graph_maximized = false;
                    }
                });
            });

            ui.label(
                RichText::new("Expanded monitoring view for pulse, optional SpO2, thresholds, IR signal, mouse activity, and haptic output.")
                    .small()
                    .color(palette.muted),
            );
            ui.add_space(8.0);
            trend_chart(ui, &self.history, &self.thresholds, palette, 280.0);
            ui.add_space(8.0);
            monitoring_graphs(
                ui,
                &self.mouse_history,
                &self.haptic_history,
                palette,
                126.0,
            );
        });
    }

    fn mouse_metrics(&mut self, ui: &mut Ui, palette: Palette) {
        section_title(ui, "Mouse Activity", palette);
        metric_row(
            ui,
            "Position",
            format!(
                "{}, {}",
                self.mouse_snapshot.coords.0, self.mouse_snapshot.coords.1
            ),
            palette,
        );
        metric_row(
            ui,
            "Movement",
            format!(
                "{:+}, {:+}",
                self.mouse_snapshot.movement_delta.0, self.mouse_snapshot.movement_delta.1
            ),
            palette,
        );
        metric_row(
            ui,
            "Last move",
            format_pixels(self.mouse_snapshot.last_distance),
            palette,
        );
        metric_row(
            ui,
            "Buttons",
            self.mouse_snapshot.buttons_down.to_string(),
            palette,
        );
        metric_row(ui, "Pressed", self.pressed_button_label(), palette);
        metric_row(
            ui,
            "Tracked btns",
            self.mouse_snapshot.tracked_buttons.to_string(),
            palette,
        );
        metric_row(
            ui,
            "Speed",
            format!("{:.0} px/s", self.mouse_snapshot.distance_per_second),
            palette,
        );
        metric_row(
            ui,
            "Avg speed",
            format!(
                "{:.0} px/s",
                self.mouse_snapshot.average_distance_per_second
            ),
            palette,
        );
        metric_row(
            ui,
            "Peak speed",
            format!("{:.0} px/s", self.mouse_snapshot.max_distance_per_second),
            palette,
        );
        metric_row(
            ui,
            "Clicks/min",
            format!("{:.0}", self.mouse_snapshot.clicks_per_minute),
            palette,
        );
        metric_row(
            ui,
            "Total clicks",
            self.mouse_snapshot.total_clicks.to_string(),
            palette,
        );
        metric_row(
            ui,
            "Distance",
            format_pixels(self.mouse_snapshot.session_distance),
            palette,
        );
        metric_row(
            ui,
            "Idle",
            format_duration_short(self.mouse_snapshot.idle_for),
            palette,
        );
        metric_row(
            ui,
            "Session",
            format_duration_short(self.mouse_snapshot.session_for),
            palette,
        );
        metric_row(
            ui,
            "Sample",
            format!(
                "{:.0} ms",
                self.mouse_snapshot.sample_interval.as_secs_f32() * 1000.0
            ),
            palette,
        );
        activity_bar(ui, self.mouse_snapshot.distance_per_second, palette);

        ui.separator();
        self.mouse_device_details(ui, palette);
    }

    fn mouse_device_details(&mut self, ui: &mut Ui, palette: Palette) {
        ui.horizontal(|ui| {
            section_title(ui, "Mouse Device Details", palette);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    self.mouse_devices = detect_mouse_devices();
                }
            });
        });

        if self.mouse_devices.is_empty() {
            ui.label(
                RichText::new("No pointing-device metadata reported by Windows.")
                    .small()
                    .color(palette.muted),
            );
            return;
        }

        metric_row(
            ui,
            "Detected",
            self.mouse_devices.len().to_string(),
            palette,
        );

        for (index, device) in self.mouse_devices.iter().enumerate() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("Device {}", index + 1))
                    .small()
                    .strong()
                    .color(palette.secondary),
            );
            metric_row(ui, "Name", device.name.clone(), palette);
            metric_row(ui, "Company", device.manufacturer.clone(), palette);
            metric_row(ui, "Type", device.hardware_type.clone(), palette);
            metric_row(ui, "Status", device.status.clone(), palette);
            metric_row(
                ui,
                "Buttons",
                device
                    .number_of_buttons
                    .map(|count| count.to_string())
                    .unwrap_or_else(|| "Unknown".to_owned()),
                palette,
            );
            metric_row(
                ui,
                "Vendor ID",
                device
                    .vendor_id
                    .clone()
                    .unwrap_or_else(|| "Unknown".to_owned()),
                palette,
            );
            metric_row(
                ui,
                "Product ID",
                device
                    .product_id
                    .clone()
                    .unwrap_or_else(|| "Unknown".to_owned()),
                palette,
            );
            detail_row(ui, "Device ID", &device.device_id, palette);
            detail_row(ui, "PNP ID", &device.pnp_device_id, palette);
        }
    }

    fn notification_controls(&mut self, ui: &mut Ui, palette: Palette) {
        section_title(ui, "Runtime", palette);
        ui.checkbox(
            &mut self.notifications_enabled,
            "Enable alert notifications",
        );
        let status = if self.notifications_enabled {
            "Alert and critical toast notifications are enabled."
        } else {
            "Health status still updates, but toast notifications are muted."
        };
        ui.label(RichText::new(status).small().color(palette.muted));

        if ui.button("Test notification").clicked() {
            if self.notifications_enabled {
                if notifications::show_test_notification() {
                    self.push_log("Test notification sent.");
                } else {
                    self.push_log(
                        "Windows did not show the test notification. Check Do Not Disturb and notification permissions.",
                    );
                }
            } else {
                self.push_log("Enable alert notifications before sending a test notification.");
            }
        }

        ui.add_space(6.0);
        ui.checkbox(&mut self.run_in_background, "Run in background");
        let background_status = if self.run_in_background {
            "Monitoring continues when the window is minimized or unfocused."
        } else if self.background_paused {
            "Background running is off, so monitoring is paused until the window is active."
        } else {
            "Background running is off. Monitoring will pause when you leave this window."
        };
        ui.label(
            RichText::new(background_status)
                .small()
                .color(palette.muted),
        );
    }

    fn haptic_controls(&mut self, ui: &mut Ui, palette: Palette) {
        section_title(ui, "Haptic Controller", palette);

        if ui
            .checkbox(&mut self.haptic_enabled, "Enable haptic controller")
            .changed()
        {
            self.send_haptic_enable();
        }

        ui.checkbox(&mut self.auto_haptics_enabled, "Auto pulse on alert states");

        ComboBox::from_label("Haptic pattern")
            .selected_text(self.haptic_pattern.label())
            .show_ui(ui, |ui| {
                for pattern in [
                    HapticPattern::SoftPulse,
                    HapticPattern::WarningPulse,
                    HapticPattern::CriticalBuzz,
                    HapticPattern::ClickTick,
                ] {
                    ui.selectable_value(&mut self.haptic_pattern, pattern, pattern.label());
                }
            });

        ui.add(Slider::new(&mut self.haptic_intensity, 0..=255).text("intensity"));
        ui.add(Slider::new(&mut self.haptic_duration_ms, 20..=1000).text("duration ms"));

        ui.horizontal(|ui| {
            if ui.button("Send settings").clicked() {
                self.send_haptic_settings();
            }
            if ui.button("Test pulse").clicked() {
                self.test_haptic();
            }
            if ui.button("Stop").clicked() {
                self.stop_haptic();
            }
        });

        let status = if self.haptic_enabled {
            format!(
                "{} at {}/255 for {} ms",
                self.haptic_pattern.label(),
                self.haptic_intensity,
                self.haptic_duration_ms
            )
        } else {
            "Controller disabled. Enable it before sending feedback.".to_owned()
        };
        ui.label(RichText::new(status).small().color(palette.muted));
    }

    fn pressed_button_label(&self) -> String {
        if self.mouse_snapshot.pressed_buttons.is_empty() {
            "None".to_owned()
        } else {
            self.mouse_snapshot.pressed_buttons.join(", ")
        }
    }
}

fn summary_tile(
    ui: &mut Ui,
    label: &str,
    value: impl Into<String>,
    accent: Color32,
    palette: Palette,
) {
    Frame::default()
        .fill(palette.tile)
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().strong().color(palette.muted));
            ui.label(
                RichText::new(value.into())
                    .font(FontId::proportional(17.0))
                    .strong()
                    .color(palette.primary),
            );
        });
}

fn panel(ui: &mut Ui, palette: Palette, add_contents: impl FnOnce(&mut Ui)) {
    Frame::default()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, add_contents);
}

fn status_badge(ui: &mut Ui, text: &str, color: Color32) {
    Frame::default()
        .fill(color.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.label(RichText::new(text).strong().color(color));
        });
}

fn section_title(ui: &mut Ui, title: &str, palette: Palette) {
    ui.label(
        RichText::new(title)
            .font(FontId::proportional(18.0))
            .strong()
            .color(palette.primary),
    );
    ui.add_space(6.0);
}

fn vital_tile(
    ui: &mut Ui,
    label: &str,
    value: String,
    caption: &str,
    accent: Color32,
    palette: Palette,
) {
    Frame::default()
        .fill(palette.tile)
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.label(RichText::new(label).strong().color(accent));
            ui.label(
                RichText::new(value)
                    .font(FontId::proportional(24.0))
                    .strong()
                    .color(palette.primary),
            );
            ui.label(RichText::new(caption).small().color(palette.muted));
        });
}

fn metric_row(ui: &mut Ui, label: &str, value: String, palette: Palette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(palette.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).strong().color(palette.primary));
        });
    });
}

fn detail_row(ui: &mut Ui, label: &str, value: &str, palette: Palette) {
    ui.label(RichText::new(label).small().color(palette.muted));
    ui.label(
        RichText::new(trim_middle(value, 46).to_owned())
            .small()
            .strong()
            .color(palette.primary),
    )
    .on_hover_text(value);
}

fn activity_bar(ui: &mut Ui, speed: f32, palette: Palette) {
    let pct = (speed / 1600.0).clamp(0.0, 1.0);
    let desired_size = vec2(ui.available_width(), 10.0);
    let (rect, _) = ui.allocate_exact_size(desired_size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(7), palette.activity_track);
    painter.rect_filled(
        egui::Rect::from_min_size(rect.min, vec2(rect.width() * pct, rect.height())),
        CornerRadius::same(7),
        Color32::from_rgb(86, 156, 255),
    );
    ui.label(
        RichText::new("activity intensity")
            .small()
            .color(palette.muted),
    );
}

fn monitoring_graphs(
    ui: &mut Ui,
    mouse_history: &VecDeque<MouseActivitySample>,
    haptic_history: &VecDeque<HapticSample>,
    palette: Palette,
    height: f32,
) {
    ui.columns(2, |columns| {
        mouse_activity_chart(&mut columns[0], mouse_history, palette, height);
        haptic_output_chart(&mut columns[1], haptic_history, palette, height);
    });
}

fn mouse_activity_chart(
    ui: &mut Ui,
    history: &VecDeque<MouseActivitySample>,
    palette: Palette,
    height: f32,
) {
    let desired_size = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(desired_size, Sense::hover());
    let painter = ui.painter_at(rect);
    chart_frame(&painter, rect, palette);

    if history.len() < 2 {
        empty_chart_label(&painter, rect, "Waiting for mouse activity", palette);
        return;
    }

    let plot = rect.shrink2(vec2(12.0, 18.0));
    draw_grid(&painter, plot, palette);
    draw_mouse_series(
        &painter,
        plot,
        history,
        |sample| sample.speed,
        0.0,
        1600.0,
        Color32::from_rgb(86, 156, 255),
    );
    draw_mouse_series(
        &painter,
        plot,
        history,
        |sample| sample.clicks_per_minute,
        0.0,
        180.0,
        Color32::from_rgb(244, 190, 105),
    );
    draw_mouse_series(
        &painter,
        plot,
        history,
        |sample| sample.buttons_down * 45.0,
        0.0,
        180.0,
        Color32::from_rgb(167, 139, 250),
    );

    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        "Mouse speed / clicks / buttons",
        FontId::proportional(12.0),
        palette.primary,
    );
}

fn haptic_output_chart(
    ui: &mut Ui,
    history: &VecDeque<HapticSample>,
    palette: Palette,
    height: f32,
) {
    let desired_size = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(desired_size, Sense::hover());
    let painter = ui.painter_at(rect);
    chart_frame(&painter, rect, palette);

    if history.len() < 2 {
        empty_chart_label(&painter, rect, "Waiting for haptic output", palette);
        return;
    }

    let plot = rect.shrink2(vec2(12.0, 18.0));
    draw_grid(&painter, plot, palette);
    draw_haptic_series(&painter, plot, history, palette);

    let active = history.back().map(|sample| sample.active).unwrap_or(false);
    let status = if active { "active" } else { "idle" };
    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        format!("Haptic output ({status})"),
        FontId::proportional(12.0),
        palette.primary,
    );
}

fn chart_frame(painter: &egui::Painter, rect: egui::Rect, palette: Palette) {
    painter.rect_filled(rect, CornerRadius::same(8), palette.chart);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, palette.border),
        egui::StrokeKind::Inside,
    );
}

fn empty_chart_label(painter: &egui::Painter, rect: egui::Rect, label: &str, palette: Palette) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        palette.muted,
    );
}

fn draw_mouse_series(
    painter: &egui::Painter,
    rect: egui::Rect,
    history: &VecDeque<MouseActivitySample>,
    value: impl Fn(&MouseActivitySample) -> f32,
    min: f32,
    max: f32,
    color: Color32,
) {
    let points: Vec<_> = history
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
            let normalized = ((value(sample) - min) / (max - min)).clamp(0.0, 1.0);
            let y = rect.bottom() - rect.height() * normalized;
            pos2(x, y)
        })
        .collect();

    if points.len() >= 2 {
        painter.add(egui::Shape::line(points, Stroke::new(1.7, color)));
    }
}

fn draw_haptic_series(
    painter: &egui::Painter,
    rect: egui::Rect,
    history: &VecDeque<HapticSample>,
    palette: Palette,
) {
    let points: Vec<_> = history
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
            let normalized = (sample.intensity / 255.0).clamp(0.0, 1.0);
            let y = rect.bottom() - rect.height() * normalized;
            pos2(x, y)
        })
        .collect();

    if points.len() >= 2 {
        painter.add(egui::Shape::line(
            points,
            Stroke::new(2.0, Color32::from_rgb(255, 122, 86)),
        ));
    }

    for (index, sample) in history.iter().enumerate() {
        if !sample.active {
            continue;
        }

        let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x, rect.top())],
            Stroke::new(1.0, palette.border.gamma_multiply(0.8)),
        );
    }
}

fn trend_chart(
    ui: &mut Ui,
    history: &VecDeque<SensorReading>,
    thresholds: &HealthThresholds,
    palette: Palette,
    height: f32,
) {
    let desired_size = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(desired_size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(8), palette.chart);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, palette.border),
        egui::StrokeKind::Inside,
    );

    if history.len() < 2 {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Waiting for trend data",
            FontId::proportional(15.0),
            palette.muted,
        );
        return;
    }

    let has_ir = history.iter().any(|reading| reading.ir.is_some());
    let vitals_rect = if has_ir {
        egui::Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - 36.0)).shrink(16.0)
    } else {
        rect.shrink(16.0)
    };
    let signal_rect = egui::Rect::from_min_max(
        pos2(rect.left() + 16.0, rect.bottom() - 28.0),
        pos2(rect.right() - 16.0, rect.bottom() - 10.0),
    );

    draw_grid(&painter, vitals_rect, palette);
    draw_threshold_line(
        &painter,
        vitals_rect,
        thresholds.bpm_high_alert,
        40.0,
        160.0,
        Color32::from_rgb(255, 122, 86),
        "high pulse",
    );
    draw_threshold_line(
        &painter,
        vitals_rect,
        thresholds.bpm_low_alert,
        40.0,
        160.0,
        Color32::from_rgb(255, 122, 86),
        "low pulse",
    );
    draw_threshold_line(
        &painter,
        vitals_rect,
        thresholds.spo2_alert,
        80.0,
        100.0,
        Color32::from_rgb(72, 199, 142),
        "SpO2 alert",
    );

    draw_series(
        &painter,
        vitals_rect,
        history,
        |reading| reading.spo2,
        80.0,
        100.0,
        Color32::from_rgb(72, 199, 142),
    );
    draw_series(
        &painter,
        vitals_rect,
        history,
        |reading| Some(reading.bpm),
        40.0,
        160.0,
        Color32::from_rgb(255, 102, 126),
    );
    draw_latest_marker(
        &painter,
        vitals_rect,
        history,
        |reading| reading.spo2,
        80.0,
        100.0,
        Color32::from_rgb(72, 199, 142),
    );
    draw_latest_marker(
        &painter,
        vitals_rect,
        history,
        |reading| Some(reading.bpm),
        40.0,
        160.0,
        Color32::from_rgb(255, 102, 126),
    );

    painter.text(
        rect.left_top() + vec2(14.0, 10.0),
        egui::Align2::LEFT_TOP,
        "SpO2",
        FontId::proportional(13.0),
        Color32::from_rgb(72, 199, 142),
    );
    painter.text(
        rect.left_top() + vec2(70.0, 10.0),
        egui::Align2::LEFT_TOP,
        "Pulse",
        FontId::proportional(13.0),
        Color32::from_rgb(255, 102, 126),
    );
    painter.text(
        vitals_rect.left_top(),
        egui::Align2::LEFT_TOP,
        "160",
        FontId::proportional(11.0),
        palette.muted,
    );
    painter.text(
        vitals_rect.left_bottom(),
        egui::Align2::LEFT_BOTTOM,
        "40",
        FontId::proportional(11.0),
        palette.muted,
    );
    painter.text(
        vitals_rect.right_top(),
        egui::Align2::RIGHT_TOP,
        "100%",
        FontId::proportional(11.0),
        palette.muted,
    );
    painter.text(
        vitals_rect.right_bottom(),
        egui::Align2::RIGHT_BOTTOM,
        "80%",
        FontId::proportional(11.0),
        palette.muted,
    );

    if let Some(latest) = history.back() {
        let spo2 = latest
            .spo2
            .map(|value| format!("SpO2 {:.0}%", value))
            .unwrap_or_else(|| "SpO2 --".to_owned());
        painter.text(
            rect.right_top() + vec2(-14.0, 10.0),
            egui::Align2::RIGHT_TOP,
            format!("Pulse {:.0} BPM  {}", latest.bpm, spo2),
            FontId::proportional(12.0),
            palette.primary,
        );
    }

    if has_ir {
        draw_signal_series(&painter, signal_rect, history, palette);
    }
}

fn draw_series(
    painter: &egui::Painter,
    rect: egui::Rect,
    history: &VecDeque<SensorReading>,
    value: impl Fn(&SensorReading) -> Option<f32>,
    min: f32,
    max: f32,
    color: Color32,
) {
    let points: Vec<_> = history
        .iter()
        .enumerate()
        .filter_map(|(index, reading)| {
            let value = value(reading)?;
            let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
            let normalized = ((value - min) / (max - min)).clamp(0.0, 1.0);
            let y = rect.bottom() - rect.height() * normalized;
            Some(pos2(x, y))
        })
        .collect();

    if points.len() >= 2 {
        painter.add(egui::Shape::line(points, Stroke::new(2.0, color)));
    }
}

fn draw_latest_marker(
    painter: &egui::Painter,
    rect: egui::Rect,
    history: &VecDeque<SensorReading>,
    value: impl Fn(&SensorReading) -> Option<f32>,
    min: f32,
    max: f32,
    color: Color32,
) {
    let Some((index, latest_value)) = history
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, reading)| value(reading).map(|value| (index, value)))
    else {
        return;
    };

    let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
    let normalized = ((latest_value - min) / (max - min)).clamp(0.0, 1.0);
    let y = rect.bottom() - rect.height() * normalized;
    painter.circle_filled(pos2(x, y), 4.0, color);
    painter.circle_stroke(pos2(x, y), 5.5, Stroke::new(1.0, color.gamma_multiply(0.5)));
}

fn draw_grid(painter: &egui::Painter, rect: egui::Rect, palette: Palette) {
    let grid_color = palette.border.gamma_multiply(0.55);

    for step in 1..4 {
        let y = rect.top() + rect.height() * step as f32 / 4.0;
        painter.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, grid_color),
        );
    }

    for step in 1..6 {
        let x = rect.left() + rect.width() * step as f32 / 6.0;
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, grid_color.gamma_multiply(0.65)),
        );
    }
}

fn draw_threshold_line(
    painter: &egui::Painter,
    rect: egui::Rect,
    value: f32,
    min: f32,
    max: f32,
    color: Color32,
    label: &str,
) {
    if !(min..=max).contains(&value) {
        return;
    }

    let normalized = ((value - min) / (max - min)).clamp(0.0, 1.0);
    let y = rect.bottom() - rect.height() * normalized;
    let stroke = Stroke::new(1.0, color.gamma_multiply(0.65));
    let mut x = rect.left();

    while x < rect.right() {
        let end = (x + 7.0).min(rect.right());
        painter.line_segment([pos2(x, y), pos2(end, y)], stroke);
        x += 12.0;
    }

    painter.text(
        pos2(rect.right() - 4.0, y - 2.0),
        egui::Align2::RIGHT_BOTTOM,
        label,
        FontId::proportional(10.0),
        color,
    );
}

fn draw_signal_series(
    painter: &egui::Painter,
    rect: egui::Rect,
    history: &VecDeque<SensorReading>,
    palette: Palette,
) {
    painter.rect_filled(rect, CornerRadius::same(4), palette.activity_track);

    let values: Vec<_> = history.iter().filter_map(|reading| reading.ir).collect();
    if values.len() < 2 {
        return;
    }

    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (max - min).max(1.0);

    let points: Vec<_> = history
        .iter()
        .enumerate()
        .filter_map(|(index, reading)| {
            let ir = reading.ir?;
            let x = rect.left() + rect.width() * index as f32 / (history.len() - 1) as f32;
            let normalized = ((ir - min) / span).clamp(0.0, 1.0);
            let y = rect.bottom() - rect.height() * normalized;
            Some(pos2(x, y))
        })
        .collect();

    if points.len() >= 2 {
        painter.add(egui::Shape::line(
            points,
            Stroke::new(1.5, Color32::from_rgb(86, 156, 255)),
        ));
    }

    painter.text(
        rect.left_top() + vec2(4.0, -2.0),
        egui::Align2::LEFT_BOTTOM,
        "IR signal",
        FontId::proportional(10.0),
        palette.muted,
    );
}

fn level_color(level: HealthLevel) -> Color32 {
    match level {
        HealthLevel::Waiting => Color32::from_rgb(137, 153, 173),
        HealthLevel::Normal => Color32::from_rgb(72, 199, 142),
        HealthLevel::Watch => Color32::from_rgb(244, 190, 105),
        HealthLevel::Alert => Color32::from_rgb(255, 122, 86),
        HealthLevel::Critical => Color32::from_rgb(255, 75, 105),
    }
}

fn mode_color(mode: AppMode) -> Color32 {
    match mode {
        AppMode::Prototype => Color32::from_rgb(244, 190, 105),
        AppMode::Production => Color32::from_rgb(72, 199, 142),
    }
}

fn sensor_color(connected: bool, simulated: bool) -> Color32 {
    if simulated {
        Color32::from_rgb(244, 190, 105)
    } else if connected {
        Color32::from_rgb(72, 199, 142)
    } else {
        Color32::from_rgb(137, 153, 173)
    }
}

fn format_pixels(value: f32) -> String {
    if value >= 1_000_000.0 {
        format!("{:.1} Mpx", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.1} kpx", value / 1_000.0)
    } else {
        format!("{:.0} px", value)
    }
}

fn format_duration_short(duration: Duration) -> String {
    let total_seconds = duration.as_secs();
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;

    if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{:.1}s", duration.as_secs_f32())
    }
}

fn trim_middle(value: &str, max_chars: usize) -> &str {
    if value.chars().count() <= max_chars {
        value
    } else {
        &value[..value
            .char_indices()
            .nth(max_chars)
            .map(|(index, _)| index)
            .unwrap_or(value.len())]
    }
}
