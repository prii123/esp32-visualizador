// Firmware de pruebas para NodeMCU V3 (ESP8266). Habla el mismo protocolo
// que el de la ESP32: un objeto JSON por linea a 115200 baudios.
#include <Arduino.h>
#include <ESP8266WiFi.h>
#include <core_esp8266_waveform.h>

namespace {

constexpr int ADC_PIN = 17;
constexpr int PINS = 18;
constexpr int PWM_MAX_HZ = 10000;
constexpr int MAX_EDGES = 200;
constexpr uint32_t CAPTURE_TIMEOUT_MS = 3000;

enum Mode : uint8_t { M_OFF, M_IN, M_PULLUP, M_PULLDOWN, M_OUT, M_ADC, M_PWM, MODES };
const char *const MODE_NAMES[MODES] = {"off", "input", "input_pullup", "input_pulldown", "output", "adc", "pwm"};

struct Pin {
  Mode mode;
  int value;
  int mv;
  int freq;
  float duty;
} pins[PINS];

volatile uint32_t edgeTimes[MAX_EDGES];
volatile uint8_t edgeLevels[MAX_EDGES];
volatile int edgeCount;
int capturePin;

// Excluye 1 y 3 (USB) y 6-11 (memoria flash).
bool allowed(int p) { return p == ADC_PIN || (p >= 0 && p <= 16 && p != 1 && p != 3 && !(p >= 6 && p <= 11)); }

bool supports(int p, Mode m) {
  if (p == ADC_PIN) return m == M_OFF || m == M_ADC;
  if (m == M_ADC) return false;
  if (m == M_PULLUP) return p != 16;
  if (m == M_PULLDOWN) return p == 16;
  return true;
}

void sendError(const char *msg) { Serial.printf("{\"evt\":\"error\",\"msg\":\"%s\"}\n", msg); }

void sendHello() { Serial.println(F("{\"evt\":\"hello\",\"fw\":\"pinmon\",\"ver\":4,\"mode\":\"test\",\"board\":\"esp8266\"}")); }

void sendPin(int p) {
  const Pin &s = pins[p];
  Serial.printf("{\"evt\":\"pin\",\"pin\":%d,\"mode\":\"%s\",\"value\":%d", p, MODE_NAMES[s.mode], s.value);
  if (s.mode == M_ADC) Serial.printf(",\"mv\":%d", s.mv);
  if (s.mode == M_PWM) {
    Serial.printf(",\"freq\":%d,\"duty\":", s.freq);
    Serial.print(s.duty, 1);
  }
  Serial.printf(",\"t\":%lu}\n", millis());
}

void readAdc() {
  pins[ADC_PIN].value = analogRead(A0);
  // La NodeMCU divide A0 para aceptar de 0 a 3.3 V.
  pins[ADC_PIN].mv = pins[ADC_PIN].value * 3300 / 1023;
}

// Cada pin tiene su propia frecuencia con el generador de ondas del nucleo.
bool applyPwm(int p, int freq, float duty) {
  uint32_t period = 1000000UL / freq;
  uint32_t high = (uint32_t)(period * duty / 100.0f + 0.5f);
  if (high == 0 || high >= period) {
    stopWaveform(p);
    digitalWrite(p, high == 0 ? LOW : HIGH);
  } else if (!startWaveform(p, high, period - high, 0)) {
    return false;
  }
  pins[p].freq = freq;
  pins[p].duty = duty;
  return true;
}

void setMode(int p, Mode mode) {
  if (!supports(p, mode)) {
    sendError("este pin no admite ese modo");
    return;
  }
  if (p != ADC_PIN) {
    if (pins[p].mode == M_PWM) stopWaveform(p);
    if (mode == M_OUT || mode == M_PWM) {
      digitalWrite(p, LOW);
      pinMode(p, OUTPUT);
    } else {
      pinMode(p, mode == M_PULLUP ? INPUT_PULLUP : mode == M_PULLDOWN ? INPUT_PULLDOWN_16 : INPUT);
    }
  }
  pins[p] = Pin{mode, 0, 0, mode == M_PWM ? 1000 : 0, 0};
  if (mode == M_ADC) {
    readAdc();
  } else if (mode != M_OFF && mode != M_PWM) {
    pins[p].value = digitalRead(p);
  }
  sendPin(p);
}

// ---- captura de flancos ----

IRAM_ATTR void onEdge() {
  uint32_t now = esp_get_cycle_count();
  int i = edgeCount;
  if (i < MAX_EDGES) {
    edgeTimes[i] = now;
    edgeLevels[i] = GPIP(capturePin);
    edgeCount = i + 1;
  } else {
    // Lleno: apagar la interrupcion para que una senal rapida no sature la placa.
    GPC(capturePin) &= ~(0xF << GPCI);
  }
}

void capture(int p) {
  edgeCount = 0;
  capturePin = p;
  attachInterrupt(digitalPinToInterrupt(p), onEdge, CHANGE);
  uint32_t start = millis();
  while (edgeCount < MAX_EDGES && millis() - start < CAPTURE_TIMEOUT_MS) delay(1);
  detachInterrupt(digitalPinToInterrupt(p));

  int total = edgeCount;
  Serial.printf("{\"evt\":\"capture\",\"pin\":%d,\"res\":%lu,\"levels\":\"", p,
                (unsigned long)ESP.getCpuFreqMHz() * 1000000UL);
  for (int i = 0; i < total; i++) Serial.print(edgeLevels[i] ? '1' : '0');
  Serial.print(F("\",\"edges\":["));
  for (int i = 0; i < total; i++) {
    if (i) Serial.print(',');
    Serial.print(edgeTimes[i] - edgeTimes[0]);
  }
  Serial.println(F("]}"));
}

// ---- comandos ----

// Lectura minima de un JSON plano: devuelve donde empieza el valor de `key`.
const char *field(const char *line, const char *key) {
  char pattern[16];
  snprintf(pattern, sizeof(pattern), "\"%s\":", key);
  const char *found = strstr(line, pattern);
  return found ? found + strlen(pattern) : nullptr;
}

bool text(const char *line, const char *key, char *out, size_t size) {
  const char *v = field(line, key);
  if (!v || *v != '"') return false;
  size_t i = 0;
  for (v++; *v && *v != '"' && i + 1 < size; v++) out[i++] = *v;
  out[i] = '\0';
  return *v == '"';
}

bool number(const char *line, const char *key, float &out) {
  const char *v = field(line, key);
  if (!v) return false;
  char *end;
  out = strtod(v, &end);
  return end != v;
}

void handle(const char *line) {
  char cmd[12];
  if (!text(line, "cmd", cmd, sizeof(cmd))) return sendError("falta cmd");
  if (!strcmp(cmd, "hello")) return sendHello();
  if (!strcmp(cmd, "state")) {
    for (int p = 0; p < PINS; p++) {
      if (pins[p].mode != M_OFF) sendPin(p);
    }
    return;
  }

  float number1;
  if (!number(line, "pin", number1) || !allowed((int)number1)) return sendError("pin no permitido");
  int p = (int)number1;

  if (!strcmp(cmd, "mode")) {
    char name[20];
    if (text(line, "mode", name, sizeof(name))) {
      for (int m = 0; m < MODES; m++) {
        if (!strcmp(name, MODE_NAMES[m])) return setMode(p, (Mode)m);
      }
    }
    sendError("modo desconocido");
  } else if (!strcmp(cmd, "write")) {
    float value;
    if (pins[p].mode != M_OUT || !number(line, "value", value)) return sendError("el pin debe estar en modo output");
    digitalWrite(p, value != 0 ? HIGH : LOW);
    pins[p].value = digitalRead(p);
    sendPin(p);
  } else if (!strcmp(cmd, "pwm")) {
    float freq, duty;
    if (pins[p].mode != M_PWM || !number(line, "freq", freq) || !number(line, "duty", duty)) {
      return sendError("el pin debe estar en modo pwm");
    }
    if (freq < 1 || freq > PWM_MAX_HZ || duty < 0 || duty > 100) {
      return sendError("pwm fuera de rango: 1-10000 Hz, 0-100 %");
    }
    if (!applyPwm(p, (int)freq, duty)) sendError("no se pudo aplicar el pwm");
    sendPin(p);
  } else if (!strcmp(cmd, "capture")) {
    // GPIO16 no tiene interrupciones.
    if (p == 16 || p == ADC_PIN || pins[p].mode == M_OFF) return sendError("este pin no se puede capturar");
    capture(p);
  } else {
    sendError("comando desconocido");
  }
}

void readCommands() {
  static char line[128];
  static size_t len = 0;
  static bool overflow = false;
  while (Serial.available()) {
    char c = Serial.read();
    if (c == '\n') {
      line[len] = '\0';
      if (!overflow && len > 0) handle(line);
      len = 0;
      overflow = false;
    } else if (c == '\r') {
      continue;
    } else if (len + 1 < sizeof(line)) {
      line[len++] = c;
    } else {
      overflow = true;
    }
  }
}

void pollPins() {
  for (int p = 0; p <= 16; p++) {
    Pin &s = pins[p];
    if (s.mode == M_OFF || s.mode == M_PWM) continue;
    int level = digitalRead(p);
    if (level != s.value) {
      s.value = level;
      sendPin(p);
    }
  }

  static uint32_t lastAdc = 0;
  if (pins[ADC_PIN].mode == M_ADC && millis() - lastAdc >= 50) {
    lastAdc = millis();
    int before = pins[ADC_PIN].mv;
    int raw = pins[ADC_PIN].value;
    readAdc();
    if (abs(pins[ADC_PIN].mv - before) >= 20) {
      sendPin(ADC_PIN);
    } else {
      pins[ADC_PIN].mv = before;
      pins[ADC_PIN].value = raw;
    }
  }
}

}  // namespace

void setup() {
  WiFi.persistent(false);
  WiFi.mode(WIFI_OFF);
  Serial.setRxBufferSize(512);
  Serial.begin(115200);
  Serial.println();
  sendHello();
}

void loop() {
  readCommands();
  pollPins();
  // Cede tiempo al sistema y fija el muestreo en unos 5 ms.
  delay(5);
}
