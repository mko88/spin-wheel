#!/usr/bin/env bash
# Draws spin-wheel.ico and spin-wheel.png from the two SVG files. Run it in the
# dev container after changing them, and commit the result.
set -euo pipefail
cd "$(dirname "$0")"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

render() { # render <svg> <size>
	convert -background none -size 1024x1024 "$1" -resize "$2x$2" -strip "PNG32:$tmp/$2.png"
}

for size in 16 20 24 32 40; do
	render small.svg "$size"
done
for size in 48 64 256; do
	render large.svg "$size"
done
convert "$tmp"/{16,20,24,32,40,48,64,256}.png -quality 95 spin-wheel.ico
cp "$tmp/256.png" spin-wheel.png
