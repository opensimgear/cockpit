$ErrorActionPreference = 'Stop'
$cockpitRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$fixtureRoot = Join-Path $cockpitRoot '.tmp/acp-native'
$buildRoot = Join-Path $fixtureRoot 'build'
New-Item -ItemType Directory -Force (Join-Path $buildRoot 'src') | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml') -Destination (Join-Path $buildRoot 'Cargo.toml')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'src/main.rs') -Destination (Join-Path $buildRoot 'src/main.rs')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'src/destructive_approval.rs') -Destination (Join-Path $buildRoot 'src/destructive_approval.rs')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'src/conversation_reset.rs') -Destination (Join-Path $buildRoot 'src/conversation_reset.rs')
& cargo build --manifest-path (Join-Path $buildRoot 'Cargo.toml') --offline
if ($LASTEXITCODE -ne 0) { throw 'Synthetic ACP fixture build failed.' }
foreach ($provider in @('claude-agent-acp', 'codex-acp', 'gemini', 'opencode', 'openma-pi-acp')) {
    Copy-Item -LiteralPath (Join-Path $buildRoot 'target/debug/cockpit-synthetic-acp.exe') -Destination (Join-Path $fixtureRoot "$provider.exe")
}
Write-Output "Synthetic ACP fixtures: $fixtureRoot"
Write-Output 'Prepend this directory to PATH only for a controlled dev Cockpit launch.'
