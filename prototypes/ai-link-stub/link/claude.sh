# PROTOTYPE — links Claude Code on macOS or Linux to the router. Fetched by the copied command only after it has
# checked the router's certificate against the fingerprint shown on the router's page, so this download is trusted.
# Claude Code is told to trust the certificate through NODE_EXTRA_CA_CERTS in its own settings: no admin rights, and
# nothing system-wide changes.
set -eu
pem="$HOME/.wrenway/router.pem"
dir="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
settings="$dir/settings.json"
line="\"NODE_EXTRA_CA_CERTS\": \"$pem\""
mkdir -p "$dir"

if [ ! -s "$settings" ]; then
  printf '{\n  "env": {\n    %s\n  }\n}\n' "$line" > "$settings"
elif grep -q '"NODE_EXTRA_CA_CERTS"' "$settings"; then
  if ! grep -qF "$line" "$settings"; then
    echo "Claude Code already trusts another certificate file through NODE_EXTRA_CA_CERTS in $settings."
    echo "Set it to $pem, or add the router's certificate to that file, then run this again."
    exit 1
  fi
else
  # No JSON tool can be assumed (no jq), so insert the line into the file as Claude Code writes it: pretty-printed.
  # awk, not sed, because macOS sed lacks the GNU extensions. If the layout isn't recognised, change nothing.
  cp "$settings" "$settings.bak"
  if ! awk -v l="$line" '
    !done && /"env"[[:space:]]*:[[:space:]]*\{\}/ { sub(/\{\}/, "{ " l " }"); done = 1 }
    !done && NR == 1 && /^[[:space:]]*\{\}[[:space:]]*$/ { print "{ \"env\": { " l " } }"; done = 1; next }
    { print }
    !done && /"env"[[:space:]]*:[[:space:]]*\{[[:space:]]*$/ { print "    " l ","; done = 1 }
    !done && !has_env && /^[[:space:]]*\{[[:space:]]*$/ { print "  \"env\": { " l " },"; done = 1 }
    END { exit !done }
  ' has_env="$(grep -c '"env"' "$settings.bak" || true)" "$settings.bak" > "$settings"; then
    mv "$settings.bak" "$settings"
    echo "Couldn't add the router's certificate to $settings automatically."
    echo "Add this to its \"env\" section, then run this again: $line"
    exit 1
  fi
fi

# Running the command again replaces the link instead of failing on "already exists".
claude mcp remove --scope user wrenway > /dev/null 2>&1 || true
claude mcp add --transport http --scope user wrenway "{{BASE}}/mcp"
# Run through `curl … | sh`, stdin is the script, so the sign-in needs the terminal back.
claude mcp login wrenway < /dev/tty
