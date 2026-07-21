# Pulse Mouse Guard

A Rust desktop prototype for a gamer-focused mouse health monitor.

The product target is a mouse with an embedded pulse oximeter. Today the app reads pulse oximeter values from a separate Arduino UNO over serial USB, monitors mouse activity on the desktop, and raises a native notification when the health status escalates.

This is a prototype only. It is not a medical device, diagnostic tool, emergency alerting system, or substitute for professional care.

## Features

- Native Rust desktop UI with `egui`/`eframe`.
- Bundled Xiphos Labs logo in the app header.
- Fixed 960x640 laptop-friendly window that cannot be resized or maximized, with vertical scrolling for lower controls.
- Arduino serial reader for pulse, optional SpO2, and MAX30105 IR signal strength.
- Flexible parser for JSON such as `{"ir":50123,"bpm":76.4,"avg_bpm":74}`, plus older `BPM: 76, SpO2: 98`, `HR=76 SPO2=98`, or `76,98` lines.
- Expanded mouse activity monitor for position, movement deltas, pressed buttons, speed, clicks, distance, idle time, session stats, and Windows-reported mouse device/company details.
- Gamer-style dashboard with live condition, enhanced monitoring graphs, serial logs, and adjustable alert thresholds.
- Haptic controller controls for enable/disable, intensity, duration, pattern, test pulse, stop, and automatic alert feedback.
- Maximizable monitoring graph focus view inside the fixed desktop window, covering vitals, IR signal, mouse activity, and haptic output.
- Prototype mode for simulator/raw diagnostics and production mode for a cleaner live monitoring workflow.
- Dark and light theme switch built into the header.
- Optional Windows toast notifications for alert and critical states.
- Runtime test notification button for checking Windows notification permissions.
- Toggleable background monitoring so users can choose whether monitoring continues while the window is minimized or unfocused.
- Built-in simulator so you can test the UI before wiring the Arduino.

## UI Modes

Use the mode switch in the app header to choose the workflow:

- Prototype mode enables the sensor simulator, raw serial activity, raw sample display, and alert threshold tuning.
- Production mode stops simulator data, hides development diagnostics, and keeps the interface focused on live serial monitoring.

## Run

On Windows with the default MSVC Rust toolchain, install **Visual Studio Build Tools** or **Visual Studio Community** with the **Desktop development with C++** workload first. Rust needs the MSVC linker, desktop MSVC libraries, and Windows SDK libraries to build GUI applications.

```powershell
cargo run
```

For a production build:

```powershell
cargo build --release
```

## Test

Run the automated checks from the project directory:

```powershell
cargo test
```

A working build reports every test as `ok` and ends with `test result: ok`. The tests cover serial sensor formats and invalid data, haptic status parsing, health alert thresholds and stale readings, and mouse metadata helpers.

If `cargo run` fails with `LINK : fatal error LNK1104: cannot open file 'msvcrt.lib'`, your Visual Studio install has `link.exe` but is missing the desktop MSVC library component or the Developer PowerShell environment. Modify Visual Studio and make sure these are installed:

- Desktop development with C++ workload.
- MSVC C++ x64/x86 build tools.
- Windows 10 or Windows 11 SDK.

Then run from **Developer PowerShell for VS** or open a new terminal after repair.

## Arduino Serial Protocol

Set the Arduino serial baud rate to `115200` by default and print one JSON reading per line:

```text
{"ir":50123,"bpm":76.4,"avg_bpm":74}
```

The example sketch in `arduino/serial_format_example.ino` reads a SparkFun MAX30105-compatible sensor and sends `ir`, instant `bpm`, and smoothed `avg_bpm`. The desktop app uses `bpm` when it is valid and falls back to `avg_bpm` while the instant value is still warming up.

This sketch does not calculate SpO2. The app will show `--` for SpO2 and evaluate the live condition from pulse only. If you later add SpO2 calculation to the Arduino, include a `spo2` field in the JSON:

```text
{"ir":50123,"bpm":76.4,"avg_bpm":74,"spo2":98}
```

## Haptic Controller Protocol

The desktop app can send newline-terminated commands to the same Arduino serial port:

```text
HAPTIC ENABLE 1
HAPTIC SET 160 180 SOFT
HAPTIC TEST 200 280 WARN
HAPTIC STOP
```

The example sketch drives a haptic motor controller from PWM pin `9`. It also reports haptic status in the regular JSON stream:

```text
{"ir":50123,"bpm":76.4,"avg_bpm":74,"haptic_enabled":true,"haptic_active":false,"haptic_intensity":160}
```

Use a proper haptic driver or transistor circuit between the Arduino and motor. Do not power a vibration motor directly from an Arduino GPIO pin.

## Default Health Thresholds

The default ranges are intentionally conservative and configurable in the UI:

- SpO2 watch: below 95%.
- SpO2 alert: 92% or below.
- SpO2 critical: 88% or below.
- Resting pulse watch range: below 60 BPM or above 100 BPM.
- Alert pulse range: 50 BPM or below, or 120 BPM or above.

These defaults are based on general public guidance that normal SpO2 is often 95% to 100% for most people, and adult resting pulse is commonly 60 to 100 BPM. Individual needs vary, especially with known health conditions, medication, exercise, anxiety, sleep, or altitude.

## Product Path

The current prototype treats the oximeter as a separate Arduino device. For the embedded mouse version, keep the UI and health logic and replace the serial reader with the final hardware input path.

Expected production connection paths:

- USB 2.4 GHz wireless receiver.
- Bluetooth or Bluetooth Low Energy.
- Wired USB-C to USB.

Possible software input paths:

- USB HID feature reports from custom mouse firmware.
- A second virtual COM port exposed by the mouse.
- BLE GATT characteristics for pulse and SpO2.

Expected production data:

- Mouse identity: device ID, firmware version, model, transport type, battery level, connection quality.
- Mouse movement and actions: x/y movement, speed, click events, pressed buttons, scroll movement, DPI/profile state, idle/activity duration.
- Pulse oximeter data: raw IR, raw red/green if available, BPM, averaged BPM, SpO2, signal quality, contact/finger-detected status, sample index, timestamp.

## Safety Notes

Pulse oximeters can produce inaccurate readings because of motion, poor contact, cold hands, nail polish, skin pigmentation effects, ambient light, and low perfusion. The app uses repeated readings and simple thresholds, but it cannot determine whether a reading is clinically valid.

## References Used For Defaults

- [Cleveland Clinic](https://my.clevelandclinic.org/health/diagnostics/22447-blood-oxygen-level): normal pulse oximeter readings are commonly 95% to 100% for most people.
- [MedlinePlus](https://medlineplus.gov/lab-tests/pulse-oximetry/): normal oxygen saturation is commonly 95% to 100%, with lower acceptable levels possible for some health conditions or altitude.
- [Mayo Clinic Health System](https://www.mayoclinichealthsystem.org/hometown-health/speaking-of-health/know-your-numbers-heart-rate): adult resting heart rate is typically 60 to 100 BPM when calm and at rest.
