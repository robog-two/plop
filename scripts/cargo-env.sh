# Sourced, not run, by the scripts that call cargo. Needs $root. Sets $cargo_bin,
# which is $CARGO when that is set.
#
# On this machine cargo can fail to start because Homebrew's libgit2 wants an
# older libllhttp. Point it at the installed one through a folder under target,
# without changing anything else. macOS drops DYLD variables whenever /bin/sh
# starts, so each script has to do this itself.
cargo_bin=${CARGO:-cargo}
if ! "$cargo_bin" --version >/dev/null 2>&1; then
  shim="$root/target/dyld-shim"
  mkdir -p "$shim"
  for lib in /opt/homebrew/Cellar/llhttp/*/lib/libllhttp.*.dylib; do
    [ -e "$lib" ] && ln -sf "$lib" "$shim/libllhttp.9.4.dylib"
  done
  export DYLD_FALLBACK_LIBRARY_PATH="$shim"
fi
