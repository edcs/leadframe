#!/bin/sh
# Stands in for kicad-cli in tests: answers `version` and leaves the file given to
# `pcb upgrade --force` unchanged.
if [ "$1" = "version" ]; then
  echo "fake-kicad-cli 0.0.0"
  exit 0
fi
if [ "$1" = "pcb" ] && [ "$2" = "upgrade" ] && [ "$3" = "--force" ] && [ -f "$4" ]; then
  exit 0
fi
echo "unexpected arguments: $*" >&2
exit 2
