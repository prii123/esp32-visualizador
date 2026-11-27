// Firmware de pruebas para ATmega328P. Habla el mismo protocolo que los otros:
// un JSON por linea. La placa elegida en Arduino IDE decide la variante:
//   "Arduino Nano"                      -> Nano, 16 MHz, 115200 baudios
//   "Arduino Pro or Pro Mini" (8 MHz)   -> chip suelto sin cristal, 38400 baudios

#include <avr/power.h>

#if F_CPU == 8000000L
#define BOARD_ID "atmega328"
// Con el reloj interno, 115200 tendria demasiado error.
const long BAUD = 38400;
#else
#define BOARD_ID "nano"
const long BAUD = 115200;
#endif

const uint8_t PINS = 22;        // 0-13 digitales, 14-19 = A0-A5, 20-21 = A6-A7
const uint8_t MAX_EDGES = 100;  // el chip solo tiene 2 KB de RAM
const unsigned long CAPTURE_TIMEOUT_MS = 3000;
const long PWM_MAX_HZ = 40000;

enum Mode : uint8_t { M_OFF, M_IN, M_PULLUP, M_OUT, M_ADC, M_PWM, M_COUNT };
const char *const MODE_NAMES[M_COUNT] = {"off", "input", "input_pullup", "output", "adc", "pwm"};

struct PinState {
  Mode mode;
  int value;
  int mv;
  float duty;
} pins[PINS];

long timer1Hz = 1000;  // D9 y D10 comparten esta frecuencia

volatile unsigned long edgeTimes[MAX_EDGES];
volatile uint8_t edgeLevels[MAX_EDGES];
volatile uint8_t edgeCount;
volatile uint8_t capturePin;

// 0 y 1 son el puerto serie.
bool allowed(int p) { return p >= 2 && p < PINS; }

bool hasPwm(uint8_t p) { return p == 3 || p == 5 || p == 6 || p == 9 || p == 10 || p == 11; }

bool supports(uint8_t p, Mode m) {
  if (m == M_OFF) return true;
  if (p >= 20) return m == M_ADC;  // A6 y A7 solo son analogicos
  if (m == M_ADC) return p >= 14;
  if (m == M_PWM) return hasPwm(p);
  return true;
}

// Frecuencia real del pin: solo 9 y 10 se pueden ajustar.
long pwmHz(uint8_t p) {
  if (p == 9 || p == 10) return timer1Hz;
  // Las frecuencias fijas dependen del reloj.
  long base = (p == 5 || p == 6) ? 976 : 490;
  return F_CPU == 8000000L ? base / 2 : base;
}

void sendError(const __FlashStringHelper *msg) {
  Serial.print(F("{\"evt\":\"error\",\"msg\":\""));
  Serial.print(msg);
  Serial.println(F("\"}"));
}

void sendHello() {
  Serial.println(F("{\"evt\":\"hello\",\"fw\":\"pinmon\",\"ver\":4,\"mode\":\"test\",\"board\":\"" BOARD_ID "\"}"));
}

void sendPin(uint8_t p) {
  const PinState &s = pins[p];
  Serial.print(F("{\"evt\":\"pin\",\"pin\":"));
  Serial.print(p);
  Serial.print(F(",\"mode\":\""));
  Serial.print(MODE_NAMES[s.mode]);
  Serial.print(F("\",\"value\":"));
  Serial.print(s.value);
  if (s.mode == M_ADC) {
    Serial.print(F(",\"mv\":"));
    Serial.print(s.mv);
  }
  if (s.mode == M_PWM) {
    Serial.print(F(",\"freq\":"));
    Serial.print(pwmHz(p));
    Serial.print(F(",\"duty\":"));
    Serial.print(s.duty, 1);
  }
  Serial.print(F(",\"t\":"));
  Serial.print(millis());
  Serial.println('}');
}

void readAdc(uint8_t p) {
  pins[p].value = analogRead(p >= 20 ? A6 + (p - 20) : p);
  // Referencia de 5 V (la alimentacion del chip).
  pins[p].mv = (long)pins[p].value * 5000 / 1023;
}

// ---- PWM ----

// Timer1 en modo "fast PWM" con tope ICR1: frecuencia libre en 9 y 10.
void configureTimer1(long hz) {
  const uint16_t prescalers[] = {1, 8, 64, 256, 1024};
  uint8_t i = 0;
  uint32_t top = F_CPU / hz;
  while (i < 4 && top / prescalers[i] > 65536UL) i++;
  top = top / prescalers[i];
  noInterrupts();
  TCCR1A = (TCCR1A & (_BV(COM1A1) | _BV(COM1B1))) | _BV(WGM11);
  TCCR1B = _BV(WGM13) | _BV(WGM12) | (i + 1);
  ICR1 = top - 1;
  TCNT1 = 0;
  interrupts();
  timer1Hz = hz;
}

void applyTimer1Duty(uint8_t p) {
  uint8_t connect = p == 9 ? _BV(COM1A1) : _BV(COM1B1);
  float duty = pins[p].duty;
  // En los extremos se desconecta el temporizador para no dejar pulsos sueltos.
  if (duty <= 0 || duty >= 100) {
    TCCR1A &= ~connect;
    digitalWrite(p, duty >= 100 ? HIGH : LOW);
    return;
  }
  uint16_t counts = (uint16_t)((ICR1 + 1UL) * duty / 100.0);
  if (counts > 0) counts--;
  if (p == 9) OCR1A = counts;
  else OCR1B = counts;
  TCCR1A |= connect;
}

void applyPwm(uint8_t p, long hz, float duty) {
  pins[p].duty = duty;
  if (p == 9 || p == 10) {
    if (hz != timer1Hz) configureTimer1(hz);
    // Al cambiar la frecuencia hay que recalcular los dos canales.
    for (uint8_t q = 9; q <= 10; q++) {
      if (pins[q].mode != M_PWM) continue;
      applyTimer1Duty(q);
      if (q != p) sendPin(q);
    }
  } else {
    analogWrite(p, (int)(duty * 255 / 100 + 0.5));
  }
}

void release(uint8_t p) {
  if (pins[p].mode != M_PWM) return;
  if (p == 9) TCCR1A &= ~_BV(COM1A1);
  else if (p == 10) TCCR1A &= ~_BV(COM1B1);
  else digitalWrite(p, LOW);  // digitalWrite desconecta el temporizador
}

void setMode(uint8_t p, Mode mode) {
  if (!supports(p, mode)) {
    sendError(F("este pin no admite ese modo"));
    return;
  }
  release(p);
  if (p < 20) {
    if (mode == M_OUT || mode == M_PWM) {
      digitalWrite(p, LOW);
      pinMode(p, OUTPUT);
    } else {
      pinMode(p, mode == M_PULLUP ? INPUT_PULLUP : INPUT);
    }
  }
  pins[p].mode = mode;
  pins[p].value = 0;
  pins[p].mv = 0;
  pins[p].duty = 0;
  if (mode == M_PWM && (p == 9 || p == 10)) configureTimer1(timer1Hz);
  if (mode == M_ADC) readAdc(p);
  else if (mode != M_OFF && mode != M_PWM) pins[p].value = digitalRead(p);
  sendPin(p);
}

// ---- captura de flancos (interrupcion por cambio de pin) ----

void onChange() {
  unsigned long now = micros();
  uint8_t p = capturePin;
  uint8_t i = edgeCount;
  if (i < MAX_EDGES) {
    edgeTimes[i] = now;
    edgeLevels[i] = (*portInputRegister(digitalPinToPort(p)) & digitalPinToBitMask(p)) != 0;
    edgeCount = i + 1;
  } else {
    // Lleno: se apaga para que una senal rapida no bloquee el chip.
    *digitalPinToPCMSK(p) &= ~_BV(digitalPinToPCMSKbit(p));
  }
}

ISR(PCINT0_vect) { onChange(); }
ISR(PCINT1_vect) { onChange(); }
ISR(PCINT2_vect) { onChange(); }

void capture(uint8_t p) {
  Serial.flush();  // las interrupciones del envio falsearian los tiempos
  edgeCount = 0;
  capturePin = p;
  PCIFR = _BV(digitalPinToPCICRbit(p));
  *digitalPinToPCMSK(p) |= _BV(digitalPinToPCMSKbit(p));
  *digitalPinToPCICR(p) |= _BV(digitalPinToPCICRbit(p));
  unsigned long start = millis();
  while (edgeCount < MAX_EDGES && millis() - start < CAPTURE_TIMEOUT_MS) {
  }
  *digitalPinToPCMSK(p) &= ~_BV(digitalPinToPCMSKbit(p));
  *digitalPinToPCICR(p) &= ~_BV(digitalPinToPCICRbit(p));

  uint8_t total = edgeCount;
  Serial.print(F("{\"evt\":\"capture\",\"pin\":"));
  Serial.print(p);
  Serial.print(F(",\"res\":1000000,\"levels\":\""));
  for (uint8_t i = 0; i < total; i++) Serial.print(edgeLevels[i] ? '1' : '0');
  Serial.print(F("\",\"edges\":["));
  for (uint8_t i = 0; i < total; i++) {
    if (i) Serial.print(',');
    Serial.print(edgeTimes[i] - edgeTimes[0]);
  }
  Serial.println(F("]}"));
}

// ---- comandos ----

// Lectura minima de un JSON plano: devuelve donde empieza el valor de `key`.
const char *field(const char *line, const char *key) {
  char pattern[10];
  snprintf(pattern, sizeof(pattern), "\"%s\":", key);
  const char *found = strstr(line, pattern);
  return found ? found + strlen(pattern) : NULL;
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
  char cmd[10];
  if (!text(line, "cmd", cmd, sizeof(cmd))) return sendError(F("falta cmd"));
  if (!strcmp(cmd, "hello")) return sendHello();
  if (!strcmp(cmd, "state")) {
    for (uint8_t p = 0; p < PINS; p++) {
      if (pins[p].mode != M_OFF) sendPin(p);
    }
    return;
  }

  float n;
  if (!number(line, "pin", n) || !allowed((int)n)) return sendError(F("pin no permitido"));
  uint8_t p = (uint8_t)n;

  if (!strcmp(cmd, "mode")) {
    char name[16];
    if (text(line, "mode", name, sizeof(name))) {
      for (uint8_t m = 0; m < M_COUNT; m++) {
        if (!strcmp(name, MODE_NAMES[m])) return setMode(p, (Mode)m);
      }
    }
    sendError(F("modo desconocido"));
  } else if (!strcmp(cmd, "write")) {
    float value;
    if (pins[p].mode != M_OUT || !number(line, "value", value)) return sendError(F("el pin debe estar en modo output"));
    digitalWrite(p, value != 0 ? HIGH : LOW);
    pins[p].value = digitalRead(p);
    sendPin(p);
  } else if (!strcmp(cmd, "pwm")) {
    float freq, duty;
    if (pins[p].mode != M_PWM || !number(line, "freq", freq) || !number(line, "duty", duty)) {
      return sendError(F("el pin debe estar en modo pwm"));
    }
    if (freq < 1 || freq > PWM_MAX_HZ || duty < 0 || duty > 100) {
      return sendError(F("pwm fuera de rango: 1-40000 Hz, 0-100 %"));
    }
    applyPwm(p, (long)freq, duty);
    sendPin(p);
  } else if (!strcmp(cmd, "capture")) {
    if (p >= 20 || pins[p].mode == M_OFF || pins[p].mode == M_ADC) return sendError(F("este pin no se puede capturar"));
    capture(p);
  } else {
    sendError(F("comando desconocido"));
  }
}

void readCommands() {
  static char line[80];
  static uint8_t len = 0;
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
    } else if (len + 1 < (int)sizeof(line)) {
      line[len++] = c;
    } else {
      overflow = true;
    }
  }
}

void pollPins() {
  static unsigned long lastAdc = 0;
  bool adcDue = millis() - lastAdc >= 50;
  if (adcDue) lastAdc = millis();

  for (uint8_t p = 2; p < PINS; p++) {
    PinState &s = pins[p];
    if (s.mode == M_ADC) {
      if (!adcDue) continue;
      int raw = s.value, mv = s.mv;
      readAdc(p);
      if (abs(s.mv - mv) >= 20) {
        sendPin(p);
      } else {
        s.value = raw;
        s.mv = mv;
      }
    } else if (s.mode != M_OFF && s.mode != M_PWM) {
      int level = digitalRead(p);
      if (level != s.value) {
        s.value = level;
        sendPin(p);
      }
    }
  }
}

void setup() {
#if F_CPU == 8000000L
  // De fabrica el chip divide su reloj entre 8; se quita sin tocar los fusibles.
  clock_prescale_set(clock_div_1);
#endif
  Serial.begin(BAUD);
  Serial.println();
  sendHello();
}

void loop() {
  readCommands();
  pollPins();
  delay(5);
}
