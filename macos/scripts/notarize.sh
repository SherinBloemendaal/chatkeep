#!/usr/bin/env bash
# Has Apple notarize build/Chatkeep.app or a disk image and staples the ticket to it, so it opens
# without a warning, also offline. The file must be signed with a Developer ID first
# (SIGN_IDENTITY in build-app.sh; codesign for a disk image).
#
#   scripts/notarize.sh build/Chatkeep.app
#   scripts/notarize.sh build/Chatkeep-1.2.0.dmg
#
# Needs the team's App Store Connect API key: APPLE_API_KEY (its key ID), APPLE_API_ISSUER (the
# issuer ID) and APPLE_API_KEY_PATH (the path of its .p8 file).
set -euo pipefail

target="${1:-}"
[ -n "$target" ] && [ -e "$target" ] || { echo "notarize: give the app or the disk image to notarize" >&2; exit 64; }
for name in APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH; do
    [ -n "${!name:-}" ] || { echo "notarize: $name is not set" >&2; exit 1; }
done
[ -f "$APPLE_API_KEY_PATH" ] || { echo "notarize: APPLE_API_KEY_PATH names no file" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Apple takes an archive or a disk image, not a folder: an app goes up as a zip that keeps its
# symlinks and extended attributes.
upload="$target"
case "$target" in
    *.app)
        upload="$work/$(basename "$target" .app).zip"
        ditto -c -k --keepParent "$target" "$upload"
        ;;
esac

credentials=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
result="$work/result.json"
xcrun notarytool submit "$upload" "${credentials[@]}" --wait --output-format json > "$result" || true
status="$(plutil -extract status raw -o - "$result" 2>/dev/null || true)"
id="$(plutil -extract id raw -o - "$result" 2>/dev/null || true)"
echo "notarize: $(basename "$target"): ${status:-no answer} (${id:-no id})"
if [ "$status" != "Accepted" ]; then
    # Apple's own list of what it refused, per file.
    if [ -n "$id" ]; then
        xcrun notarytool log "$id" "${credentials[@]}" >&2 || true
    fi
    echo "notarize: Apple did not accept $(basename "$target")" >&2
    exit 1
fi

xcrun stapler staple "$target"
xcrun stapler validate "$target"
