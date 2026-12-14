<#
.SYNOPSIS
  One-click launcher for the local Whisper-CS-ASR v3 (RTX 4060 exp07_dpo_grpo) + Kora v0.3.0 Desktop stack.
#>
param(
    [string]$ModelDir = "D:\hf_cache\exported\v2_4way\exp07_dpo_grpo\ct2_int8_fp16",
    [string]$KoraHome = "D:\kora_data",
    [int]$AsrPort = 8000,
    [int]$KoraPort = 7788
)

$ErrorActionPreference = "Stop"
$VoiceRepo = "D:\VscodeProject\Python\Project\whisper-cs-asr"
$KoraExe   = Join-Path $PSScriptRoot "..\apps\kora-desktop\src-tauri\target\release\kora-desktop.exe"

if (-not (Test-Path $ModelDir)) {
    throw "Whisper CT2 model directory not found: $ModelDir"
}

Write-Host "[1/2] Starting local RTX 4060 whisper-cs-asr v3 on http://127.0.0.1:$AsrPort ..." -ForegroundColor Cyan
Start-Process -FilePath "pwsh" -ArgumentList @(
    "-NoExit",
    "-Command",
    "Set-Location '$VoiceRepo'; uv run python -m whisper_cs_asr.server --host 127.0.0.1 --port $AsrPort --model-path '$ModelDir' --device cuda --compute-type int8_float16"
)

Write-Host "[2/2] Launching Kora Desktop v0.3.0 (KORA_HOME=$KoraHome, ASR=http://127.0.0.1:$AsrPort) ..." -ForegroundColor Green
$env:KORA_HOME = $KoraHome
$env:KORA_PORT = "$KoraPort"
$env:ASR_SERVER_URL = "http://127.0.0.1:$AsrPort"

if (Test-Path $KoraExe) {
    Start-Process -FilePath $KoraExe
} else {
    Write-Warning "Portable kora-desktop.exe not found at $KoraExe — launch Kora from the Start Menu if installed via Kora_0.3.0_x64-setup.exe."
}
