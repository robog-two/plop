#!/bin/sh
# Builds the icon Finder shows for .plop documents.
#
# The artwork (crates/plop-app/assets/fileicon.svg) is drawn over Apple's own
# generic document icon, so a Plop document looks like a normal page with the
# mark on it. The mark is 440 points wide, with its top left corner at 292, 274
# on a 1024 point canvas. Every size is drawn from the SVG, never by enlarging a
# smaller picture.
#
# Needs rsvg-convert, python3, magick and iconutil. Writes:
#   crates/plop-app/assets/icon/PlopDocument.icns   the finished icon
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
assets="$root/crates/plop-app/assets"
out="$assets/icon"
generic=/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericDocumentIcon.icns
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

width=440
left=292
top=274

iconutil -c iconset "$generic" -o "$work/apple.iconset"
set="$work/PlopDocument.iconset"
mkdir -p "$set"
for page in "$work"/apple.iconset/*.png; do
  name=$(basename "$page" .png)
  base=${name#icon_}
  base=${base%%x*}
  px=$base
  case $name in *@2x) px=$((base * 2)) ;; esac
  aw=$(python3 -c "print(max(1, round($width * $px / 1024)))")
  lx=$(python3 -c "print(round($left * $px / 1024))")
  ty=$(python3 -c "print(round($top * $px / 1024))")
  rsvg-convert -w "$aw" "$assets/fileicon.svg" -o "$work/art_$px.png"
  magick "$page" "$work/art_$px.png" -geometry "+$lx+$ty" -compose over -composite "$set/$name.png"
  rm "$work/art_$px.png"
done
iconutil -c icns "$set" -o "$out/PlopDocument.icns"
echo "wrote $out/PlopDocument.icns"
