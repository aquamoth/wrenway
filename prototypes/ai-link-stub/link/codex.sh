# PROTOTYPE — links Codex on macOS or Linux to the router. Fetched by the copied command only after it has checked the
# router's certificate against the fingerprint shown on the router's page, so this download is trusted.
# Codex reads SSL_CERT_FILE from ~/.codex/.env. That replaces the system's roots, so it points at a bundle of the
# system's roots plus the router's certificate. No admin rights, and nothing system-wide changes.
set -eu
pem="$HOME/.wrenway/router.pem"
bundle="$HOME/.wrenway/codex-roots.pem"
home="${CODEX_HOME:-$HOME/.codex}"

roots=""
for f in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/ca-bundle.pem /etc/ssl/cert.pem; do
  if [ -s "$f" ]; then roots="$f"; break; fi
done
if [ -z "$roots" ]; then
  echo "Found no file with this computer's root certificates, so Codex can't be pointed at one."
  exit 1
fi
cat "$roots" "$pem" > "$bundle"

mkdir -p "$home"
touch "$home/.env"
grep -v '^SSL_CERT_FILE=' "$home/.env" > "$home/.env.tmp" || true
echo "SSL_CERT_FILE=$bundle" >> "$home/.env.tmp"
mv "$home/.env.tmp" "$home/.env"

codex mcp add wrenway --url "{{BASE}}/mcp" < /dev/tty
