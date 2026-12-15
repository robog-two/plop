#!/bin/sh
# Builds a release Plop.app and a sample Sample.plop under target/m0, and tells
# macOS about the bundle so Finder treats .plop as a package.
#
#   scripts/build-bundle.sh                 build and register
#   scripts/build-bundle.sh --no-register   build only
#   scripts/build-bundle.sh --universal     one binary for Intel and Apple silicon
#                                           Macs, built for both targets and
#                                           joined with lipo. Implies --no-register.
#                                           release.sh uses this.
#
# PLOP_BUNDLE_OUT names another folder to build into.
#   open target/m0/Plop.app            run
#
# Nothing is installed outside this project folder, except the Launch Services
# record for the bundle.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
target_dir="${CARGO_TARGET_DIR:-$root/target}"
out="${PLOP_BUNDLE_OUT:-$target_dir/m0}"
app="$out/Plop.app"
sample="$out/Sample.plop"

# Reads one string from strings/en.toml, given its section and key. Every word
# the bundle shows comes from that file.
string_for() {
  awk -v section="$1" -v key="$2" '
    /^\[/ { current = $0; gsub(/[\[\]]/, "", current); next }
    current == section && $1 == key {
      value = $0; sub(/^[^=]*= *"/, "", value); sub(/" *$/, "", value); print value; found = 1; exit
    }
    END { if (!found) exit 1 }
  ' "$root/crates/plop-app/strings/en.toml"
}

# Writes Info.plist with the names filled in from the strings file.
write_plist() {
  app_name=$(string_for app name) || { echo "app.name is missing from en.toml" >&2; exit 1; }
  type_name=$(string_for document type_name) || { echo "document.type_name is missing from en.toml" >&2; exit 1; }
  sed -e "s/@APP_NAME@/$app_name/g" -e "s/@DOCUMENT_TYPE_NAME@/$type_name/g" \
    -e "s/@BUILD_NUMBER@/$(date +%s)/g" \
    "$root/crates/plop-app/macos/Info.plist" > "$1"
  if grep -q '@[A-Z_]*@' "$1"; then echo "Info.plist still has a placeholder" >&2; exit 1; fi
}

# scripts/build-bundle.sh --plist FILE writes only the Info.plist, for the tests.
if [ "${1:-}" = "--plist" ]; then
  write_plist "$2"
  exit 0
fi

# Both icons are built by scripts/make-icon.sh and scripts/make-file-icon.sh.
for icon in Plop PlopDocument; do
  if [ ! -f "$root/crates/plop-app/assets/icon/$icon.icns" ]; then
    echo "crates/plop-app/assets/icon/$icon.icns is missing, so the bundle was not built" >&2
    exit 1
  fi
done

register=yes
universal=no
for option in "$@"; do
  case "$option" in
    --no-register) register=no ;;
    --universal) universal=yes; register=no ;;
    *) echo "unknown option $option. The options are --no-register and --universal" >&2; exit 1 ;;
  esac
done

. "$root/scripts/cargo-env.sh"

cd "$root"
if [ "$universal" = yes ]; then
  # Both Rust targets must be installed, which `rustup target add` does. The
  # check looks in the toolchain, so it needs no network.
  sysroot=$("${RUSTC:-rustc}" --print sysroot)
  for triple in x86_64-apple-darwin aarch64-apple-darwin; do
    [ -d "$sysroot/lib/rustlib/$triple" ] || {
      echo "The Rust target $triple is not installed. Run: rustup target add x86_64-apple-darwin aarch64-apple-darwin" >&2
      exit 1
    }
    "$cargo_bin" build --release -p plop-app --target "$triple"
  done
  binary="$target_dir/plop-app-universal"
  rm -f "$binary"
  lipo -create -output "$binary" \
    "$target_dir/x86_64-apple-darwin/release/plop-app" \
    "$target_dir/aarch64-apple-darwin/release/plop-app"
  archs=$(lipo -info "$binary")
  case "$archs" in
    *x86_64*arm64* | *arm64*x86_64*) echo "$archs" ;;
    *) echo "the universal binary is missing an architecture: $archs" >&2; exit 1 ;;
  esac
else
  "$cargo_bin" build --release -p plop-app
  binary="$target_dir/release/plop-app"
fi

rm -rf "$app" "$sample"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$sample/sources"
cp "$binary" "$app/Contents/MacOS/plop-app"
write_plist "$app/Contents/Info.plist"
cp crates/plop-app/assets/icon/Plop.icns "$app/Contents/Resources/Plop.icns"
cp crates/plop-app/assets/icon/PlopDocument.icns "$app/Contents/Resources/PlopDocument.icns"

# The embedding model, which the app looks for in Resources/models first. It is
# fetched by scripts/fetch-model.sh into models/ and is not in git.
model=models/granite-embedding-small-english-r2
if [ -f "$model/model.safetensors" ] && [ -f "$model/config.json" ] && [ -f "$model/tokenizer.json" ]; then
  mkdir -p "$app/Contents/Resources/models"
  cp -Rc "$model" "$app/Contents/Resources/models/" 2>/dev/null || cp -R "$model" "$app/Contents/Resources/models/"
else
  echo "No model in $model, so the app will not find related passages. Run scripts/fetch-model.sh" >&2
fi

# The licenses of everything built into the app, and of the model.
"$root/scripts/make-notices.sh" "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt"

# The sample document package: a folder with a sources folder inside.
: > "$sample/plop.db"
cp crates/plop-app/sample/document.txt "$sample/sources/notes.txt"
cp crates/plop-app/sample/passages.toml "$sample/sources/passages.txt"
cp -R "$sample" "$app/Contents/Resources/Sample.plop"

codesign --force --sign - "$app" >/dev/null 2>&1 || true

if [ "$register" = no ]; then
  echo "Built $app"
  exit 0
fi

lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
# Launch Services keeps the first definition of our document type that it saw for a
# bundle id and version, so an older copy with the same id (and no document icon)
# can keep the plain icon alive. The icon service also caches a plain icon per type
# id, and that cache outlives re-registering, so the type id app.plop.package is
# new: the earlier id app.plop.document stayed plain in Finder. Each build has a
# rising CFBundleVersion, and older registered copies of this bundle id are
# unregistered here. Unregistering is best effort (a copy that was never
# registered makes lsregister fail), so it must not stop the script under set -e.
new_version=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$app/Contents/Info.plist")
bundle_id=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$app/Contents/Info.plist")
mdfind "kMDItemCFBundleIdentifier == '$bundle_id'" | while IFS= read -r other; do
  [ "$other" = "$PWD/$app" ] || [ "$other" = "$app" ] && continue
  old_version=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$other/Contents/Info.plist" 2>/dev/null || echo 0)
  if [ "$old_version" -lt "$new_version" ] 2>/dev/null; then "$lsregister" -u "$other" >/dev/null 2>&1 || true; fi
done
"$lsregister" -f "$app"

echo "Built $app"
echo "Sample package $sample"
