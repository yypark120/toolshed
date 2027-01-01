#!/bin/zsh
# Draw-in test harness: renders symbols the way the app does, extracts their strokes with the
# app's own StrokeExtractor, and writes a PNG of frames.
#   Support/StrokeHarness/run.sh [--hi] name...        one strip per symbol (--hi: red = not drawn yet)
#   Support/StrokeHarness/run.sh --plot name...       each stroke drawn in its own color, numbered
#   Support/StrokeHarness/run.sh --all                 every catalog symbol that isn't native, in pages
# Output goes to build/strokes/ (OUT=file.png overrides for a single run).
set -e
cd "$(dirname "$0")/../.."
out=build/strokes
mkdir -p $out
swiftc -O -o $out/skt Sources/Toolshed/Components/SymbolStrokes.swift Support/StrokeHarness/main.swift
if [[ "$1" == "--all" ]]; then
  python3 -c "
import json,glob,re
s=set()
for f in glob.glob('../Catalog/*.json'):
    d=json.load(open(f)); tools=d if isinstance(d,list) else d.get('tools',[])
    for t in tools: s.add(t['symbol'])
src=open('Sources/Toolshed/Components/DrawnSymbol.swift').read()
native=set(re.findall(r'\"([a-z0-9.]+)\"', src[src.index('nativeDraw'):src.index(']', src.index('nativeDraw'))]))
print('\n'.join(sorted(s-native)))" > $out/names.txt
  rm -f $out/page*(N)
  split -l 13 $out/names.txt $out/page
  for f in $out/page??; do OUT=$f.png $out/skt $(cat $f) > /dev/null; done
  ls $out/page*.png
else
  OUT=${OUT:-$out/strip.png} $out/skt "$@"
fi
