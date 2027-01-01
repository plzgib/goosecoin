# Run from an x64 Native Tools prompt after a clean build.cmd in a short checkout.
# BuildRoot is that checkout, with its default node\target. ScratchParent must
# be a writable, short directory. The source length includes the drive letter.
param(
    [Parameter(Mandatory = $true)][string]$BuildRoot,
    [string]$ScratchParent = [IO.Path]::GetTempPath()
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $BuildRoot).ProviderPath.TrimEnd('\')
$parent = (Resolve-Path -LiteralPath $ScratchParent).ProviderPath.TrimEnd('\')
$vendor = Join-Path $root 'node\vendor\randomx'
$caches = @(Get-ChildItem -LiteralPath (Join-Path $root 'node\target') -Filter CMakeCache.txt -File -Recurse |
    Where-Object { Select-String -LiteralPath $_.FullName -Pattern '^CMAKE_PROJECT_NAME:STATIC=RandomX$' -Quiet })
if ($caches.Count -ne 1) {
    throw 'Expected one RandomX CMake cache. Use a clean build.cmd checkout with its default target directory.'
}
$suffix = $caches[0].DirectoryName.Substring($root.Length)

$vsGenerator = cmake --help | ForEach-Object {
    if ($_ -match '^\* (Visual Studio.*?)\s+=') { $Matches[1] }
}
if (-not $vsGenerator) { throw 'CMake did not report a default Visual Studio generator.' }
$ninja = Get-Command ninja.exe -ErrorAction SilentlyContinue
if ($ninja -and -not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    throw 'Run from an x64 Native Tools prompt to measure Ninja with MSVC.'
}

$scratch = Join-Path $parent ('depth-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$minimum = $scratch.Length + 3
if ($minimum -gt 69) { throw 'Choose a shorter ScratchParent to measure the 69-character source path.' }
New-Item -ItemType Directory -Path $scratch | Out-Null

function Test-RandomX($Label, $Generator, $Length) {
    $prefix = Join-Path $scratch $Label.Substring(0, 1)
    $source = $prefix + ('x' * ($Length - $prefix.Length))
    $copy = Join-Path $source 'node\vendor\randomx'
    $out = $source + $suffix
    New-Item -ItemType Directory -Path $copy -Force | Out-Null
    robocopy.exe $vendor $copy /E /XD .git /XF .git /NFL /NDL /NJH /NJS /NP | Out-Null
    if ($LASTEXITCODE -ge 8) { throw 'Could not copy the RandomX sources.' }

    # Windows PowerShell wraps stderr from native commands in ErrorRecords.
    $ErrorActionPreference = 'Continue'
    $options = @(if ($Label -eq 'Ninja') { '-DCMAKE_BUILD_TYPE=Release' } else { '-A', 'x64' })
    $log = @(cmake -S $copy -B $out -G $Generator @options '-DARCH=default' `
        '-DCMAKE_POSITION_INDEPENDENT_CODE=ON' '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded' 2>&1)
    $rc = $LASTEXITCODE
    if ($rc -eq 0) {
        $log += @(cmake --build $out --config Release --target randomx --parallel 2 2>&1)
        $rc = $LASTEXITCODE
    }
    $ErrorActionPreference = 'Stop'

    $diagnostic = 'FTK1011|path.{0,30}(too long|longer than|exceeds)|maximum path|C1041: cannot open program database|C1083: Cannot open compiler generated file: .*Invalid argument'
    if ($rc -ne 0 -and -not ($log -match $diagnostic)) {
        $configureLog = Join-Path $out 'CMakeFiles\CMakeConfigureLog.yaml'
        if (Test-Path -LiteralPath $configureLog) {
            $log += @(Select-String -LiteralPath $configureLog -Pattern $diagnostic | ForEach-Object Line)
        }
        if (-not ($log -match $diagnostic)) {
            $log | Select-Object -Last 20 | ForEach-Object { Write-Host $_ }
            throw "$Label failed at source length $Length without a path-length diagnostic."
        }
    }
    $result = if ($rc -eq 0) { 'pass' } elseif ($log -match 'FTK1011') { 'fail (FTK1011)' } else { 'fail (path length)' }
    Write-Host "$Label source length ${Length}: $result"
    if ($rc -eq 0) {
        (Get-ChildItem -LiteralPath $out -File -Recurse | ForEach-Object { $_.FullName.Length } |
            Measure-Object -Maximum).Maximum
    }
}

function Measure-Margin($Label, $Generator, $Lengths) {
    $passing = $null
    $failing = $null
    foreach ($length in $Lengths) {
        $deepest = Test-RandomX $Label $Generator $length
        if ($deepest) {
            $passing = $length
            $fileLength = $deepest
        } elseif (-not $failing) {
            $failing = $length
            if ($Label -eq 'Ninja') { break }
        }
    }
    if (-not $passing) {
        $passing = $minimum
        $fileLength = Test-RandomX $Label $Generator $passing
        if (-not $fileLength) { throw "$Label failed at the shortest source length $minimum." }
    }
    if (-not $failing) {
        $failing = 140
        if (Test-RandomX $Label $Generator $failing) { throw "$Label still built at source length $failing." }
    }
    if ($passing -ge $failing) { throw "$Label results did not have a single path-length cutoff." }
    while ($failing - $passing -gt 1) {
        $length = [int][math]::Floor(($passing + $failing) / 2)
        $deepest = Test-RandomX $Label $Generator $length
        if ($deepest) {
            $passing = $length
            $fileLength = $deepest
        } else {
            $failing = $length
        }
    }
    $fileSuffix = $fileLength - $passing
    Write-Host "$Label margin = $passing; first failure = $failing; CMake directory suffix = $($suffix.Length); deepest visible file = $fileLength ($passing + $fileSuffix; MAX_PATH 260)"
    $passing
}

try {
    $vsMargin = Measure-Margin 'Visual Studio' $vsGenerator @(69, 70, 92, 93)
    $ninjaMargin = $null
    if ($ninja) {
        $ninjaMargin = Measure-Margin 'Ninja' 'Ninja' @(81, 82, 104, 105)
    } else {
        Write-Host 'Ninja skipped (not found on PATH).'
    }
    if ($vsMargin -lt 92 -or ($null -ne $ninjaMargin -and $ninjaMargin -lt 102)) { exit 1 }
} finally {
    # All fixture paths are children of this newly created directory.
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
