@echo off
rem ===========================================================================
rem  xandVault - single-file launcher for the XandVault node (xandvault-node)
rem  Lives in the XandVault repo root; run "xandVault install" once to expose
rem  it as the "xandVault" command in any terminal.
rem
rem  Usage:  xandVault [command] [extra args are passed to xandvault-node]
rem ===========================================================================
setlocal EnableExtensions EnableDelayedExpansion

set "VAULT_HOME=%~dp0"
if "%VAULT_HOME:~-1%"=="\" set "VAULT_HOME=%VAULT_HOME:~0,-1%"
set "CONFIG=%APPDATA%\XandVault\config.json"
if defined XANDVAULT_CONFIG set "CONFIG=%XANDVAULT_CONFIG%"
set "BUNDLE=%VAULT_HOME%\dist\windows-x64"
set "PORT=8787"

rem --- split "action" from the rest of the arguments -------------------------
set "ACTION=%~1"
set "REST="
if not "%ACTION%"=="" for /f "tokens=1,*" %%a in ("%*") do set "REST=%%b"
if not defined ACTION set "ACTION=run"

rem anything unrecognised is treated as a flag for the node itself
echo(%ACTION%| findstr /i /x /c:"run" /c:"start" /c:"stop" /c:"restart" /c:"status" /c:"open" /c:"token" /c:"config" /c:"build" /c:"install" /c:"uninstall" /c:"where" /c:"help" /c:"-h" /c:"--help" /c:"/?" >nul
if errorlevel 1 (
    set "REST=%*"
    set "ACTION=run"
)

if /i "%ACTION%"=="-h"     set "ACTION=help"
if /i "%ACTION%"=="--help" set "ACTION=help"
if /i "%ACTION%"=="/?"     set "ACTION=help"

if /i "%ACTION%"=="help"      goto :help
if /i "%ACTION%"=="install"   goto :install
if /i "%ACTION%"=="uninstall" goto :uninstall
if /i "%ACTION%"=="build"     goto :build

rem --- locate the node binary ------------------------------------------------
call :find_exe
if not defined EXE (
    echo [xandVault] Could not find xandvault-node.exe. Looked in:
    echo               %%XANDVAULT_EXE%%
    echo               %VAULT_HOME%\target\release\xandvault-node.exe
    echo               %VAULT_HOME%\dist\xandstation-node-2.0.1\xandvault-node.exe
    echo               %BUNDLE%\xandvault-node.exe
    echo             Run "xandVault build" to compile it.
    exit /b 1
)

rem bundled rclone.exe as a fallback if rclone is not already on PATH
if exist "%BUNDLE%\rclone.exe" set "PATH=%PATH%;%BUNDLE%"

if /i "%ACTION%"=="where"   goto :where
if /i "%ACTION%"=="status"  goto :status
if /i "%ACTION%"=="open"    goto :open
if /i "%ACTION%"=="token"   goto :token
if /i "%ACTION%"=="config"  goto :showconfig
if /i "%ACTION%"=="stop"    goto :stop
if /i "%ACTION%"=="start"   goto :startbg
if /i "%ACTION%"=="restart" goto :restart
goto :run

rem ===========================================================================
:find_exe
set "EXE="
if defined XANDVAULT_EXE if exist "%XANDVAULT_EXE%" set "EXE=%XANDVAULT_EXE%"
if not defined EXE if exist "%VAULT_HOME%\target\release\xandvault-node.exe" set "EXE=%VAULT_HOME%\target\release\xandvault-node.exe"
if not defined EXE if exist "%VAULT_HOME%\dist\xandstation-node-2.0.1\xandvault-node.exe" set "EXE=%VAULT_HOME%\dist\xandstation-node-2.0.1\xandvault-node.exe"
if not defined EXE if exist "%BUNDLE%\xandvault-node.exe" set "EXE=%BUNDLE%\xandvault-node.exe"
if defined EXE for %%d in ("!EXE!") do set "EXEDIR=%%~dpd"
goto :eof

:read_port
if not exist "%CONFIG%" goto :eof
for /f "usebackq delims=" %%p in (`powershell -NoProfile -ExecutionPolicy Bypass -Command "try{$b=(ConvertFrom-Json (Get-Content -Raw '%CONFIG%')).bind_addr; ($b -split ':')[-1]}catch{'8787'}"`) do set "PORT=%%p"
goto :eof

rem ===========================================================================
:run
call :read_port
echo [xandVault] %EXE%
echo [xandVault] dashboard: http://localhost:%PORT%   (Ctrl+C to stop)
pushd "%EXEDIR%"
"%EXE%" %REST%
set "RC=%ERRORLEVEL%"
popd
exit /b %RC%

:startbg
tasklist /fi "imagename eq xandvault-node.exe" 2>nul | find /i "xandvault-node.exe" >nul
if not errorlevel 1 (
    echo [xandVault] already running.
    goto :status
)
start "XandVault node" /min /d "%EXEDIR%" "%EXE%" %REST%
call :read_port
echo [xandVault] started in a background window - http://localhost:%PORT%
exit /b 0

:stop
tasklist /fi "imagename eq xandvault-node.exe" 2>nul | find /i "xandvault-node.exe" >nul
if errorlevel 1 (
    echo [xandVault] not running.
    exit /b 0
)
taskkill /im xandvault-node.exe /f >nul 2>&1
echo [xandVault] stopped.
exit /b 0

:restart
call :stop
start "XandVault node" /min /d "%EXEDIR%" "%EXE%" %REST%
echo [xandVault] restarted in a background window.
exit /b 0

:status
call :read_port
echo [xandVault] binary : %EXE%
echo [xandVault] config : %CONFIG%
tasklist /fi "imagename eq xandvault-node.exe" 2>nul | find /i "xandvault-node.exe" >nul
if errorlevel 1 (echo [xandVault] process: NOT running) else (echo [xandVault] process: running)
set "HEALTH="
where curl >nul 2>&1
if not errorlevel 1 (
    for /f "usebackq delims=" %%h in (`curl -s -m 3 http://localhost:%PORT%/api/health`) do set "HEALTH=%%h"
    if defined HEALTH (echo [xandVault] health : !HEALTH!) else (echo [xandVault] health : no response on port %PORT%)
)
exit /b 0

:open
call :read_port
start "" "http://localhost:%PORT%"
exit /b 0

:token
if not exist "%CONFIG%" (
    echo [xandVault] no config yet - start the node once to generate %CONFIG%
    exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -Command "(ConvertFrom-Json (Get-Content -Raw '%CONFIG%')).api_token"
exit /b 0

:showconfig
if not exist "%CONFIG%" (
    echo [xandVault] no config yet - start the node once to generate %CONFIG%
    exit /b 1
)
start "" notepad "%CONFIG%"
exit /b 0

:where
echo %EXE%
exit /b 0

rem ===========================================================================
:build
echo [xandVault] building dashboard...
pushd "%VAULT_HOME%\crates\node\web" || exit /b 1
if not exist "node_modules" call npm install || (popd & exit /b 1)
call npm run build || (popd & exit /b 1)
popd
echo [xandVault] building node (cargo release)...
pushd "%VAULT_HOME%" || exit /b 1
cargo build --release -p xandvault-node
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" exit /b %RC%
echo [xandVault] done - %VAULT_HOME%\target\release\xandvault-node.exe
exit /b 0

rem ===========================================================================
:install
powershell -NoProfile -ExecutionPolicy Bypass -Command "$d='%VAULT_HOME%'; $p=[Environment]::GetEnvironmentVariable('Path','User'); if (($p -split ';') -contains $d) { 'already on PATH' } else { [Environment]::SetEnvironmentVariable('Path', ($p.TrimEnd(';') + ';' + $d), 'User'); 'added to user PATH' }"
echo [xandVault] open a NEW terminal, then just type:  xandVault
exit /b 0

:uninstall
powershell -NoProfile -ExecutionPolicy Bypass -Command "$d='%VAULT_HOME%'; $p=[Environment]::GetEnvironmentVariable('Path','User'); $n=((($p -split ';') -ne '') -ne $d) -join ';'; [Environment]::SetEnvironmentVariable('Path', $n, 'User'); 'removed from user PATH'"
exit /b 0

rem ===========================================================================
:help
echo.
echo   xandVault - XandVault node launcher
echo.
echo   xandVault                run the node in this window (Ctrl+C to stop)
echo   xandVault start          run it in a background (minimized) window
echo   xandVault stop           kill the running node
echo   xandVault restart        stop + start in background
echo   xandVault status         binary, config, process and /api/health check
echo   xandVault open           open the dashboard in your browser
echo   xandVault token          print the api_token peers need for pairing
echo   xandVault config         open config.json in Notepad
echo   xandVault build          npm build the dashboard + cargo build --release
echo   xandVault where          print the resolved xandvault-node.exe path
echo   xandVault install        add this folder to your user PATH
echo   xandVault uninstall      remove it from your user PATH
echo.
echo   Any unrecognised argument is forwarded straight to xandvault-node.exe.
echo   Env overrides: XANDVAULT_EXE (binary), XANDVAULT_CONFIG (config.json).
echo.
exit /b 0
