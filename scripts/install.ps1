#Requires -Version 5.1
<#
.SYNOPSIS
    Zero-compile Windows installer for kora-mcp (PATH-safe, no setx).

.DESCRIPTION
    Copies kora-mcp.exe and ONNX Runtime DLLs (when present) into a dedicated
    install directory, appends that directory to the Windows User PATH using
    [Environment]::SetEnvironmentVariable (never setx), and runs
    kora-mcp --self-check.

    Default -Repo is the public placeholder "Alan79529/kora". Replace it with the
    real GitHub slug, or pass -LocalReleaseDir to install from a local folder
    without hitting GitHub (offline / CI).

.PARAMETER Repo
    GitHub slug owner/repo. Default: Alan79529/kora (must be replaced unless
    -LocalReleaseDir is set).

.PARAMETER Version
    Release tag or "latest". Default: latest.

.PARAMETER InstallDir
    Destination directory. Default: %LOCALAPPDATA%\Kora

.PARAMETER LocalReleaseDir
    Optional folder containing kora-mcp.exe (and onnxruntime*.dll). When set,
    GitHub is not contacted.

.PARAMETER SkipPath
    Do not modify the User PATH. Use this in CI / dry-run tests.

.PARAMETER SkipSelfCheck
    Skip kora-mcp --self-check (not recommended for real installs).

.EXAMPLE
    .\scripts\install.ps1 -Repo "Alan79529/kora"

.EXAMPLE
    .\scripts\install.ps1 -LocalReleaseDir .\dist\kora-mcp-windows-x64 -InstallDir $env:TEMP\KoraMcpTest -SkipPath
#>
[CmdletBinding()]
param(
    [string]$Repo = 'Alan79529/kora',
    [string]$Version = 'latest',
    [string]$InstallDir = $(Join-Path $env:LOCALAPPDATA 'Kora'),
    [string]$LocalReleaseDir = '',
    [switch]$SkipPath,
    [switch]$SkipSelfCheck
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$script:AssetZipName = 'kora-mcp-windows-x64.zip'
$script:RequiredExe = 'kora-mcp.exe'
$script:OptionalDlls = @(
    'onnxruntime.dll',
    'onnxruntime_providers_shared.dll'
)

function Write-KoraInfo {
    param([string]$Message)
    Write-Host "[kora] $Message"
}

function Test-HasWhitespace {
    param([string]$Value)
    return [regex]::IsMatch($Value, '\s')
}

function Assert-RepoSlug {
    param([string]$Slug)
    if ($Slug -match '[<>]') {
        throw @"
-Repo is still the public placeholder '$Slug'.
Pass a real GitHub slug (example: -Repo 'acme/kora') or install offline with -LocalReleaseDir.
"@
    }
    if ($Slug -notmatch '^[\w][\w.-]*/[\w][\w.-]*$') {
        throw "Invalid -Repo '$Slug'. Expected 'owner/repo'."
    }
}

function Resolve-ReleaseUrl {
    param(
        [string]$Slug,
        [string]$RelVersion
    )
    if ($RelVersion -eq 'latest' -or [string]::IsNullOrWhiteSpace($RelVersion)) {
        return "https://github.com/$Slug/releases/latest/download/$script:AssetZipName"
    }
    $tag = $RelVersion
    if ($tag -notmatch '^v') {
        $tag = "v$tag"
    }
    return "https://github.com/$Slug/releases/download/$tag/$script:AssetZipName"
}

function Get-UserPath {
    $value = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($null -eq $value) {
        return ''
    }
    return [string]$value
}

function Test-DirOnUserPath {
    param([string]$Directory)
    $normalized = $Directory.TrimEnd('\')
    $current = Get-UserPath
    if ([string]::IsNullOrWhiteSpace($current)) {
        return $false
    }
    foreach ($part in ($current -split ';')) {
        if (-not [string]::IsNullOrWhiteSpace($part)) {
            if ($part.Trim().TrimEnd('\') -ieq $normalized) {
                return $true
            }
        }
    }
    return $false
}

function Register-KoraUserPath {
    param(
        [string]$Directory,
        [switch]$Skip
    )
    if ($Skip) {
        Write-KoraInfo "Skipping User PATH update (-SkipPath). Install dir: $Directory"
        return
    }
    if (Test-DirOnUserPath -Directory $Directory) {
        Write-KoraInfo "Already on User PATH: $Directory"
        return
    }
    $current = Get-UserPath
    $trimmed = $current.Trim().TrimEnd(';')
    if ([string]::IsNullOrWhiteSpace($trimmed)) {
        $next = $Directory
    }
    else {
        $next = "$trimmed;$Directory"
    }
    [Environment]::SetEnvironmentVariable('Path', $next, 'User')
    if ($env:Path -notlike "*${Directory}*") {
        $env:Path = "$Directory;$env:Path"
    }
    Write-KoraInfo "Appended to User PATH (SetEnvironmentVariable, not setx): $Directory"
}

function Copy-KoraPayload {
    param(
        [string]$SourceDir,
        [string]$DestinationDir
    )
    $exe = Join-Path $SourceDir $script:RequiredExe
    if (-not (Test-Path -LiteralPath $exe)) {
        $nested = Get-ChildItem -LiteralPath $SourceDir -Filter $script:RequiredExe -Recurse -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($null -eq $nested) {
            throw "kora-mcp.exe not found under $SourceDir"
        }
        $SourceDir = $nested.Directory.FullName
        $exe = $nested.FullName
    }
    New-Item -ItemType Directory -Force -Path $DestinationDir | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $DestinationDir $script:RequiredExe) -Force
    foreach ($dll in $script:OptionalDlls) {
        $src = Join-Path $SourceDir $dll
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination (Join-Path $DestinationDir $dll) -Force
            Write-KoraInfo "Installed $dll"
        }
        else {
            Write-KoraInfo "Optional $dll not present in payload (hash embedder still works)"
        }
    }
    Write-KoraInfo "Installed $script:RequiredExe -> $DestinationDir"
}

function Install-FromGitHub {
    param(
        [string]$Slug,
        [string]$RelVersion,
        [string]$DestinationDir
    )
    Assert-RepoSlug -Slug $Slug
    $url = Resolve-ReleaseUrl -Slug $Slug -RelVersion $RelVersion
    $work = Join-Path ([System.IO.Path]::GetTempPath()) ("kora-install-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $zipPath = Join-Path $work $script:AssetZipName
    $extract = Join-Path $work 'extract'
    Write-KoraInfo "Downloading $url"
    try {
        $tls = [Net.ServicePointManager]::SecurityProtocol
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        try {
            Invoke-WebRequest -Uri $url -OutFile $zipPath -UseBasicParsing -Headers @{
                'User-Agent' = 'kora-install.ps1'
            }
        }
        finally {
            [Net.ServicePointManager]::SecurityProtocol = $tls
        }
        New-Item -ItemType Directory -Force -Path $extract | Out-Null
        Expand-Archive -LiteralPath $zipPath -DestinationPath $extract -Force
        Copy-KoraPayload -SourceDir $extract -DestinationDir $DestinationDir
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Invoke-KoraSelfCheck {
    param(
        [string]$DestinationDir,
        [switch]$Skip
    )
    $exePath = Join-Path $DestinationDir $script:RequiredExe
    if ($Skip) {
        Write-KoraInfo "Skipping --self-check (-SkipSelfCheck)"
        return
    }
    if (-not (Test-Path -LiteralPath $exePath)) {
        throw "Cannot self-check; missing $exePath"
    }
    Write-KoraInfo "Running $exePath --self-check"
    $stdoutPath = [System.IO.Path]::GetTempFileName()
    $stderrPath = [System.IO.Path]::GetTempFileName()
    try {
        $proc = Start-Process -FilePath $exePath -ArgumentList '--self-check' -WorkingDirectory $DestinationDir -NoNewWindow -Wait -PassThru -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
        $stdout = ''
        $stderr = ''
        if (Test-Path -LiteralPath $stdoutPath) {
            $stdout = [System.IO.File]::ReadAllText($stdoutPath)
        }
        if (Test-Path -LiteralPath $stderrPath) {
            $stderr = [System.IO.File]::ReadAllText($stderrPath)
        }
        if (-not [string]::IsNullOrWhiteSpace($stderr)) {
            [Console]::Error.WriteLine($stderr.TrimEnd())
        }
        if (-not [string]::IsNullOrWhiteSpace($stdout)) {
            Write-Host $stdout.TrimEnd()
        }
        if ($proc.ExitCode -ne 0) {
            throw "kora-mcp --self-check exited $($proc.ExitCode)"
        }
        if ($stdout -notmatch '"ok"\s*:\s*true') {
            throw 'kora-mcp --self-check did not report "ok": true'
        }
    }
    finally {
        Remove-Item -LiteralPath $stdoutPath, $stderrPath -Force -ErrorAction SilentlyContinue
    }
    Write-KoraInfo 'self-check ok'
}

# --- main --------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    throw 'InstallDir is empty'
}

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
if (Test-HasWhitespace $InstallDir) {
    Write-Warning @"
InstallDir contains whitespace: $InstallDir
MCP hosts break on spaced absolute command paths. This script still PATH-registers
the folder so mcp.json can use command 'kora-mcp'. Prefer a space-free directory
when you can (example: C:\Kora).
"@
}

Write-KoraInfo "InstallDir = $InstallDir"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$local = $LocalReleaseDir
if (-not [string]::IsNullOrWhiteSpace($local)) {
    $local = [System.IO.Path]::GetFullPath($local)
    if (-not (Test-Path -LiteralPath $local)) {
        throw "LocalReleaseDir not found: $local"
    }
    Write-KoraInfo "Installing from LocalReleaseDir $local (no GitHub)"
    Copy-KoraPayload -SourceDir $local -DestinationDir $InstallDir
}
else {
    Install-FromGitHub -Slug $Repo -RelVersion $Version -DestinationDir $InstallDir
}

Register-KoraUserPath -Directory $InstallDir -Skip:$SkipPath
Invoke-KoraSelfCheck -DestinationDir $InstallDir -Skip:$SkipSelfCheck

Write-Host ""
Write-KoraInfo "Done. Next: merge MCP config from AGENT_SETUP.md and reload the agent MCP server once."
Write-KoraInfo "Binary: $(Join-Path $InstallDir $script:RequiredExe)"
