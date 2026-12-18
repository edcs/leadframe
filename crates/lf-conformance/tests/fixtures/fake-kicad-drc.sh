#!/bin/sh
# Stands in for `kicad-cli pcb drc` in tests. It is called through a link, and the files beside the
# link say what it does: `version` is what it answers to `version`, `report.json` is the report it
# writes and `status` is how it ends. `calls` and `seen/` are what it was given.
here=$(dirname "$0")
if [ "$1" = "version" ]; then
  cat "$here/version"
  exit 0
fi
[ "$1 $2" = "pcb drc" ] || exit 2
echo "$*" >> "$here/calls"
while [ $# -gt 1 ]; do
  [ "$1" = "--output" ] && output=$2
  shift
done
echo "$1" > "$here/board"
rm -rf "$here/seen"
cp -r "$(dirname "$1")" "$here/seen"
[ -f "$here/report.json" ] && cp "$here/report.json" "$output"
exit "$(cat "$here/status")"
