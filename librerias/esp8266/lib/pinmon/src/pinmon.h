// Modo observador para ESP8266 (Arduino): la app solo mira lo que hace tu programa.
//
// Usa Serial a 115200 en ambos sentidos: no la leas ni cambies su velocidad.
// Los pines se revisan solos entre vueltas de loop() y durante delay() o yield().
// Un bucle que nunca ceda el control no se vera.
#pragma once
#include <Arduino.h>

// Llamala una vez en setup().
void pinmon_start_observer();

// Numeros GPIO (o las constantes D1, D2...). A0 es 17.
void pinmon_watch(int pin, const char *name);

// Por donde va tu programa; la app mide cuanto dura cada paso.
void pinmon_step(const char *name);

// Un voltaje que TU hayas leido (observa antes el pin).
void pinmon_report_mv(int pin, int mv);

// El ESP8266 no permite consultar el PWM: avisa lo que configures con analogWrite.
// duty va de 0 a 100.
void pinmon_report_pwm(int pin, int freq, float duty);

// ESP-NOW: llamalas desde TUS callbacks; solo cuentan, no envian nada ahi.
void pinmon_espnow_sent(const uint8_t *mac, bool ok);
void pinmon_espnow_received(const uint8_t *mac, int len);

// ---- Control desde la app ----
// Declara un mando entre min y max (enteros). min es su posicion segura.
void pinmon_control(const char *name, int min, int max);
// True solo mientras la app tiene el control activado y sigue respondiendo.
bool pinmon_remote();
// Valor pedido por la app; min si no hay control remoto.
int pinmon_control_value(const char *name);
// Un dato propio (rpm, temperatura...) para verlo en vivo.
void pinmon_value(const char *name, float value);
