# PROTOTYPE — links Codex on Windows to the router. Fetched by the copied command only after it has checked the
# router's certificate against the fingerprint shown on the router's page, so this download is trusted.
# Codex on Windows reads neither ~/.codex/.env nor Windows' certificate store (tested with 0.167.0), but it does read
# CODEX_CA_CERTIFICATE from its environment, and that adds to its usual roots. A user-level variable needs no admin
# rights, survives new terminals, and only Codex reads it.
$ErrorActionPreference = 'Stop'
$pem = Join-Path $HOME '.wrenway\router.pem'
[Environment]::SetEnvironmentVariable('CODEX_CA_CERTIFICATE', $pem, 'User')
$env:CODEX_CA_CERTIFICATE = $pem
# Codex refuses to start when CODEX_HOME names a folder that doesn't exist yet.
New-Item -ItemType Directory -Force -Path $(if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $HOME '.codex' }) | Out-Null

# Running the command again replaces the link instead of failing on "already exists".
codex mcp remove wrenway *> $null
codex mcp add wrenway --url '{{BASE}}/mcp'
