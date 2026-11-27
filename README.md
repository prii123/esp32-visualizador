# Monitor de pines ESP32

- `firmware/`: PlatformIO + ESP-IDF. La libreria reutilizable es `components/pinmon`.
- `app/`: escritorio en Rust (egui) con registro en SQLite.

## Firmware

```powershell
cd firmware
& "$env:USERPROFILE\.platformio\penv\Scripts\pio.exe" run -t upload
```

Cierra cualquier monitor serie antes de abrir la app: el puerto solo admite un programa.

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
