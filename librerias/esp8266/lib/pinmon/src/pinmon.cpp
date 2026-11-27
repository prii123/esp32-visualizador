#include "pinmon.h"

#include <Schedule.h>

namespace {

constexpr int ADC_PIN = 17;
constexpr int PINS = 18;
constexpr size_t NAME_LEN = 24;

enum Kind : uint8_t { DIGITAL, ANALOG, PWM_KIND };

struct Watch {
  bool watched;
  Kind kind;
  char name[NAME_LEN];
  // Ultimo estado enviado; value es -1 si aun no se envio.
  int8_t value;
  bool output;
  int mv;
  int freq;
  float duty;
} watches[PINS];

bool running = false;

// ESP-NOW: los callbacks solo anotan; el resumen se envia fuera de ellos.
struct EspNow {
  uint32_t tx, fail, rx;
  uint8_t txPeer[6], rxPeer[6];
  int rxLen;
  bool dirty;
} espnow;
uint32_t minHeap = UINT32_MAX;

bool allowed(int p) { return p == ADC_PIN || (p >= 0 && p <= 16 && p != 1 && p != 3 && !(p >= 6 && p <= 11)); }

// Quita lo que romperia el JSON.
void clean(char *out, size_t size, const char *text) {
  size_t i = 0;
  for (; text && *text && i + 1 < size; text++) {
    char c = *text;
    out[i++] = (c == '"' || c == '\\' || (uint8_t)c < 32) ? '\'' : c;
  }
  out[i] = '\0';
}

void sendHello() {
  Serial.println(F("{\"evt\":\"hello\",\"fw\":\"pinmon\",\"ver\":4,\"mode\":\"observer\",\"board\":\"esp8266\"}"));
}

void sendWatch(int p) { Serial.printf("{\"evt\":\"watch\",\"pin\":%d,\"name\":\"%s\"}\n", p, watches[p].name); }

void sendState(int p) {
  const Watch &w = watches[p];
  const char *mode = w.kind == ANALOG ? "adc" : w.kind == PWM_KIND ? "pwm" : w.output ? "output" : "input";
  Serial.printf("{\"evt\":\"pin\",\"pin\":%d,\"mode\":\"%s\",\"value\":%d", p, mode,
                w.kind == DIGITAL && w.value > 0 ? 1 : 0);
  if (w.kind == ANALOG) Serial.printf(",\"mv\":%d", w.mv);
  if (w.kind == PWM_KIND) {
    Serial.printf(",\"freq\":%d,\"duty\":", w.freq);
    Serial.print(w.duty, 1);
  }
  Serial.printf(",\"t\":%lu}\n", millis());
}

// Solo lee registros: no cambia nada de la configuracion del pin.
bool isOutput(int p) { return p == 16 ? (GP16E & 1) : (GPE & (1 << p)); }

void pollPins() {
  for (int p = 0; p <= 16; p++) {
    Watch &w = watches[p];
    if (!w.watched || w.kind != DIGITAL) continue;
    int level = digitalRead(p);
    bool output = isOutput(p);
    if (level == w.value && output == w.output) continue;
    // Si el puerto esta ocupado se reintenta luego, sin frenar tu programa.
    if (Serial.availableForWrite() < 90) return;
    w.value = level;
    w.output = output;
    sendState(p);
  }
}

void sendSystem() {
  char reset[40];
  clean(reset, sizeof(reset), ESP.getResetReason().c_str());
  Serial.printf("{\"evt\":\"sys\",\"uptime\":%lu,\"heap\":%u,\"min_heap\":%u,\"reset\":\"%s\",\"tasks\":[]}\n",
                millis(), ESP.getFreeHeap(), minHeap, reset);
}

void sendEspNow();

void sendEverything() {
  if (espnow.tx || espnow.rx) sendEspNow();
  for (int p = 0; p < PINS; p++) {
    if (!watches[p].watched) continue;
    sendWatch(p);
    if (watches[p].kind != DIGITAL || watches[p].value >= 0) sendState(p);
  }
}

void handle(const char *line) {
  if (strstr(line, "\"cmd\":\"hello\"")) {
    sendHello();
  } else if (strstr(line, "\"cmd\":\"state\"")) {
    sendEverything();
  } else {
    Serial.println(F("{\"evt\":\"error\",\"msg\":\"modo observador: solo se puede mirar\"}"));
  }
}

void readCommands() {
  static char line[96];
  static size_t len = 0;
  while (Serial.available()) {
    char c = Serial.read();
    if (c == '\n') {
      line[len] = '\0';
      if (len > 0) handle(line);
      len = 0;
    } else if (c != '\r' && len + 1 < sizeof(line)) {
      line[len++] = c;
    }
  }
}

void sendEspNow() {
  const uint8_t *t = espnow.txPeer, *r = espnow.rxPeer;
  espnow.dirty = false;
  Serial.printf(
      "{\"evt\":\"espnow\",\"tx\":%u,\"fail\":%u,\"rx\":%u,\"tx_peer\":\"%02X:%02X:%02X:%02X:%02X:%02X\","
      "\"rx_peer\":\"%02X:%02X:%02X:%02X:%02X:%02X\",\"rx_len\":%d}\n",
      espnow.tx, espnow.fail, espnow.rx, t[0], t[1], t[2], t[3], t[4], t[5], r[0], r[1], r[2], r[3], r[4], r[5],
      espnow.rxLen);
}

bool update() {
  static uint32_t lastSystem = 0, lastEspNow = 0;
  if (espnow.dirty && millis() - lastEspNow >= 100) {
    lastEspNow = millis();
    sendEspNow();
  }
  readCommands();
  pollPins();
  minHeap = std::min<uint32_t>(minHeap, ESP.getFreeHeap());
  if (millis() - lastSystem >= 1000) {
    lastSystem = millis();
    sendSystem();
  }
  return true;  // seguir programada
}

}  // namespace

void pinmon_start_observer() {
  if (running) return;
  running = true;
  Serial.begin(115200);
  Serial.println();
  sendHello();
  sendEverything();
  schedule_recurrent_function_us(update, 5000);
}

void pinmon_watch(int pin, const char *name) {
  if (!allowed(pin)) return;
  Watch &w = watches[pin];
  w.watched = true;
  w.kind = pin == ADC_PIN ? ANALOG : DIGITAL;
  w.value = -1;
  clean(w.name, NAME_LEN, name);
  if (running) sendWatch(pin);
}

void pinmon_step(const char *name) {
  if (!running) return;
  char safe[NAME_LEN];
  clean(safe, sizeof(safe), name);
  Serial.printf("{\"evt\":\"step\",\"name\":\"%s\",\"us\":%llu}\n", safe, micros64());
}

void pinmon_report_mv(int pin, int mv) {
  if (!running || !allowed(pin) || !watches[pin].watched) return;
  Watch &w = watches[pin];
  static uint32_t lastSent = 0;
  // La primera vez siempre se envia; luego solo cambios apreciables.
  if (lastSent != 0 && w.kind == ANALOG && (abs(mv - w.mv) < 20 || millis() - lastSent < 50)) return;
  w.kind = ANALOG;
  w.mv = mv;
  lastSent = millis();
  sendState(pin);
}

void pinmon_report_pwm(int pin, int freq, float duty) {
  if (!running || pin == ADC_PIN || !allowed(pin) || !watches[pin].watched) return;
  Watch &w = watches[pin];
  duty = constrain(duty, 0.0f, 100.0f);
  if (w.kind == PWM_KIND && w.freq == freq && fabsf(w.duty - duty) < 0.5f) return;
  w.kind = PWM_KIND;
  w.freq = freq;
  w.duty = duty;
  sendState(pin);
}

void pinmon_espnow_sent(const uint8_t *mac, bool ok) {
  espnow.tx++;
  if (!ok) espnow.fail++;
  if (mac) memcpy(espnow.txPeer, mac, 6);
  espnow.dirty = true;
}

void pinmon_espnow_received(const uint8_t *mac, int len) {
  espnow.rx++;
  espnow.rxLen = len;
  if (mac) memcpy(espnow.rxPeer, mac, 6);
  espnow.dirty = true;
}
