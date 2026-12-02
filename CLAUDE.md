# Monitor de pines (ESP32 / ESP8266 / ATmega328P)

App de escritorio en Rust (egui + SQLite) que muestra y controla pines por USB serie. El usuario
habla espanol: responder, comentar y escribir la interfaz en espanol (el codigo evita tildes).

## Mapa

| Ruta | Que es |
|---|---|
| `app/src/main.rs` | Estado `App`, recepcion de eventos, barra superior, pestanas, panel de control |
| `app/src/board.rs` | Placas: pines, etiquetas, capacidades, voltajes, baudios. Placa actual global |
| `app/src/board_view.rs` | Dibujo de la placa (egui Painter), LED integrado, luces ESP-NOW |
| `app/src/link.rs` | Hilo del puerto serie y enum `Event` (protocolo) |
| `app/src/db.rs` | SQLite: `sessions`, `events`, `sequences`, `runs` |
| `app/src/{history,timeline}.rs` | Historial (logica) y pestana Linea de tiempo, CSV |
| `app/src/{capture,scope}.rs` | Analisis de flancos y pestana Onda |
| `app/src/{sequence,tests_tab}.rs` | Motor de pruebas y pestana Pruebas |
| `app/src/control.rs` | Pestana Control: mandos declarados por el programa, senal de vida, PARAR |
| `app/src/erase.rs` | Boton Borrar placa: `esptool erase_flash` (ESP), con confirmacion |
| `app/src/{program,espnow,library}.rs` | Pasos/tareas, actividad ESP-NOW, pestana Libreria |
| `firmware/` | ESP32, ESP-IDF 5.4. `components/pinmon`: `pinmon.c` (pruebas), `observer.c`, `capture.c` |
| `firmware-esp8266/` | NodeMCU V3, Arduino, solo firmware de pruebas |
| `arduino/pinmon_avr/` | Nano y ATmega328P, se usa con Arduino IDE |
| `librerias/` | Libreria observador ESP8266, instrucciones y ZIP generados |
| `ejemplos/observador/` | Programa ESP32 de ejemplo observado |

Las pestanas "logica" (`history`, `capture`, `sequence`, `program`, `espnow`) no dependen de la
interfaz y tienen pruebas; mantenerlo asi.

## Comandos (PowerShell, desde la raiz)

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --manifest-path app\Cargo.toml
.\generar-exe.bat          # regenera ZIP y esp32-monitor.exe (cerrar la app antes)
& "$env:USERPROFILE\.platformio\penv\Scripts\pio.exe" run -d firmware            # -t upload --upload-port COMx
& "$env:USERPROFILE\.platformio\penv\Scripts\pio.exe" run -d firmware-esp8266
& "$env:LOCALAPPDATA\Programs\Arduino IDE\resources\app\lib\backend\resources\arduino-cli.exe" compile --fqbn arduino:avr:nano arduino\pinmon_avr
```

`cargo`, `pio` y `winget` no estan en el PATH.

## Protocolo (un JSON por linea)

115200 baudios; el chip ATmega328P a 8 MHz usa 38400.

- PC a placa: `hello`, `state`, `mode{pin,mode}`, `write{pin,value}`, `pwm{pin,freq,duty}`,
  `capture{pin}` (campo `cmd`).
- Placa a PC (campo `evt`): `hello{ver,mode,board}`, `pin{pin,mode,value,mv,freq,duty,t}`,
  `capture{pin,res,levels,edges}`, `error{msg}`; observador: `watch`, `step`, `sys`, `espnow`.
- `mode` es `test` u `observer`. En observador no se controlan pines.
- Control opcional (solo libreria ESP8266): PC `remote{on}`, `set{name,value}`, `alive`, `stop`;
  placa `control{name,min,max,value}`, `remote{on}`, `value{name,value}`. Sin `alive` 500 ms la
  placa vuelve a la posicion segura (min).
- `ver` actual 4 (`FIRMWARE_VERSION` en `main.rs`). Los mensajes `sys` no se guardan en SQLite.
- Numeros de pin: GPIO en las ESP (A0 del ESP8266 = 17); en AVR A0..A7 = 14..21.

Al cambiar el protocolo hay que revisar los tres firmwares, las dos librerias y `link.rs`.

## Cosas que ya costaron tiempo

- Tras cambiar `REQUIRES` en un componente ESP-IDF, borrar `.pio/build`.
- Un proyecto PlatformIO con componentes externos necesita `list(APPEND EXTRA_COMPONENT_DIRS ...)`,
  no `set`.
- El formato de numeros en PowerShell usa coma decimal: usar cultura invariante en JSON.
- En Arduino, `PIN_A0` y nombres parecidos son macros del nucleo.
- El puerto serie lo usa un solo programa: desconectar la app antes de cargar firmware.
- La app busca `esp32-monitor.db` en la carpeta actual; la del `.exe` esta en la raiz.
- Los ZIP van dentro del `.exe` (`include_bytes!`): regenerarlos al tocar una libreria.

## Hardware y estado

- Probado en placa: ESP32 DevKit (pruebas y observador), NodeMCU V3 (pruebas), libreria ESP8266
  con control desde la PC y ESP-NOW real entre dos NodeMCU.
- Sin probar en hardware: el borrado de placa (`erase.rs`), Nano, ATmega328P (usuario lo usa sin
  cristal, 8 MHz, por ISP).
- Proyecto real del usuario (carrito, motor brushless):
  `OneDrive/Documentos/proyectos/CARRITO ELECTRICO/embebidos-esp8266` (sin Git; copias
  `main.cpp.original` / `.antes-*`). Receptor MAC 40:91:51:4C:15:DE, transmisor F8:B3:B7:85:FE:EC.
  Comprobar la MAC antes de cargar. Lleva copia de la libreria en `lib/pinmon`.
- Ideas no hechas: ATtiny85, mini osciloscopio, historial de pruebas/capturas en la app.

## Forma de trabajar

- Preguntar antes de cargar firmware en una placa, descargar o instalar algo.
- Git solo local; hacer commit cuando el usuario lo pida.
- Para revisar el dibujo, capturar solo la ventana de la app (`ViewportCommand::Screenshot`)
  con un codigo temporal que luego se quita.

## Grafo del codigo (graphify)

Para ubicar algo antes de leer archivos enteros:

```powershell
graphify query "como se procesa el evento pin"
graphify explain "Runner"
graphify update .          # tras cambiar codigo (local, sin modelos de IA)
```

La salida esta en `graphify-out/` (fuera de Git; `graph.html` se abre en el navegador). No incluye
`arduino/pinmon_avr/pinmon_avr.ino`: leerlo directamente.
