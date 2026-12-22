#!/bin/bash
# Rewrites LICENSES.md from the libraries that end up inside the app.
set -euo pipefail
cd "$(dirname "$0")/.."
. ./env.sh
{
  echo "# Licenses"; echo; echo "Sotto is built with these open source libraries."
  cargo tree --target aarch64-apple-darwin -e normal --prefix none --no-dedupe -f '{p}|{l}' |
    sed 's/ (.*)|/|/; s/ (\*)$//' | grep -v '^sotto ' | sort -u | while IFS='|' read -r pkg license; do
      name=${pkg% v*}; dir=$(echo .tools/cargo/registry/src/*/"$name-${pkg##* v}")
      echo; echo "## $pkg ($license)"
      f=$(ls "$dir"/LICENSE-MIT* "$dir"/LICENSE "$dir"/LICENSE.* "$dir"/LICENCE* "$dir"/LICENSE* 2>/dev/null | head -1 || true)
      [ -n "$f" ] && { echo; echo '```'; cat "$f"; echo; echo '```'; }
      [ -f "$dir/THIRD-PARTY-LICENSES.md" ] && { echo; cat "$dir/THIRD-PARTY-LICENSES.md"; }
      true
  done
} > LICENSES.md
