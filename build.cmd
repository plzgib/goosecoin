@echo off
rem Native Windows build wrapper for Goosecoin (CMD / PowerShell — no Git Bash needed).
rem Builds single standalone .exe binaries (zero companion DLLs) via MSVC + static CRT,
rem or builds inside Docker Desktop when --docker is passed.

setlocal DisableDelayedExpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
set "NODE_DIR=%ROOT%\node"
set "OUT_DIR=%ROOT%\outputs\Windows-x86_64"
set "REL_DIR=%ROOT%\outputs\release"

rem Self-built binaries always ship with auto-updates disabled.
set "GOOSE_UPDATES="

set "TARGET_MODE=both"
set "USE_DOCKER=0"
set "BUILD_DOCKER=0"
set "DOCKER_LINUX=0"
set "LINUX_VARIANT=ubuntu22"
set "CHECK_ONLY=0"
set "RUN_TEST=0"
set "DO_CLEAN=0"
set "DO_STRIP=0"
set "DO_RELEASE=0"
set "JOBS="

:parse_args
if "%~1"=="" goto done_args
if /i "%~1"=="-h" goto show_help
if /i "%~1"=="--help" goto show_help
if /i "%~1"=="--both" (set "TARGET_MODE=both" & shift & goto parse_args)
if /i "%~1"=="--all-bins" (set "TARGET_MODE=both" & shift & goto parse_args)
if /i "%~1"=="--daemon" (set "TARGET_MODE=daemon" & shift & goto parse_args)
if /i "%~1"=="--node" (set "TARGET_MODE=daemon" & shift & goto parse_args)
if /i "%~1"=="--cli" (set "TARGET_MODE=daemon" & shift & goto parse_args)
if /i "%~1"=="--wallet" (set "TARGET_MODE=wallet" & shift & goto parse_args)
if /i "%~1"=="--gui" (set "TARGET_MODE=wallet" & shift & goto parse_args)
if /i "%~1"=="--docker" (set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--build-docker" (set "BUILD_DOCKER=1" & set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--linux" (set "DOCKER_LINUX=1" & set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--ubuntu22" (set "DOCKER_LINUX=1" & set "LINUX_VARIANT=ubuntu22" & set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--ubuntu24" (set "DOCKER_LINUX=1" & set "LINUX_VARIANT=ubuntu24" & set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--ubuntu26" (set "DOCKER_LINUX=1" & set "LINUX_VARIANT=ubuntu26" & set "USE_DOCKER=1" & shift & goto parse_args)
if /i "%~1"=="--windows" (shift & goto parse_args)
if /i "%~1"=="--win" (shift & goto parse_args)
if /i "%~1"=="--native" (set "USE_DOCKER=0" & set "DOCKER_LINUX=0" & shift & goto parse_args)
if /i "%~1"=="--check-only" (set "CHECK_ONLY=1" & shift & goto parse_args)
if /i "%~1"=="--test" (set "RUN_TEST=1" & shift & goto parse_args)
if /i "%~1"=="--clean" (set "DO_CLEAN=1" & shift & goto parse_args)
if /i "%~1"=="--strip" (set "DO_STRIP=1" & shift & goto parse_args)
if /i "%~1"=="--release" (set "DO_RELEASE=1" & shift & goto parse_args)
if /i "%~1"=="--jobs" goto parse_jobs
if /i "%~1"=="-j" goto parse_jobs
echo [err] Unknown option: %~1 (try build.cmd --help)
exit /b 1

:parse_jobs
if "%~2"=="" goto jobs_missing
echo %~2| findstr /r "^[1-9][0-9]*$" >nul || goto jobs_bad
set "JOBS=%~2"
shift
shift
goto parse_args

:jobs_missing
echo [err] %~1 requires a positive integer
exit /b 1

:jobs_bad
echo [err] %~1 must be a positive integer, got: %~2
exit /b 1

:show_help
echo Goosecoin Windows build wrapper (native MSVC by default, Docker Desktop opt-in)
echo.
echo Usage:
echo   build.cmd                   Build goosenode.exe, goosewallet.exe, goosecoin-wallet.exe natively
echo   build.cmd --daemon          Build goosenode.exe + goosewallet.exe only
echo   build.cmd --wallet          Build goosecoin-wallet.exe only
echo   build.cmd --check-only      Verify submodules, vendor pins, and MSVC/CMake/Rust prerequisites
echo   build.cmd --test            Also run post-build sanity checks (--help / --check)
echo   build.cmd --release         Also create release archive + SHA256SUMS.txt in outputs\release\
echo   build.cmd --clean           Clean Cargo build artifacts first
echo   build.cmd --strip           Strip symbols (Linux Docker; Windows MSVC always uses /DEBUG:NONE)
echo   build.cmd --jobs N          Limit parallel Cargo jobs
echo   build.cmd --docker          Build Windows single-file .exe inside Docker Desktop (no VS needed)
echo   build.cmd --linux --docker  Build portable Ubuntu 22.04 Linux binaries inside Docker Desktop
echo   build.cmd --ubuntu24        Build Ubuntu 24.04 Linux binaries inside Docker Desktop
echo   build.cmd --ubuntu26        Build Ubuntu 26.04 Linux binaries inside Docker Desktop
echo   build.cmd --build-docker    Enable Docker mode and rebuild the local Docker image before building
exit /b 0

:done_args

rem Ensure vendored submodules exist.
if not exist "%NODE_DIR%\vendor\randomx\CMakeLists.txt" goto init_submodules
if not exist "%NODE_DIR%\vendor\mldsa-native\mldsa\mldsa_native.c" goto init_submodules
goto verify_pins

:init_submodules
where git >nul 2>&1 || goto no_git_submodules
echo [info] Initializing vendored submodules (randomx, mldsa-native)...
git -C "%ROOT%" submodule update --init --recursive || exit /b 1
goto verify_pins

:no_git_submodules
echo [err] Vendored submodules missing and git is not on PATH.
exit /b 1

:verify_pins
if not exist "%NODE_DIR%\vendor\PINS" goto after_pins
where git >nul 2>&1 || goto after_pins
git -C "%ROOT%" rev-parse --git-dir >nul 2>&1 || goto after_pins
echo [info] Verifying vendored submodule commits (node\vendor\PINS)...
for /f "usebackq tokens=1,2" %%a in ("%NODE_DIR%\vendor\PINS") do (
    call :verify_one_pin "%%a" "%%b" || exit /b 1
)
:after_pins

if "%USE_DOCKER%"=="1" goto run_docker

rem Locate Visual Studio Build Tools / vcvars64.bat if cl.exe is not already on PATH.
where cl.exe >nul 2>&1 && goto have_msvc
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" set "VSWHERE=%ProgramFiles%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" goto check_cl_again
for /f "usebackq tokens=*" %%i in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do (
    call :try_vcvars "%%i" || exit /b 1
)
:check_cl_again
where cl.exe >nul 2>&1 && goto have_msvc
echo [err] MSVC compiler cl.exe not found.
echo [warn] Install Visual Studio Build Tools with "Desktop development with C++",
echo [warn] or run: build.cmd --docker  (uses Docker Desktop without Visual Studio)
exit /b 1

:have_msvc
where cmake.exe >nul 2>&1 || goto err_no_cmake
where cargo.exe >nul 2>&1 || goto err_no_rust
where rustc.exe >nul 2>&1 || goto err_no_rust

set "RUST_HOST="
for /f "tokens=2" %%h in ('rustc -vV ^| findstr /b "host:"') do set "RUST_HOST=%%h"
if /i not "%RUST_HOST%"=="x86_64-pc-windows-msvc" goto err_wrong_host

set "RUSTC_VER=unknown"
for /f "delims=" %%v in ('rustc -V') do set "RUSTC_VER=%%v"
echo [ok]   Windows native MSVC prerequisites OK: %RUSTC_VER%
if "%CHECK_ONLY%"=="1" exit /b 0

rem Resolve absolute CARGO_TARGET_DIR and clear CARGO_BUILD_TARGET / CARGO_ENCODED_RUSTFLAGS
rem so Cargo never places outputs in a different directory or overrides static-CRT flags.
set "CARGO_BUILD_TARGET="
set "CARGO_ENCODED_RUSTFLAGS="
if "%CARGO_HOME%"=="" set "CARGO_HOME=%USERPROFILE%\.cargo"
if "%CARGO_TARGET_DIR%"=="" goto default_target_dir
for %%I in ("%CARGO_TARGET_DIR%") do set "TARGET_DIR=%%~fI"
goto target_dir_ready
:default_target_dir
set "TARGET_DIR=%NODE_DIR%\target"
:target_dir_ready
set "CARGO_TARGET_DIR=%TARGET_DIR%"
if not "%JOBS%"=="" set "CARGO_BUILD_JOBS=%JOBS%"

rem Prefer Ninja or NMake Makefiles over MSBuild when MSVC env is loaded so
rem deep checkout paths (e.g. Desktop/Documents) do not hit MSBuild's 260-char MAX_PATH limit.
set "AUTO_CMAKE_GEN="
if defined CMAKE_GENERATOR goto cmake_gen_ready
if defined HOST_CMAKE_GENERATOR goto cmake_gen_ready
if defined CMAKE_GENERATOR_x86_64-pc-windows-msvc goto cmake_gen_ready
if defined CMAKE_GENERATOR_x86_64_pc_windows_msvc goto cmake_gen_ready
if defined CMAKE_GENERATOR_PLATFORM goto cmake_gen_ready
if defined CMAKE_GENERATOR_TOOLSET goto cmake_gen_ready
if defined CMAKE_GENERATOR_INSTANCE goto cmake_gen_ready
if defined CMAKE_TOOLCHAIN_FILE goto cmake_gen_ready
if defined HOST_CMAKE_TOOLCHAIN_FILE goto cmake_gen_ready
if defined CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc goto cmake_gen_ready
if defined CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_msvc goto cmake_gen_ready
if not defined INCLUDE goto cmake_gen_ready
if not defined LIB goto cmake_gen_ready
where ninja.exe >nul 2>&1
if not errorlevel 1 (
    set "CMAKE_GENERATOR=Ninja"
    set "AUTO_CMAKE_GEN=Ninja"
    goto cmake_gen_ready
)
where nmake.exe >nul 2>&1
if not errorlevel 1 (
    set "CMAKE_GENERATOR=NMake Makefiles"
    set "AUTO_CMAKE_GEN=NMake Makefiles"
)
:cmake_gen_ready

set "PKGS="
if "%TARGET_MODE%"=="daemon" set "PKGS=-p goose-node --bin goosenode -p goose-wallet --bin goosewallet"
if "%TARGET_MODE%"=="wallet" set "PKGS=-p goose-wallet-app --bin goosecoin-wallet"
if "%TARGET_MODE%"=="both"   set "PKGS=-p goose-node --bin goosenode -p goose-wallet --bin goosewallet -p goose-wallet-app --bin goosecoin-wallet"

rem Build RUSTFLAGS safely (skip --remap-path-prefix for any path containing spaces so Cargo does not split it).
set "RFLAGS=-C target-feature=+crt-static -C linker=rust-lld -C link-arg=/Brepro -C link-arg=/OPT:NOICF -C link-arg=/DEBUG:NONE"
if "%ROOT: =%"=="%ROOT%" set "RFLAGS=--remap-path-prefix=%ROOT%=/src %RFLAGS%"
if "%CARGO_HOME: =%"=="%CARGO_HOME%" set "RFLAGS=--remap-path-prefix=%CARGO_HOME%=/cargo %RFLAGS%"
if "%TARGET_DIR: =%"=="%TARGET_DIR%" set "RFLAGS=--remap-path-prefix=%TARGET_DIR%=/target %RFLAGS%"
set "RUSTFLAGS=%RFLAGS%"

pushd "%NODE_DIR%" || exit /b 1
if "%DO_CLEAN%"=="1" goto do_native_clean
if not defined AUTO_CMAKE_GEN goto do_native_build
set "NEED_FFI_CLEAN=0"
for /d %%D in ("%TARGET_DIR%\x86_64-pc-windows-msvc\release\build\goose-ffi-*") do (
    set "CACHE_FILE=%%D\out\build\CMakeCache.txt"
    call :check_ffi_cache
)
if "%NEED_FFI_CLEAN%"=="1" (
    echo [info] Resetting cached goose-ffi CMake build for %AUTO_CMAKE_GEN%...
    cargo clean -p goose-ffi --target x86_64-pc-windows-msvc --release || goto native_build_fail
)
goto do_native_build

:do_native_clean
cargo clean || goto native_build_fail

:do_native_build
if not defined AUTO_CMAKE_GEN goto run_cargo_build
if not exist "%TARGET_DIR%" mkdir "%TARGET_DIR%" || goto native_build_fail
set "CRT_CMAKE=%TARGET_DIR%\goose-static-crt.cmake"
>  "%CRT_CMAKE%" echo set(CMAKE_POLICY_DEFAULT_CMP0091 NEW CACHE STRING "" FORCE)
if errorlevel 1 goto native_build_fail
>> "%CRT_CMAKE%" echo set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "" FORCE)
if errorlevel 1 goto native_build_fail
>> "%CRT_CMAKE%" echo set(CMAKE_C_FLAGS_RELEASE "/MT /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
if errorlevel 1 goto native_build_fail
>> "%CRT_CMAKE%" echo set(CMAKE_CXX_FLAGS_RELEASE "/MT /EHsc /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
if errorlevel 1 goto native_build_fail
set "CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc=%CRT_CMAKE%"

:run_cargo_build
echo [info] Building Windows single-file MSVC binaries (%TARGET_MODE%)...
cargo build --release --locked --target x86_64-pc-windows-msvc %PKGS% || goto native_build_fail
popd
goto copy_native_outputs

:native_build_fail
popd
exit /b 1

:copy_native_outputs
if exist "%OUT_DIR%" rmdir /s /q "%OUT_DIR%"
mkdir "%OUT_DIR%" || exit /b 1

if "%TARGET_MODE%"=="wallet" goto copy_native_wallet
copy /y "%TARGET_DIR%\x86_64-pc-windows-msvc\release\goosenode.exe" "%OUT_DIR%\goosenode.exe" >nul || exit /b 1
copy /y "%TARGET_DIR%\x86_64-pc-windows-msvc\release\goosewallet.exe" "%OUT_DIR%\goosewallet.exe" >nul || exit /b 1

:copy_native_wallet
if "%TARGET_MODE%"=="daemon" goto copy_native_done
copy /y "%TARGET_DIR%\x86_64-pc-windows-msvc\release\goosecoin-wallet.exe" "%OUT_DIR%\goosecoin-wallet.exe" >nul || exit /b 1
if exist "%NODE_DIR%\tools\install\install.cmd" copy /y "%NODE_DIR%\tools\install\install.cmd" "%OUT_DIR%\install.cmd" >nul

:copy_native_done

call :write_metadata "%OUT_DIR%" "Windows-x86_64" "native-msvc" "%RUSTC_VER%" || exit /b 1
echo [ok]   Built standalone Windows .exe binaries (zero companion DLLs) -^> %OUT_DIR%

if not "%RUN_TEST%"=="1" goto after_native_test
echo [info] Running post-build sanity checks...
set "TMPW=%TEMP%\goose-check-%RANDOM%-%RANDOM%"
mkdir "%TMPW%" || exit /b 1

if not exist "%OUT_DIR%\goosenode.exe" goto test_cli
"%OUT_DIR%\goosenode.exe" --help > "%TMPW%\node.txt" 2>&1
findstr /c:"usage: goosenode" "%TMPW%\node.txt" >nul || goto fail_node_test
echo [ok]   goosenode.exe launched cleanly

:test_cli
if not exist "%OUT_DIR%\goosewallet.exe" goto test_wallet
"%OUT_DIR%\goosewallet.exe" --help > "%TMPW%\cli.txt" 2>&1
findstr /c:"usage: goosewallet" "%TMPW%\cli.txt" >nul || goto fail_cli_test
echo [ok]   goosewallet.exe launched cleanly

:test_wallet
if not exist "%OUT_DIR%\goosecoin-wallet.exe" goto cleanup_test
rem goosecoin-wallet.exe uses the Windows GUI subsystem, so cmd.exe does not wait for
rem direct invocation; capture synchronously via PowerShell and validate its JSON output.
powershell -NoProfile -Command ^
    "$ErrorActionPreference = 'Stop'; " ^
    "$exe = Join-Path $env:OUT_DIR 'goosecoin-wallet.exe'; " ^
    "$data = Join-Path $env:TMPW 'data'; " ^
    "$out = (& $exe --data $data --light --pool http://127.0.0.1:9 --check | Out-String).Trim(); " ^
    "$rc = $LASTEXITCODE; " ^
    "if ($out) { Write-Host $out }; " ^
    "if ($rc -ne 0) { throw \"goosecoin-wallet.exe exited with $rc\" }; " ^
    "$j = $out | ConvertFrom-Json; " ^
    "if (-not $j.app.ok -or $j.updates -ne 'off') { throw 'Unexpected --check output' }" || goto fail_wallet_test
echo [ok]   goosecoin-wallet.exe --check passed

:cleanup_test
rmdir /s /q "%TMPW%"
goto after_native_test

:fail_node_test
type "%TMPW%\node.txt"
echo [err] goosenode.exe --help check failed
rmdir /s /q "%TMPW%"
exit /b 1

:fail_cli_test
type "%TMPW%\cli.txt"
echo [err] goosewallet.exe --help check failed
rmdir /s /q "%TMPW%"
exit /b 1

:fail_wallet_test
echo [err] goosecoin-wallet.exe --check failed
rmdir /s /q "%TMPW%"
exit /b 1

:after_native_test
if not "%DO_RELEASE%"=="1" exit /b 0
call :package_release "%OUT_DIR%" "windows-x86_64" "zip" || exit /b 1
exit /b 0

:err_no_cmake
echo [err] cmake.exe not found. Install via: winget install Kitware.CMake
exit /b 1

:err_no_rust
echo [err] cargo.exe / rustc.exe not found. Install Rust MSVC toolchain from https://rustup.rs
exit /b 1

:err_wrong_host
echo [err] Active Rust host is %RUST_HOST%; single-file Windows x86_64 builds require x86_64-pc-windows-msvc.
echo [warn] Run: rustup default stable-x86_64-pc-windows-msvc
exit /b 1

:run_docker
where docker >nul 2>&1 || goto err_no_docker
docker info >nul 2>&1 || goto err_docker_down
if "%CHECK_ONLY%"=="1" goto docker_check_ok
goto docker_select_target

:docker_check_ok
echo [ok]   Docker Desktop is available.
exit /b 0

:docker_select_target

if "%DOCKER_LINUX%"=="1" goto docker_cfg_linux
set "IMG=goosecoin-build-windows:msvc"
set "DF=docker\Dockerfile.windows"
set "DOUT=%OUT_DIR%"
set "DPLAT=Windows-x86_64"
set "DMODE=docker-msvc"
set "DSLUG=windows-x86_64"
set "DKIND=zip"
goto docker_check_image

:docker_cfg_linux
set "IMG=goosecoin-build-linux:%LINUX_VARIANT%"
set "DF=docker\Dockerfile.linux"
set "DOUT=%ROOT%\outputs\Linux-%LINUX_VARIANT%-x86_64"
set "BASE_IMG=ubuntu:22.04"
if /i "%LINUX_VARIANT%"=="ubuntu24" set "BASE_IMG=ubuntu:24.04"
if /i "%LINUX_VARIANT%"=="ubuntu26" set "BASE_IMG=ubuntu:26.04"
set "DPLAT=Linux-%LINUX_VARIANT%-x86_64"
set "DMODE=docker-%LINUX_VARIANT%"
set "DSLUG=linux-%LINUX_VARIANT%-x86_64"
set "DKIND=tar"

:docker_check_image
if "%BUILD_DOCKER%"=="1" goto do_docker_build
docker image inspect "%IMG%" >nul 2>&1 && goto run_docker_container

:do_docker_build
echo [info] Building Docker image %IMG% from %DF%...
if "%DOCKER_LINUX%"=="1" goto do_docker_build_linux
docker build -f "%ROOT%\%DF%" -t "%IMG%" "%ROOT%\docker" || exit /b 1
goto run_docker_container

:do_docker_build_linux
docker build -f "%ROOT%\%DF%" --build-arg "BASE_IMAGE=%BASE_IMG%" -t "%IMG%" "%ROOT%\docker" || exit /b 1

:run_docker_container
if exist "%DOUT%" goto docker_out_ready
mkdir "%DOUT%" || exit /b 1
:docker_out_ready
if "%DOCKER_LINUX%"=="1" goto docker_run_linux
docker run --rm -v "%ROOT%:/src:ro" -v "%DOUT%:/out" -v goosecoin-cargo-registry:/cargo/registry -v goosecoin-target-windows-msvc:/target -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e TARGET_MODE=%TARGET_MODE% -e CLEAN=%DO_CLEAN% -e RUN_TEST=%RUN_TEST% -e JOBS=%JOBS% "%IMG%" /opt/build-windows.sh || exit /b 1
call :verify_outputs "%DOUT%" ".exe" || exit /b 1
goto docker_post

:docker_run_linux
docker run --rm -v "%ROOT%:/src:ro" -v "%DOUT%:/out" -v goosecoin-cargo-registry:/cargo/registry -v "goosecoin-target-linux-%LINUX_VARIANT%:/target" -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e TARGET_MODE=%TARGET_MODE% -e CLEAN=%DO_CLEAN% -e STRIP=%DO_STRIP% -e RUN_TEST=%RUN_TEST% -e JOBS=%JOBS% "%IMG%" /opt/build-linux.sh || exit /b 1
call :verify_outputs "%DOUT%" "" || exit /b 1

:docker_post
if not exist "%DOUT%\.arch" goto docker_after_arch
set "DARCH="
for /f "usebackq delims=" %%a in ("%DOUT%\.arch") do set "DARCH=%%a"
del /q "%DOUT%\.arch"
if not "%DOCKER_LINUX%"=="1" goto docker_after_arch
if "%DARCH%"=="" goto docker_after_arch
set "DPLAT=Linux-%LINUX_VARIANT%-%DARCH%"
set "DSLUG=linux-%LINUX_VARIANT%-%DARCH%"
if /i "%DARCH%"=="x86_64" goto docker_after_arch
set "NEW_DOUT=%ROOT%\outputs\%DPLAT%"
if exist "%NEW_DOUT%" rmdir /s /q "%NEW_DOUT%"
move /y "%DOUT%" "%NEW_DOUT%" >nul || exit /b 1
set "DOUT=%NEW_DOUT%"

:docker_after_arch
set "DRUSTC=docker"
if not exist "%DOUT%\.rustc-ver" goto docker_write_meta
for /f "usebackq delims=" %%v in ("%DOUT%\.rustc-ver") do set "DRUSTC=%%v"
del /q "%DOUT%\.rustc-ver"

:docker_write_meta
call :write_metadata "%DOUT%" "%DPLAT%" "%DMODE%" "%DRUSTC%" || exit /b 1
echo [ok]   Docker build finished -^> %DOUT%

if not "%DO_RELEASE%"=="1" exit /b 0
call :package_release "%DOUT%" "%DSLUG%" "%DKIND%" || exit /b 1
exit /b 0

:err_no_docker
echo [err] Docker Desktop is not installed or not on PATH.
exit /b 1

:err_docker_down
echo [err] Docker Desktop is not running.
exit /b 1

rem ----------------------------------------------------------------------------
rem Subroutines (called with delayed expansion disabled to preserve literal !)
rem ----------------------------------------------------------------------------

:verify_one_pin
set "PIN_NAME=%~1"
set "PIN_WANT=%~2"
set "PIN_GOT=missing"
for /f "delims=" %%g in ('git -C "%NODE_DIR%\vendor\%PIN_NAME%" rev-parse HEAD 2^>nul') do set "PIN_GOT=%%g"
if /i not "%PIN_GOT%"=="%PIN_WANT%" goto pin_mismatch
echo ok       %PIN_NAME% %PIN_GOT%
exit /b 0

:pin_mismatch
echo [err] MISMATCH %PIN_NAME%: have %PIN_GOT%, PINS says %PIN_WANT%
exit /b 1

:try_vcvars
set "VS_DIR=%~1"
if not exist "%VS_DIR%\VC\Auxiliary\Build\vcvars64.bat" exit /b 0
echo [info] Loading MSVC environment from %VS_DIR%
call "%VS_DIR%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
exit /b 0

:check_ffi_cache
if not exist "%CACHE_FILE%" exit /b 0
powershell -NoProfile -Command ^
    "$gen = Select-String -LiteralPath $env:CACHE_FILE -Pattern '^CMAKE_GENERATOR:INTERNAL=(.+)$' | Select-Object -First 1; " ^
    "$cxx = Select-String -LiteralPath $env:CACHE_FILE -Pattern '^CMAKE_CXX_FLAGS_RELEASE:STRING=(.*)$' | Select-Object -First 1; " ^
    "$c   = Select-String -LiteralPath $env:CACHE_FILE -Pattern '^CMAKE_C_FLAGS_RELEASE:STRING=(.*)$' | Select-Object -First 1; " ^
    "$okGen = $gen -and ($gen.Matches.Groups[1].Value.Trim() -ceq $env:AUTO_CMAKE_GEN); " ^
    "$okCxx = $cxx -and ($cxx.Matches.Groups[1].Value -match '(^|\s)[/-]MT(\s|$)') -and ($cxx.Matches.Groups[1].Value -notmatch '(^|\s)[/-]MDd?(\s|$)'); " ^
    "$okC   = $c   -and ($c.Matches.Groups[1].Value -match '(^|\s)[/-]MT(\s|$)') -and ($c.Matches.Groups[1].Value -notmatch '(^|\s)[/-]MDd?(\s|$)'); " ^
    "if (-not ($okGen -and $okCxx -and $okC)) { exit 2 }"
if errorlevel 1 set "NEED_FFI_CLEAN=1"
exit /b 0

:verify_outputs
set "VDIR=%~1"
set "VEXT=%~2"
if not "%TARGET_MODE%"=="wallet" if not exist "%VDIR%\goosenode%VEXT%" goto missing_output
if not "%TARGET_MODE%"=="wallet" if not exist "%VDIR%\goosewallet%VEXT%" goto missing_output
if not "%TARGET_MODE%"=="daemon" if not exist "%VDIR%\goosecoin-wallet%VEXT%" goto missing_output
exit /b 0

:missing_output
echo [err] Expected built binary missing in %VDIR%
exit /b 1

:write_metadata
set "META_DIR=%~1"
set "META_PLAT=%~2"
set "META_MODE=%~3"
set "META_COMP=%~4"
set "META_REV=unknown"
where git >nul 2>&1 || goto meta_write_file
git -C "%ROOT%" rev-parse --git-dir >nul 2>&1 || goto meta_write_file
for /f "delims=" %%r in ('git -C "%ROOT%" rev-parse "--short=12" HEAD 2^>nul') do set "META_REV=%%r"
:meta_write_file
> "%META_DIR%\build-info.txt" echo project: goosecoin
>> "%META_DIR%\build-info.txt" echo commit: %META_REV%
>> "%META_DIR%\build-info.txt" echo platform: %META_PLAT%
>> "%META_DIR%\build-info.txt" echo mode: %META_MODE%
>> "%META_DIR%\build-info.txt" echo targets: %TARGET_MODE%
>> "%META_DIR%\build-info.txt" echo compiler: %META_COMP%
>> "%META_DIR%\build-info.txt" echo auto_updates: off
powershell -NoProfile -Command ^
    "$ErrorActionPreference = 'Stop'; " ^
    "$d = $env:META_DIR; $lines = @(); " ^
    "Get-ChildItem -File -LiteralPath $d | Where-Object { $_.Name -notin @('SHA256SUMS.txt','build-info.txt') } | Sort-Object Name | ForEach-Object { " ^
    "  $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLower(); $lines += \"$h  $($_.Name)\" }; " ^
    "Set-Content -Encoding ASCII -LiteralPath (Join-Path $d 'SHA256SUMS.txt') -Value $lines" || exit /b 1
exit /b 0

:package_release
set "PKG_SRC=%~1"
set "PKG_SLUG=%~2"
set "PKG_KIND=%~3"
if exist "%REL_DIR%" goto pkg_dir_ready
mkdir "%REL_DIR%" || exit /b 1
:pkg_dir_ready
if "%PKG_KIND%"=="tar" goto pkg_tar
powershell -NoProfile -Command ^
    "$ErrorActionPreference = 'Stop'; " ^
    "$m = Select-String -LiteralPath (Join-Path $env:NODE_DIR 'crates\goose-wallet-app\Cargo.toml') -Pattern '^version = \"(.+)\"$' | Select-Object -First 1; " ^
    "if (-not $m) { throw 'Could not read version from Cargo.toml' }; " ^
    "$ver = $m.Matches.Groups[1].Value; " ^
    "$zip = Join-Path $env:REL_DIR \"goosecoin-$ver-$env:PKG_SLUG.zip\"; " ^
    "if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }; " ^
    "$items = Get-ChildItem -LiteralPath $env:PKG_SRC | ForEach-Object { $_.FullName }; " ^
    "$ok = $false; for ($i = 1; $i -le 5; $i++) { try { if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }; Compress-Archive -LiteralPath $items -DestinationPath $zip; $ok = $true; break } catch { if ($i -eq 5) { throw }; Start-Sleep -Seconds 1 } }; " ^
    "if (-not $ok -or -not (Test-Path -LiteralPath $zip)) { throw \"Archive not created: $zip\" }; " ^
    "Write-Host \"[ok]   Packaged $zip\"" || exit /b 1
goto pkg_sums

:pkg_tar
set "PKG_VER="
for /f "usebackq delims=" %%v in (`powershell -NoProfile -Command "$ErrorActionPreference = 'Stop'; $m = Select-String -LiteralPath (Join-Path $env:NODE_DIR 'crates\goose-wallet-app\Cargo.toml') -Pattern '^version = \"(.+)\"$' | Select-Object -First 1; if (-not $m) { throw 'Could not read version' }; $m.Matches.Groups[1].Value"`) do set "PKG_VER=%%v"
if "%PKG_VER%"=="" exit /b 1
set "ARCHIVE=%REL_DIR%\goosecoin-%PKG_VER%-%PKG_SLUG%.tar.gz"
if exist "%ARCHIVE%" del /q "%ARCHIVE%"
tar.exe -C "%PKG_SRC%" -czf "%ARCHIVE%" . || exit /b 1
echo [ok]   Packaged %ARCHIVE%

:pkg_sums
powershell -NoProfile -Command ^
    "$ErrorActionPreference = 'Stop'; " ^
    "$lines = @(); Get-ChildItem -File -LiteralPath $env:REL_DIR | Where-Object { $_.Name -ne 'SHA256SUMS.txt' } | Sort-Object Name | ForEach-Object { " ^
    "  $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLower(); $lines += \"$h  $($_.Name)\" }; " ^
    "Set-Content -Encoding ASCII -LiteralPath (Join-Path $env:REL_DIR 'SHA256SUMS.txt') -Value $lines" || exit /b 1
exit /b 0
