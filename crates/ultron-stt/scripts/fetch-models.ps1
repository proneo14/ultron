<#
.SYNOPSIS
    Download the offline speech-to-text model for ultron-stt.

.DESCRIPTION
    Downloads a model archive ONLY from the official k2-fsa sherpa-onnx GitHub
    releases (https://github.com/k2-fsa/sherpa-onnx/releases), verifies its
    SHA-256 against the hash pinned below, and extracts it into the repo's
    `models/` folder (gitignored).

    Default model: NVIDIA Parakeet TDT 0.6B v3, int8 transducer
    (sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8), ~490 MB download.

.PARAMETER Model
    Which model to fetch. One of the keys of $Models below.

.PARAMETER Force
    Re-download and re-extract even if the model folder already exists.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File crates\ultron-stt\scripts\fetch-models.ps1
#>
[CmdletBinding()]
param(
    [string]$Model = "parakeet-tdt-0.6b-v3-int8",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is very slow with the progress bar

$ReleaseBase = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models"

# Pinned archives. Sha256 was computed once from the official release asset.
$Models = @{
    "parakeet-tdt-0.6b-v3-int8" = @{
        Archive = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2"
        Dir     = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
        Sha256  = "a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1"
    }
}

if (-not $Models.ContainsKey($Model)) {
    throw "Unknown model '$Model'. Known: $($Models.Keys -join ', ')"
}
$entry = $Models[$Model]

$RepoRoot  = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$ModelsDir = Join-Path $RepoRoot "models"
$Target    = Join-Path $ModelsDir $entry.Dir
$Archive   = Join-Path $ModelsDir $entry.Archive
$Url       = "$ReleaseBase/$($entry.Archive)"

if (-not $Url.StartsWith("https://github.com/k2-fsa/sherpa-onnx/releases/")) {
    throw "Refusing to download from a non-k2-fsa URL: $Url"
}

if ((Test-Path $Target) -and -not $Force) {
    Write-Host "Model already present: $Target (use -Force to re-fetch)"
    exit 0
}

New-Item -ItemType Directory -Force -Path $ModelsDir | Out-Null

if (-not (Test-Path $Archive) -or $Force) {
    Write-Host "Downloading $Url"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $Url -OutFile $Archive -UseBasicParsing
}

Write-Host "Verifying SHA-256 of $Archive"
$actual = (Get-FileHash -Algorithm SHA256 -Path $Archive).Hash.ToLowerInvariant()
if ($actual -ne $entry.Sha256.ToLowerInvariant()) {
    Remove-Item -Force $Archive
    throw "SHA-256 mismatch for $($entry.Archive): expected $($entry.Sha256), got $actual. Archive deleted."
}

Write-Host "Extracting into $ModelsDir"
# Windows' bundled tar.exe (bsdtar) has no bzip2 support, so use the crate's
# own pure-Rust extractor (needs cargo, which building Ultron needs anyway).
$Manifest = Join-Path $RepoRoot "crates\ultron-stt\Cargo.toml"
& cargo run --quiet --manifest-path $Manifest --example unpack_model -- $Archive $ModelsDir
if ($LASTEXITCODE -ne 0) { throw "unpack_model failed with exit code $LASTEXITCODE" }
if (-not (Test-Path (Join-Path $Target "tokens.txt"))) { throw "Extraction did not produce $Target\tokens.txt" }

Remove-Item -Force $Archive
Write-Host "Done: $Target"
