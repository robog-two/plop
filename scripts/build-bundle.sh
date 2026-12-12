#!/bin/sh
# Builds a release Plop.app and a sample Sample.plop under target/m0, and tells
# macOS about the bundle so Finder treats .plop as a package.
#
#   scripts/build-bundle.sh            build and register
#   open target/m0/Plop.app            run
#
# Nothing is installed outside this project folder, except the Launch Services
# record for the bundle.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/target/m0"
app="$out/Plop.app"
sample="$out/Sample.plop"

# On this machine cargo can fail to start because Homebrew's libgit2 wants an
# older libllhttp. Point it at the installed one through a folder under target,
# without changing anything else.
if ! cargo --version >/dev/null 2>&1; then
  shim="$root/target/dyld-shim"
  mkdir -p "$shim"
  for lib in /opt/homebrew/Cellar/llhttp/*/lib/libllhttp.*.dylib; do
    [ -e "$lib" ] && ln -sf "$lib" "$shim/libllhttp.9.4.dylib"
  done
  export DYLD_FALLBACK_LIBRARY_PATH="$shim"
fi

cd "$root"
cargo build --release -p plop-app

rm -rf "$app" "$sample"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$sample/sources"
cp target/release/plop-app "$app/Contents/MacOS/plop-app"
cp crates/plop-app/macos/Info.plist "$app/Contents/Info.plist"
if [ -f crates/plop-app/assets/plop.icns ]; then
  cp crates/plop-app/assets/plop.icns "$app/Contents/Resources/plop.icns"
fi

# The sample document package: a folder with a sources folder inside.
: > "$sample/plop.db"
cp crates/plop-app/sample/document.txt "$sample/sources/notes.txt"
cp crates/plop-app/sample/passages.toml "$sample/sources/passages.txt"
cp -R "$sample" "$app/Contents/Resources/Sample.plop"

codesign --force --sign - "$app" >/dev/null 2>&1 || true

lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$lsregister" -f "$app"

echo "Built $app"
echo "Sample package $sample"
