# Empaqueta las librerias en librerias\zip. La app incluye estos ZIP al compilarse.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$out = Join-Path $root 'librerias\zip'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
New-Item -ItemType Directory -Force $out | Out-Null

# $entries: ruta dentro del ZIP (con /) = archivo de origen relativo al proyecto.
function New-LibraryZip($name, $entries) {
    $path = Join-Path $out $name
    if (Test-Path $path) { Remove-Item $path }
    $zip = [IO.Compression.ZipFile]::Open($path, 'Create')
    try {
        foreach ($entry in $entries.Keys) {
            $source = Join-Path $root $entries[$entry]
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, $entry)
        }
    }
    finally { $zip.Dispose() }
    Write-Host "Creado: $path"
}

$esp32 = [ordered]@{
    'LEEME-pinmon.txt'                = 'librerias\LEEME-esp32.txt'
    'pinmon-ejemplo/main.c'           = 'ejemplos\observador\src\main.c'
    'pinmon-ejemplo/sdkconfig.defaults' = 'ejemplos\observador\sdkconfig.defaults'
}
foreach ($file in 'CMakeLists.txt', 'include/pinmon.h', 'pinmon.c', 'observer.c', 'capture.c', 'pinmon_internal.h') {
    $esp32["components/pinmon/$file"] = "firmware\components\pinmon\$($file.Replace('/', '\'))"
}
New-LibraryZip 'pinmon-esp32.zip' $esp32

$esp8266 = [ordered]@{ 'LEEME-pinmon.txt' = 'librerias\esp8266\LEEME-pinmon.txt' }
foreach ($file in 'library.json', 'src/pinmon.h', 'src/pinmon.cpp', 'examples/basico/main.cpp') {
    $esp8266["lib/pinmon/$file"] = "librerias\esp8266\lib\pinmon\$($file.Replace('/', '\'))"
}
New-LibraryZip 'pinmon-esp8266.zip' $esp8266
