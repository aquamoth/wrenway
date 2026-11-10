# PROTOTYPE — links Claude Code on Windows to the router. Fetched by the copied command only after it has checked the
# router's certificate against the fingerprint shown on the router's page, so this download is trusted.
# Claude Code is told to trust the certificate through NODE_EXTRA_CA_CERTS in its own settings: no admin rights, and
# nothing system-wide changes.
$ErrorActionPreference = 'Stop'
$pem = Join-Path $HOME '.wrenway\router.pem'
$dir = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $HOME '.claude' }
$settings = Join-Path $dir 'settings.json'
New-Item -ItemType Directory -Force -Path $dir | Out-Null

$s = if ((Test-Path $settings) -and (Get-Item $settings).Length -gt 0) { Get-Content -Raw $settings | ConvertFrom-Json } else { [pscustomobject]@{} }
if (-not $s.PSObject.Properties['env']) { $s | Add-Member -NotePropertyName env -NotePropertyValue ([pscustomobject]@{}) }
$old = $s.env.PSObject.Properties['NODE_EXTRA_CA_CERTS']
if ($old -and $old.Value -ne $pem) {
  Write-Host "Claude Code already trusts another certificate file through NODE_EXTRA_CA_CERTS in $settings."
  Write-Host "Set it to $pem, or add the router's certificate to that file, then run this again."
  exit 1
}
if (Test-Path $settings) { Copy-Item $settings "$settings.bak" -Force }
$s.env | Add-Member -Force -NotePropertyName NODE_EXTRA_CA_CERTS -NotePropertyValue $pem
$s | ConvertTo-Json -Depth 32 | Set-Content -Encoding utf8 $settings

# Running the command again replaces the link instead of failing on "already exists".
claude mcp remove --scope user wrenway *> $null
claude mcp add --transport http --scope user wrenway '{{BASE}}/mcp'
claude mcp login wrenway
