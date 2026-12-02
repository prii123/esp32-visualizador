# Monitor de pines ESP32 / ESP8266 / ATmega328P

- `firmware/`: PlatformIO + ESP-IDF. La libreria reutilizable es `components/pinmon`.
- `app/`: escritorio en Rust (egui) con registro en SQLite.

## Firmware

```powershell
cd firmware
& "$env:USERPROFILE\.platformio\penv\Scripts\pio.exe" run -t upload
```

Cierra cualquier monitor serie antes de abrir la app: el puerto solo admite un programa.

## NodeMCU V3 (ESP8266)

Firmware de pruebas en Arduino, en `firmware-esp8266/`:

```powershell
cd firmware-esp8266
& "$env:USERPROFILE\.platformio\penv\Scripts\pio.exe" run -t upload
```

La app detecta la placa al conectar. Diferencias: una sola entrada analogica (A0), PWM por
software hasta 10 kHz, captura de flancos menos precisa y sin modo observador por ahora.

## Arduino Nano y ATmega328P

Sketch: `arduino/pinmon_avr/pinmon_avr.ino` (Arduino IDE, sin librerias).

**Nano:** placa "Arduino Nano" y Subir. En clones antiguos: Procesador > ATmega328P (Old Bootloader).

**Chip suelto sin cristal (8 MHz internos):**

1. Placa "Arduino Pro or Pro Mini", procesador "ATmega328P (3.3V, 8 MHz)". Solo define el reloj
   del codigo; se puede alimentar a 5 V.
2. Programalo por ISP: Programador "Arduino as ISP" y Programa > Subir usando programador.
3. En la app elige "ATmega328P (chip)" **antes** de conectar (usa 38400 baudios).

No hace falta cambiar fusibles si vienen de fabrica. Un chip sacado de un Arduino espera un cristal
y sin el no arranca ni se deja programar.

La app asume 5 V de alimentacion. PWM ajustable solo en D9 y D10. Sin modo observador. No conectes
sus salidas directamente a una placa de 3.3 V.

## Librerias para tus proyectos

En la app, pestana **Libreria**: guarda el ZIP de la placa elegida (ESP32 con ESP-IDF o ESP8266
con Arduino). Tambien estan en `librerias/zip/`. Tras cambiar una libreria ejecuta
`generar-librerias.ps1` (lo hace tambien `generar-exe.bat`).

### ESP-NOW

En modo observador, el dibujo de las ESP muestra indicadores TX (naranja; rojo si falla) y RX
(verde). Tu programa los alimenta con `pinmon_espnow_sent` y `pinmon_espnow_received` desde sus
propios callbacks.

## Borrar una placa

**Borrar placa...** (barra superior, solo ESP32 y ESP8266, desconectado) elimina toda la memoria
flash con el `esptool` de PlatformIO. Primero muestra la MAC y pide confirmacion. Despues hay que
cargar un programa otra vez.

## Control desde la app

Si tu programa declara mandos con `pinmon_control` (por ahora solo la libreria de ESP8266), la
pestana **Control** los muestra. Apagado por defecto; PARAR con el boton, Espacio o Esc. Si la app
calla 500 ms, la placa deja el control y los mandos vuelven a su minimo.

## App (requiere Rust)

```powershell
cd app
cargo run
```

La base de datos `esp32-monitor.db` se crea en la carpeta desde la que se ejecuta.

## Estado

Version 4: digital, ADC, PWM (hasta 4 pines), deteccion de puertos, linea de tiempo (en vivo,
sesiones guardadas y CSV en `exports/`), pestana Onda (mide flancos reales con zoom y cursores)
y pestana Pruebas (secuencias guardadas en SQLite). Version 5: modo observador para tus proyectos.

## Observar tu propio programa

1. Copia `firmware/components/pinmon` a la carpeta `components/` de tu proyecto ESP-IDF.
2. Si tu `src/CMakeLists.txt` declara `REQUIRES`, agrega `pinmon`.
3. En tu codigo:

```c
#include "pinmon.h"

pinmon_start_observer();
pinmon_watch(23, "bomba");     // pin a observar
pinmon_step("leyendo");        // por donde va el programa
pinmon_report_mv(34, mv);      // voltaje que tu hayas leido (observa antes el pin)
```

4. Para ver las tareas agrega a `sdkconfig.defaults` las lineas de
   `ejemplos/observador/sdkconfig.defaults` y borra el `sdkconfig` generado.

La libreria usa UART0 y no cambia direccion, pulls ni salidas de tus pines; solo activa su
lectura. Ejemplo completo en `ejemplos/observador`.

## Ejecutable

`esp32-monitor.exe`, en la raiz, se abre con doble clic y guarda sus datos a su lado. Tras cambiar
el codigo, cierra la app y vuelve a generarlo con doble clic en `generar-exe.bat`.
"# esp32-visualizador" 
