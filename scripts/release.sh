#!/bin/sh
# Builds a universal (Intel and Apple silicon) Plop.app for download outside the
# App Store: signs it with a Developer ID, has Apple notarize it, and zips it
# under target/dist.
#
#   scripts/release.sh                   the whole release
#   scripts/release.sh --skip-notarize   build, sign and zip only
#
# PLOP_SIGN_IDENTITY picks another signing certificate, and
# PLOP_NOTARY_PROFILE another notarytool keychain profile than "plop". The
# profile is stored once with
#
#   xcrun notarytool store-credentials plop
#
# Nothing is installed, and an app already in /Applications is left alone.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
identity="${PLOP_SIGN_IDENTITY:-986BB129201B36DF86E91F0FA513EE838997B801}"
profile="${PLOP_NOTARY_PROFILE:-plop}"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
case "$target_dir" in
  /*) ;;
  *) target_dir="$root/$target_dir" ;;
esac
dist="$target_dir/dist"
stage="$dist/stage"
app="$stage/Plop.app"

fail() {
  echo "release: $1" >&2
  exit 1
}

notarize=yes
case "${1:-}" in
  "") ;;
  --skip-notarize) notarize=no ;;
  *) fail "unknown option $1. The only option is --skip-notarize" ;;
esac

# Check what a long build would otherwise only find out at the end.
security find-identity -v -p codesigning | grep -qF "$identity" ||
  fail "no code signing identity $identity. Set PLOP_SIGN_IDENTITY"
model="$root/models/granite-embedding-small-english-r2"
for file in model.safetensors config.json tokenizer.json; do
  [ -f "$model/$file" ] || fail "$model/$file is missing. Run scripts/fetch-model.sh"
done

PLOP_BUNDLE_OUT="$stage" sh "$root/scripts/build-bundle.sh" --universal

version=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$app/Contents/Info.plist")
final="$dist/Plop-$version.zip"
unnotarized="$dist/Plop-$version-unnotarized.zip"
upload="$dist/Plop-$version-upload.zip"
# A zip from an earlier run must not pass for this build.
rm -f "$final" "$unnotarized" "$upload"

# The app must run on Intel and Apple silicon Macs.
binary="$app/Contents/MacOS/plop-app"
archs=$(lipo -info "$binary")
case "$archs" in
  *x86_64*arm64* | *arm64*x86_64*) ;;
  *) fail "the app is not a universal binary: $archs" ;;
esac

# A library from Homebrew or the like would be missing on other Macs. otool
# lists a fat file with a header line per architecture, so each slice is read
# on its own.
for arch in x86_64 arm64; do
  outside=$(otool -arch "$arch" -L "$binary" | tail -n +2 |
    awk '$1 !~ /^\/(System|usr\/lib)\// { print $1 }')
  [ -z "$outside" ] || fail "the $arch app links to libraries that are not part of macOS: $outside"
done

# codesign rejects Finder information and resource forks.
xattr -cr "$app"
# The hardened runtime with no entitlements. The bundle holds one executable.
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
details=$(codesign --display --verbose=2 "$app" 2>&1)
echo "$details" | grep -q 'flags=.*runtime' || fail "the signature has no hardened runtime"
echo "$details" | grep -q '^Timestamp=' || fail "the signature has no secure timestamp"
echo "Signed $app"

if [ "$notarize" = no ]; then
  ditto -c -k --keepParent "$app" "$unnotarized"
  echo "Not notarized, so other Macs will refuse to open it: $unnotarized"
  exit 0
fi

# Asking for the history is how to tell that the profile is stored and works.
if ! problem=$(xcrun notarytool history --keychain-profile "$profile" 2>&1); then
  echo "$problem" >&2
  fail "the app is built and signed but not notarized, because notarytool cannot use the keychain profile \"$profile\". Store it with: xcrun notarytool store-credentials $profile"
fi

ditto -c -k --keepParent "$app" "$upload"
log="$dist/notarize.log"
# notarytool can succeed even when Apple rejects the app, so read the status.
xcrun notarytool submit "$upload" --keychain-profile "$profile" --wait 2>&1 | tee "$log"
grep -q 'status: Accepted' "$log" ||
  fail "Apple did not accept the app. See why with: xcrun notarytool log SUBMISSION_ID --keychain-profile $profile"
rm -f "$upload"

xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=4 "$app"

ditto -c -k --keepParent "$app" "$final"
shasum -a 256 "$final"
echo "Release is ready: $final"
