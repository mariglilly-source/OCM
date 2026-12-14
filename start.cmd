@echo off
cd /d "%~dp0"
if /i "%~1"=="login" (
  "%~dp0ocm-cli.exe" login
) else if /i "%~1"=="terminal" (
  "%~dp0ocm-cli.exe" terminal "%~2"
) else (
  start "" "%~dp0OCM.exe"
)
if errorlevel 1 pause
