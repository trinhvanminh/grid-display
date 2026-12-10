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

$prerequisitesDir = Join-Path $root 'dist\windows\prerequisites'
New-Item -ItemType Directory -Force -Path $prerequisitesDir | Out-Null

$vcRedistPath = Join-Path $prerequisitesDir 'vc_redist.x64.exe'
$webView2Path = Join-Path $prerequisitesDir 'MicrosoftEdgeWebview2Setup.exe'

function Download-Prerequisite {
    param(
        [Parameter(Mandatory)]
        [string]$Uri,
        [Parameter(Mandatory)]
        [string]$Destination
    )

    if (-not (Test-Path $Destination)) {
        Write-Host "Downloading prerequisite: $([System.IO.Path]::GetFileName($Destination))"
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -UseBasicParsing -Uri $Uri -OutFile $Destination
    }

    if ((Get-Item $Destination).Length -le 1024) {
        throw "Downloaded prerequisite is invalid: $Destination"
    }
}

Download-Prerequisite `
    -Uri 'https://aka.ms/vs/17/release/vc_redist.x64.exe' `
    -Destination $vcRedistPath
Download-Prerequisite `
    -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' `
    -Destination $webView2Path

$scriptPath = Join-Path $root 'packaging\windows\grid-display.iss'
$defines = @("/DMyAppVersion=$version")
if ($ExecutablePath) {
    $resolvedExecutable = Resolve-Path -LiteralPath $ExecutablePath
    $defines += "/DMyAppExePath=$($resolvedExecutable.Path)"
}
$defines += "/DVCRedistPath=$vcRedistPath"
$defines += "/DWebView2SetupPath=$webView2Path"
& $iscc @defines $scriptPath
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compiler failed with exit code $LASTEXITCODE"
}
