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
y pestana Pruebas (secuencias guardadas en SQLite). Pendiente: modo de observacion para proyectos
propios.
