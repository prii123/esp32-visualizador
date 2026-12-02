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
  uint32_t sentAt;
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

// ---- Control desde la PC ----
constexpr int CONTROLS = 6;
constexpr int VALUES = 6;
// Sin senal de la app durante este tiempo se vuelve a la posicion segura.
constexpr uint32_t REMOTE_TIMEOUT_MS = 500;

struct Control {
  char name[16];
  int min, max, value;
} controls[CONTROLS];
int controlCount = 0;

struct Value {
  char name[16];
  float value;
  uint32_t sentAt;
} values[VALUES];
int valueCount = 0;

bool remoteOn = false;
uint32_t lastAlive = 0;

void sendControl(const Control &c) {
  Serial.printf("{\"evt\":\"control\",\"name\":\"%s\",\"min\":%d,\"max\":%d,\"value\":%d}\n", c.name, c.min,
                c.max, c.value);
}

void sendRemote() { Serial.printf("{\"evt\":\"remote\",\"on\":%s}\n", remoteOn ? "true" : "false"); }

// El valor minimo de cada control es su posicion segura.
void resetControls() {
  for (int i = 0; i < controlCount; i++) {
    controls[i].value = controls[i].min;
    sendControl(controls[i]);
  }
}

void setRemote(bool on) {
  remoteOn = on;
  lastAlive = millis();
  resetControls();
  sendRemote();
}

bool alive() { return remoteOn && millis() - lastAlive < REMOTE_TIMEOUT_MS; }

Control *findControl(const char *name) {
  for (int i = 0; i < controlCount; i++) {
    if (!strcmp(controls[i].name, name)) return &controls[i];
  }
  return nullptr;
}

// Donde empieza el valor de `key` en un JSON plano.
const char *field(const char *line, const char *key) {
  const char *found = strstr(line, key);
  return found ? found + strlen(key) : nullptr;
}

void handleSet(const char *line) {
  const char *start = field(line, "\"name\":\"");
  const char *number = field(line, "\"value\":");
  if (!start || !number) return;
  char name[16];
  size_t i = 0;
  for (; start[i] && start[i] != '"' && i + 1 < sizeof(name); i++) name[i] = start[i];
  name[i] = '\0';
  Control *c = findControl(name);
  if (!c || !alive()) return;
  // El limite lo pone tu programa: la app no puede saltarselo.
  c->value = constrain(atoi(number), c->min, c->max);
  lastAlive = millis();
  sendControl(*c);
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
    // Como mucho diez avisos por segundo y pin: una senal rapida no frena tu programa.
    if (w.value >= 0 && millis() - w.sentAt < 100) continue;
    // Si el puerto esta ocupado se reintenta luego, sin frenar tu programa.
    if (Serial.availableForWrite() < 90) return;
    w.value = level;
    w.output = output;
    w.sentAt = millis();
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
  for (int i = 0; i < controlCount; i++) sendControl(controls[i]);
  if (controlCount > 0) sendRemote();
  for (int p = 0; p < PINS; p++) {
    if (!watches[p].watched) continue;
    sendWatch(p);
    if (watches[p].kind != DIGITAL || watches[p].value >= 0) sendState(p);
  }
}

void handle(const char *line) {
  if (strstr(line, "\"cmd\":\"alive\"")) {
    // Una senal atrasada no reactiva un control ya vencido.
    if (alive()) lastAlive = millis();
  } else if (controlCount > 0 && strstr(line, "\"cmd\":\"remote\"")) {
    setRemote(strstr(line, "\"on\":true") != nullptr);
  } else if (strstr(line, "\"cmd\":\"set\"")) {
    handleSet(line);
  } else if (strstr(line, "\"cmd\":\"stop\"")) {
    resetControls();
  } else if (strstr(line, "\"cmd\":\"hello\"")) {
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
  if (remoteOn && !alive()) setRemote(false);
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
  // Llegar a 0 o a 100 % se avisa siempre: la app no debe mostrar potencia que ya no hay.
  bool limit = (duty == 0 || duty == 100) && duty != w.duty;
  if (w.kind == PWM_KIND && w.freq == freq && fabsf(w.duty - duty) < 0.5f && !limit) return;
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

void pinmon_control(const char *name, int min, int max) {
  if (controlCount >= CONTROLS || max <= min || findControl(name)) return;
  Control &c = controls[controlCount++];
  clean(c.name, sizeof(c.name), name);
  c.min = c.value = min;
  c.max = max;
  if (running) sendControl(c);
}

bool pinmon_remote() { return alive(); }

int pinmon_control_value(const char *name) {
  Control *c = findControl(name);
  if (!c) return 0;
  return alive() ? c->value : c->min;
}

void pinmon_value(const char *name, float value) {
  if (!running) return;
  Value *v = nullptr;
  for (int i = 0; i < valueCount && !v; i++) {
    if (!strcmp(values[i].name, name)) v = &values[i];
  }
  if (!v) {
    if (valueCount >= VALUES) return;
    v = &values[valueCount++];
    clean(v->name, sizeof(v->name), name);
  } else {
    // Como mucho cinco por segundo; si no cambia, una vez por segundo.
    uint32_t elapsed = millis() - v->sentAt;
    if (elapsed < 200 || (value == v->value && elapsed < 1000)) return;
  }
  v->value = value;
  v->sentAt = millis();
  Serial.printf("{\"evt\":\"value\",\"name\":\"%s\",\"value\":", v->name);
  Serial.print(value, 1);
  Serial.println('}');
}
