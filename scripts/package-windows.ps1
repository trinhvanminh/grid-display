param(
    [string]$ExecutablePath
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$versionMatch = Select-String -Path (Join-Path $root 'Cargo.toml') `
    -Pattern '^version = "([^"]+)"$' | Select-Object -First 1
if (-not $versionMatch) {
    throw 'Could not read the package version from Cargo.toml'
}

$version = $versionMatch.Matches[0].Groups[1].Value
$candidates = @()
$isccCommand = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($isccCommand) {
    $candidates += $isccCommand.Source
}
$candidates += @(
    'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
    'C:\Program Files\Inno Setup 6\ISCC.exe'
)
$iscc = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    throw 'ISCC.exe not found. Install Inno Setup 6.3 or newer.'
}

$scriptPath = Join-Path $root 'packaging\windows\grid-display.iss'
$defines = @("/DMyAppVersion=$version")
if ($ExecutablePath) {
    $resolvedExecutable = Resolve-Path -LiteralPath $ExecutablePath
    $defines += "/DMyAppExePath=$($resolvedExecutable.Path)"
}
& $iscc @defines $scriptPath
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compiler failed with exit code $LASTEXITCODE"
}
