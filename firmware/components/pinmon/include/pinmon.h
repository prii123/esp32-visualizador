#pragma once
#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"

// Modo pruebas: la app controla los pines.
// Modo observador: la app solo mira lo que hace tu programa.
//
//     pinmon_start_observer();
//     pinmon_watch(23, "bomba");     // pin a observar, con nombre
//     pinmon_step("leyendo");        // por donde va tu programa
//     pinmon_report_mv(34, mv);      // un voltaje que TU hayas leido
//
// El monitor usa UART0 (el puerto USB de la DevKit), 115200 baudios.
// Protocolo: un objeto JSON por linea.
//
//   PC -> ESP32  {"cmd":"hello"}
//                {"cmd":"mode","pin":23,"mode":"output"}
//                    modos: off, input, input_pullup, input_pulldown, output, adc, pwm
//                {"cmd":"write","pin":23,"value":1}
//                {"cmd":"pwm","pin":2,"freq":1000,"duty":50.0}
//                {"cmd":"state"}
//                {"cmd":"capture","pin":2}
//                    mide flancos hasta 3 s; el pin debe estar en entrada, salida o pwm
//
//   ESP32 -> PC  {"evt":"hello","fw":"pinmon","ver":4,"mode":"test"}
//                {"evt":"pin","pin":23,"mode":"output","value":1,"t":15320}
//                    en adc agrega "mv"; en pwm agrega "freq" y "duty"
//                {"evt":"capture","pin":2,"res":80000000,"levels":"1010","edges":[0,20000,...]}
//                {"evt":"error","msg":"..."}
//   solo observador:
//                {"evt":"watch","pin":23,"name":"bomba"}
//                {"evt":"step","name":"leyendo","us":1532000}
//                {"evt":"sys","uptime":..,"heap":..,"min_heap":..,"reset":"..","tasks":[..]}
esp_err_t pinmon_start(void);
esp_err_t pinmon_start_observer(void);

// Estas tres no hacen nada si no se arranco en modo observador.
void pinmon_watch(int pin, const char *name);
void pinmon_report_mv(int pin, int mv);
void pinmon_step(const char *name);

// ESP-NOW: llamalas desde TUS callbacks; solo cuentan, no envian nada ahi.
void pinmon_espnow_sent(const uint8_t *mac, bool ok);
void pinmon_espnow_received(const uint8_t *mac, int len);
