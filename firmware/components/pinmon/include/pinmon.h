#pragma once
#include "esp_err.h"

// Arranca el monitor en UART0 (el puerto USB de la DevKit), 115200 baudios.
// Protocolo: un objeto JSON por linea.
//
//   PC -> ESP32  {"cmd":"hello"}
//                {"cmd":"mode","pin":23,"mode":"output"}
//                    modos: off, input, input_pullup, input_pulldown, output, adc, pwm
//                {"cmd":"write","pin":23,"value":1}
//                {"cmd":"pwm","pin":2,"freq":1000,"duty":50.0}
//                {"cmd":"state"}
//
//   ESP32 -> PC  {"evt":"hello","fw":"pinmon","ver":2}
//                {"evt":"pin","pin":23,"mode":"output","value":1,"t":15320}
//                    en adc agrega "mv"; en pwm agrega "freq" y "duty"
//                {"evt":"error","msg":"..."}
esp_err_t pinmon_start(void);
