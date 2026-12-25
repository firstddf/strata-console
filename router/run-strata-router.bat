@echo off
rem Strata lazy router service (SYSTEM, AtStartup). Pure ASCII on purpose.
rem Portable template: ROOT is this script's own folder (auto-located via %~dp0).
rem Edit STRATA_DIR and STRATA_USER below to match your machine, then register
rem the scheduled task with install-strata-router.ps1 (admin).
setlocal
set "ROOT=%~dp0"
set "STRATA_DIR=C:\Strata"
set "STRATA_USER=C:\Users\YOURNAME"
set "LOG=%ROOT%logs\strata-router-service.log"
if not exist "%ROOT%logs" mkdir "%ROOT%logs"
if exist "%LOG%" move /Y "%LOG%" "%LOG%.prev" >nul 2>&1
echo ==== start %DATE% %TIME% ==== > "%LOG%"
set "PYTHONUTF8=1"
set "PYTHONIOENCODING=utf-8"
rem Under SYSTEM the per-user Strata engine lives in the Strata user's LocalAppData, not SYSTEM's.
rem Point the component resolver (and the usual home lookups) at that profile.
set "LOCALAPPDATA=%STRATA_USER%\AppData\Local"
set "USERPROFILE=%STRATA_USER%"
set "APPDATA=%STRATA_USER%\AppData\Roaming"
set "HOME=%STRATA_USER%"
rem Keep DSH's strata context window in step with this config's --max-context.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%ROOT%sync-dsh-context.ps1" >> "%LOG%" 2>&1
"%STRATA_DIR%\control\python\python.exe" -u "%STRATA_DIR%\control\serve\server.py" --engine strata --config "%ROOT%strata-router.json" --host 0.0.0.0 --port 9931 >> "%LOG%" 2>&1
set RC=%ERRORLEVEL%
echo ==== stop %DATE% %TIME% exit=%RC% ==== >> "%LOG%"
exit /b %RC%