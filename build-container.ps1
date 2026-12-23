#Requires -Version 7
# Builds from the Windows host by running build.sh in this repo's dev container.
# The container is found by its devcontainer.local_folder label, not by name.
#   -Windows  Windows exe into bin\ (default)
#   -Linux    Linux binary into bin/
#   -Test     cargo test
#   -Clippy   clippy for Linux and Windows targets
#   -Wasm     cargo check of the core crate for wasm32-unknown-unknown
#   -Full     fmt check + clippy + core wasm check + test + Windows exe
param(
    [switch]$Windows,
    [switch]$Linux,
    [switch]$Test,
    [switch]$Clippy,
    [switch]$Wasm,
    [switch]$Full
)

$ErrorActionPreference = "Stop"
$repoRoot = $PSScriptRoot.TrimEnd('\')

function Stop-Build([string]$Message, [int]$Code = 1) {
    [Console]::Error.WriteLine($Message)
    exit $Code
}

$names = docker ps --format "{{.Names}}"
if ($LASTEXITCODE -ne 0) {
    Stop-Build "docker ps failed (exit $LASTEXITCODE). Is Docker running?"
}
$container = $null
foreach ($name in $names) {
    $folder = docker inspect $name --format '{{ index .Config.Labels "devcontainer.local_folder" }}' 2>$null
    if ($LASTEXITCODE -ne 0) { continue }
    if ($folder -and ($folder.TrimEnd('\') -ieq $repoRoot)) {
        $container = $name
        break
    }
}
if (-not $container) {
    Stop-Build "No running dev container found for $repoRoot. Open the repo's dev container in VS Code first."
}
Write-Host "Using container: $container"

if (Get-Process spin-wheel -ErrorAction SilentlyContinue) {
    Stop-Build "spin-wheel.exe is running. Close it, then build again."
}

$buildArgs = @()
if ($Windows) { $buildArgs += "--windows" }
if ($Linux) { $buildArgs += "--linux" }
if ($Test) { $buildArgs += "--test" }
if ($Clippy) { $buildArgs += "--clippy" }
if ($Wasm) { $buildArgs += "--wasm" }
if ($Full) { $buildArgs += "--full" }

docker exec $container bash -c "cd /workspaces/spin-wheel && bash build.sh $($buildArgs -join ' ')"
if ($LASTEXITCODE -ne 0) {
    Stop-Build "build.sh failed in $container (exit $LASTEXITCODE)." $LASTEXITCODE
}
