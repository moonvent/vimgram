#!/usr/bin/env sh
# Fetch the prebuilt ntgcalls (the media side of voice calls) into
# vendor/ntgcalls. vimgram loads it only when a call starts, so it runs
# without it; calls then say to run this script.
set -eu
NTGCALLS=3.0.7
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=linux-x86_64 ;;
  Linux-aarch64) platform=linux-arm64 ;;
  *) echo "no prebuilt ntgcalls for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
cd "$(dirname "$0")/.."
rm -rf vendor/ntgcalls && mkdir -p vendor/ntgcalls
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fL -o "$tmp/ntgcalls.zip" \
  "https://github.com/pytgcalls/ntgcalls/releases/download/v$NTGCALLS/ntgcalls.$platform-shared_libs.zip"
unzip -q "$tmp/ntgcalls.zip" -d vendor/ntgcalls
echo "ntgcalls $NTGCALLS installed into vendor/ntgcalls"
