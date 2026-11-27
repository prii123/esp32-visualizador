# Compila la app y deja esp32-monitor.exe en la carpeta del proyecto.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$target = Join-Path $root 'esp32-monitor.exe'

# Windows no permite reemplazar un ejecutable abierto.
if (Get-Process esp32-monitor -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target }) {
    Write-Host 'Cierra la app "Monitor ESP32" y vuelve a ejecutar el script.' -ForegroundColor Yellow
    exit 1
}

$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path $cargo)) {
    Write-Host 'No se encontro cargo: instala Rust.' -ForegroundColor Red
    exit 1
}

# La app lleva dentro los ZIP: se actualizan antes de compilar.
& (Join-Path $root 'generar-librerias.ps1')

Push-Location (Join-Path $root 'app')
try {
    # cargo escribe su progreso en stderr; solo importa el codigo de salida.
    $ErrorActionPreference = 'Continue'
    & $cargo build --release
    $code = $LASTEXITCODE
}
finally {
    Pop-Location
}
if ($code -ne 0) {
    Write-Host 'La compilacion fallo; el ejecutable anterior no se modifico.' -ForegroundColor Red
    exit $code
}

Copy-Item (Join-Path $root 'app\target\release\esp32-monitor.exe') $target -Force
Write-Host "Listo: $target" -ForegroundColor Green
