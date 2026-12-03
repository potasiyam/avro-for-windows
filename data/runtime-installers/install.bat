@echo off
rem Avro Keyboard 0.0.1-alpha.1 setup - run this file AS ADMINISTRATOR.
rem Installs the Windows App SDK runtime, then the app MSI (all silent). The
rem settings app is NativeAOT - no .NET runtime is needed.

net session >nul 2>&1
if %errorlevel% neq 0 (
  echo Please re-open this file using "Run as administrator".
  pause
  exit /b 1
)

echo [1/2] Windows App SDK runtime...
windowsappruntimeinstall-x64.exe /quiet /norestart

echo [2/2] Avro Keyboard 0.0.1-alpha.1...
msiexec /i AvroKeyboard-0.0.1-alpha.1.msi /qn /norestart
if errorlevel 1 (
  echo   MSI install FAILED - see the README.
) else (
  echo   Avro Keyboard installed. Launch it from the Start menu.
)
echo.
echo Settings UI: Program Files\Avro Keyboard\config\AvroKeyboardConfig.exe
echo (A Start-menu shortcut for the settings app ships in the next alpha.)
pause
