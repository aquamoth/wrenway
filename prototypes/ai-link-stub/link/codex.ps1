# PROTOTYPE — links Codex on Windows to the router. Fetched by the copied command only after it has checked the
# router's certificate against the fingerprint shown on the router's page, so this download is trusted.
# Codex reads SSL_CERT_FILE from ~/.codex/.env. That replaces the system's roots, so it points at a bundle of
# Windows' trusted roots, exported as PEM, plus the router's certificate. No admin rights, nothing system-wide changes.
$ErrorActionPreference = 'Stop'
$pem = Join-Path $HOME '.wrenway\router.pem'
$bundle = Join-Path $HOME '.wrenway\codex-roots.pem'
$codexHome = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $HOME '.codex' }

$out = New-Object System.Text.StringBuilder
foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\CurrentUser\Root') {
  foreach ($c in Get-ChildItem $store) {
    $b64 = [Convert]::ToBase64String($c.RawData, 'InsertLineBreaks')
    [void]$out.Append("-----BEGIN CERTIFICATE-----`n$b64`n-----END CERTIFICATE-----`n")
  }
}
[void]$out.Append((Get-Content -Raw $pem))
[IO.File]::WriteAllText($bundle, $out.ToString())

New-Item -ItemType Directory -Force -Path $codexHome | Out-Null
$envFile = Join-Path $codexHome '.env'
$lines = if (Test-Path $envFile) { Get-Content $envFile | Where-Object { $_ -notmatch '^SSL_CERT_FILE=' } } else { @() }
$lines += "SSL_CERT_FILE=$bundle"
Set-Content -Encoding ascii $envFile $lines

codex mcp add wrenway --url '{{BASE}}/mcp'
