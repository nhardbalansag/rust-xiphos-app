#include <Wire.h>
#include "MAX30105.h"
#include "heartRate.h"

MAX30105 sensor;

const byte RATE_SIZE = 4;
const float MIN_VALID_BPM = 30.0;
const float MAX_VALID_BPM = 200.0;
const unsigned long SERIAL_INTERVAL_MS = 50;
const byte HAPTIC_PIN = 9;
const byte HAPTIC_DEFAULT_INTENSITY = 160;
const unsigned int HAPTIC_DEFAULT_DURATION_MS = 180;

byte rates[RATE_SIZE];
byte rateSpot = 0;
unsigned long lastBeatTime = 0;
float currentBPM = 0.0;
byte avgBPM = 0;

unsigned long lastSerialSend = 0;
bool hapticEnabled = false;
bool hapticActive = false;
byte hapticIntensity = HAPTIC_DEFAULT_INTENSITY;
unsigned long hapticStopAt = 0;
String commandBuffer = "";

void setup() {
  Serial.begin(115200);
  pinMode(HAPTIC_PIN, OUTPUT);
  analogWrite(HAPTIC_PIN, 0);

  if (!initializeSensor()) {
    Serial.println("{\"error\":\"sensor_not_found\"}");
    while (1) delay(100);
  }
}

void loop() {
  unsigned long now = millis();
  long irValue = sensor.getIR();

  readCommands();
  updateHaptic(now);

  if (checkForBeat(irValue)) {
    updateHeartRate(now);
  }

  if (now - lastSerialSend >= SERIAL_INTERVAL_MS) {
    sendJSON(irValue);
    lastSerialSend = now;
  }
}

bool initializeSensor() {
  if (!sensor.begin(Wire, I2C_SPEED_FAST)) {
    return false;
  }

  sensor.setup();
  return true;
}

void updateHeartRate(unsigned long currentTime) {
  unsigned long delta = currentTime - lastBeatTime;

  if (delta < 10) return;

  float instantBPM = 60000.0 / delta;

  if (isBPMValid(instantBPM)) {
    currentBPM = instantBPM;
    addToAverage((byte)currentBPM);
  }

  lastBeatTime = currentTime;
}

bool isBPMValid(float bpmValue) {
  return bpmValue >= MIN_VALID_BPM && bpmValue <= MAX_VALID_BPM;
}

void addToAverage(byte newBPM) {
  rates[rateSpot++] = newBPM;
  rateSpot %= RATE_SIZE;

  unsigned int sum = 0;
  for (byte i = 0; i < RATE_SIZE; i++) {
    sum += rates[i];
  }
  avgBPM = sum / RATE_SIZE;
}

void sendJSON(long irValue) {
  Serial.print('{');
  Serial.print("\"ir\":");
  Serial.print(irValue);
  Serial.print(",\"bpm\":");
  Serial.print(currentBPM, 1);
  Serial.print(",\"avg_bpm\":");
  Serial.print(avgBPM);
  Serial.print(",\"haptic_enabled\":");
  Serial.print(hapticEnabled ? "true" : "false");
  Serial.print(",\"haptic_active\":");
  Serial.print(hapticActive ? "true" : "false");
  Serial.print(",\"haptic_intensity\":");
  Serial.print(hapticIntensity);
  Serial.println('}');
}

void readCommands() {
  while (Serial.available() > 0) {
    char incoming = (char)Serial.read();

    if (incoming == '\n' || incoming == '\r') {
      if (commandBuffer.length() > 0) {
        handleCommand(commandBuffer);
        commandBuffer = "";
      }
    } else if (commandBuffer.length() < 80) {
      commandBuffer += incoming;
    } else {
      commandBuffer = "";
    }
  }
}

void handleCommand(String command) {
  command.trim();

  if (command.startsWith("HAPTIC ENABLE ")) {
    int enabled = command.substring(14).toInt();
    hapticEnabled = enabled == 1;
    if (!hapticEnabled) stopHaptic();
    acknowledgeHaptic();
    return;
  }

  if (command.startsWith("HAPTIC SET ")) {
    int intensity = HAPTIC_DEFAULT_INTENSITY;
    int durationMs = HAPTIC_DEFAULT_DURATION_MS;
    char pattern[16] = "SOFT";
    sscanf(command.c_str(), "HAPTIC SET %d %d %15s", &intensity, &durationMs, pattern);
    hapticIntensity = constrain(intensity, 0, 255);
    acknowledgeHaptic();
    return;
  }

  if (command.startsWith("HAPTIC TEST ")) {
    int intensity = HAPTIC_DEFAULT_INTENSITY;
    int durationMs = HAPTIC_DEFAULT_DURATION_MS;
    char pattern[16] = "SOFT";
    sscanf(command.c_str(), "HAPTIC TEST %d %d %15s", &intensity, &durationMs, pattern);
    startHaptic(constrain(intensity, 0, 255), constrain(durationMs, 20, 1000));
    acknowledgeHaptic();
    return;
  }

  if (command == "HAPTIC STOP") {
    stopHaptic();
    acknowledgeHaptic();
  }
}

void startHaptic(byte intensity, unsigned int durationMs) {
  if (!hapticEnabled) return;

  hapticIntensity = intensity;
  hapticActive = true;
  hapticStopAt = millis() + durationMs;
  analogWrite(HAPTIC_PIN, hapticIntensity);
}

void stopHaptic() {
  hapticActive = false;
  hapticStopAt = 0;
  analogWrite(HAPTIC_PIN, 0);
}

void updateHaptic(unsigned long now) {
  if (hapticActive && hapticStopAt > 0 && now >= hapticStopAt) {
    stopHaptic();
  }
}

void acknowledgeHaptic() {
  Serial.print("{\"haptic_enabled\":");
  Serial.print(hapticEnabled ? "true" : "false");
  Serial.print(",\"haptic_active\":");
  Serial.print(hapticActive ? "true" : "false");
  Serial.print(",\"haptic_intensity\":");
  Serial.print(hapticIntensity);
  Serial.println('}');
}
