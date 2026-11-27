@echo off
rem Doble clic para generar el ejecutable.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0generar-exe.ps1"
pause
