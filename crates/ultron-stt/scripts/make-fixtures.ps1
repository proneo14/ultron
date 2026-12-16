<#
.SYNOPSIS
    Generate the STT test fixtures with Windows SAPI text-to-speech.

.DESCRIPTION
    Writes one 16 kHz, 16-bit, mono WAV per phrase into
    crates/ultron-stt/tests/fixtures/audio/, plus transcripts.txt
    ("<file>|<expected text>" per line). Uses System.Speech, which ships with
    Windows; nothing is downloaded.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File crates\ultron-stt\scripts\make-fixtures.ps1
#>
[CmdletBinding()]
param(
    [int]$Rate = 0
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Speech

$Phrases = [ordered]@{
    "open_notepad"      = "open notepad"
    "play_liked_songs"  = "play my liked songs on spotify"
    "volume_up"         = "volume up"
    "switch_to_chrome"  = "switch to chrome"
    "close_window"      = "close this window"
    "type_hello"        = "type hello world"
    "search_weather"    = "search the web for the weather tomorrow"
    "stop"              = "stop"
}

$OutDir = Join-Path $PSScriptRoot "..\tests\fixtures\audio"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

$format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(
    16000,
    [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,
    [System.Speech.AudioFormat.AudioChannel]::Mono)

$synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
$synth.Rate = $Rate
$lines = @()
try {
    foreach ($key in $Phrases.Keys) {
        $text = $Phrases[$key]
        $path = Join-Path $OutDir "$key.wav"
        $synth.SetOutputToWaveFile($path, $format)
        $synth.Speak($text)
        $synth.SetOutputToNull()
        $lines += "$key.wav|$text"
        Write-Host "wrote $path"
    }
} finally {
    $synth.Dispose()
}

$transcripts = Join-Path $OutDir "transcripts.txt"
# ASCII, no BOM, LF line endings so the Rust test parses it the same everywhere.
[System.IO.File]::WriteAllText($transcripts, (($lines -join "`n") + "`n"), [System.Text.Encoding]::ASCII)
Write-Host "wrote $transcripts"
