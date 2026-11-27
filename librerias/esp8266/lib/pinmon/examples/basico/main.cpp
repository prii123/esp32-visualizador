// Ejemplo: LED de la placa (D4), una salida (D1), PWM (D5) y A0.
#include <Arduino.h>
#include "pinmon.h"

void setup() {
  pinMode(D4, OUTPUT);
  pinMode(D1, OUTPUT);
  pinMode(D5, OUTPUT);
  analogWriteRange(100);
  analogWriteFreq(1000);

  pinmon_start_observer();
  pinmon_watch(D4, "led");
  pinmon_watch(D1, "bomba");
  pinmon_watch(D5, "motor");
  pinmon_watch(A0, "sensor");
}

void loop() {
  static int porcentaje = 0;

  pinmon_step("encender");
  digitalWrite(D4, LOW);  // el LED enciende con LOW
  digitalWrite(D1, HIGH);
  delay(300);

  pinmon_step("leer sensor");
  pinmon_report_mv(A0, analogRead(A0) * 3300L / 1023);
  delay(100);

  pinmon_step("apagar");
  digitalWrite(D4, HIGH);
  digitalWrite(D1, LOW);
  delay(300);

  pinmon_step("ajustar motor");
  porcentaje = (porcentaje + 10) % 100;
  analogWrite(D5, porcentaje);
  pinmon_report_pwm(D5, 1000, porcentaje);
  delay(200);
}
