@echo off
rem Build the wallet yourself on Windows, from CMD or PowerShell:  build.cmd --test
rem
rem This loads Visual Studio's C++ compiler (MSVC) for you, then runs build.sh in Git Bash, so both ways build the
rem same thing with the same checks. Every option of build.sh works here too: build.cmd --help lists them.
rem You need Visual Studio 2019 or 2022 Build Tools ("Desktop development with C++"), CMake, Git for Windows and Rust:
rem docs\BUILDING.md says how. What you get is a self-built, UNSIGNED copy in outputs\windows-x86_64\: it never
rem updates itself and it is not an official release.
rem
rem Based on SidGrip's community build scripts (PR #75).
setlocal

rem Git for Windows' bash, never WSL's (C:\Windows\System32\bash.exe builds for Linux, in another system)
set "GITBASH="
for %%G in (git.exe) do if not "%%~$PATH:G"=="" if exist "%%~dp$PATH:G..\bin\bash.exe" set "GITBASH=%%~dp$PATH:G..\bin\bash.exe"
if not defined GITBASH if exist "%ProgramFiles%\Git\bin\bash.exe" set "GITBASH=%ProgramFiles%\Git\bin\bash.exe"
if not defined GITBASH (
  echo [stop] Git for Windows is missing: winget install Git.Git, then open a new window. See docs\BUILDING.md.
  exit /b 1
)

rem MSVC: use the 64-bit one this window already has (x64 Native Tools prompt), or find Visual Studio and load
rem its 64-bit compiler (a plain Developer prompt is 32-bit, which RandomX must not be built with). Loading it
rem also puts Visual Studio's own Ninja on PATH, and with MSVC and Ninja build.sh keeps RandomX's paths short
rem (Windows' 260-character limit; SidGrip's fix).
where cl.exe >nul 2>&1 && if /i "%VSCMD_ARG_TGT_ARCH%"=="x64" goto have_msvc
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" goto no_msvc
set "VSDIR="
for /f "usebackq tokens=*" %%i in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSDIR=%%i"
if not defined VSDIR goto no_msvc
if not exist "%VSDIR%\VC\Auxiliary\Build\vcvars64.bat" goto no_msvc
echo [info] loading MSVC from %VSDIR%
call "%VSDIR%\VC\Auxiliary\Build\vcvars64.bat" >nul || goto no_msvc
where cl.exe >nul 2>&1 || goto no_msvc

:have_msvc
rem forward slashes, so build.sh finds its own folder
set "SCRIPT=%~dp0build.sh"
set "SCRIPT=%SCRIPT:\=/%"
"%GITBASH%" "%SCRIPT%" %*
exit /b %ERRORLEVEL%

:no_msvc
echo [stop] The 64-bit MSVC C++ compiler was not found. Install Visual Studio 2022 Build Tools with the
echo        "Desktop development with C++" workload (winget install Microsoft.VisualStudio.2022.BuildTools),
echo        then run this again. See docs\BUILDING.md.
exit /b 1
