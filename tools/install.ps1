# Builds the program, replaces the installed copy and starts it. Run it again to update.
$ErrorActionPreference = 'Stop'
$env:PATH += ";$env:USERPROFILE\.cargo\bin"
$root = Split-Path $PSScriptRoot
$to = Join-Path $env:LOCALAPPDATA 'Programs\command-center'
$exe = Join-Path $to 'command-center.exe'

cargo build --release -p command-center --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'the build failed' }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }

$built = "$target\release\command-center.exe"

# Ends the running copy, wherever it was started from. It gives the taskbar back first.
Start-Process $built '--quit' -Wait
$end = (Get-Date).AddSeconds(10)
while ((Get-Process command-center -ErrorAction SilentlyContinue) -and (Get-Date) -lt $end) {
    Start-Sleep -Milliseconds 100
}
$null = New-Item -ItemType Directory -Force $to
Copy-Item $built $exe -Force
# Discord's library for the friends widget. It is not ours to put into the repository, see docs/development.md.
$sdk = "$root\vendor\discord\discord_partner_sdk.dll"
if (Test-Path $sdk) { Copy-Item $sdk $to -Force } else { 'without friends: vendor\discord\discord_partner_sdk.dll is missing' }
# The emulator and the game for the Emerald widget. Neither is ours to put into the repository either.
$game = "$root\vendor\emerald"
if (Test-Path "$game\emerald.dll") { Copy-Item "$game\*" $to -Force } else { 'without Emerald: vendor\emerald\emerald.dll is missing' }
Start-Process $exe
"installed: $exe"
