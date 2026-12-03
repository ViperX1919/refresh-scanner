@echo off
rem Opens Refresh. Your saved lists stay in the data folder next to this file.
rem To run as administrator (needed if the game does), right-click this file and choose Run as administrator.
cd /d "%~dp0"
if not exist "target\release\refresh.exe" (
  echo target\release\refresh.exe was not found. Build it first with: npm run tauri build
  pause
  exit /b 1
)
start "" "target\release\refresh.exe"
