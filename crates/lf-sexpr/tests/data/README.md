# Fixtures

Boards copied unchanged from KiCad's `qa/data/pcbnew/` at the pin `2608f6001b` (`vendor/kicad`). All three are in the current format (`(version N)` of 20260206 or later) and are KiCad-saved, so writing the parsed tree back through the prettifier must reproduce each file byte for byte. They are GPL like the rest of the project.

- `teardrop_close_via.kicad_pcb`: small board with a via and a teardrop. It was edited by hand after the save: its via and segment come before the board outline, where KiCad writes them after it.
- `teardrop_spike.kicad_pcb`: footprint with `property` fields, zone polygons and `xy` runs.
- `issue25521_zone_names.kicad_pcb`: long `xy` runs that hit the column limit, and several zones.

Prettifier cases from `qa/data/pcbnew/prettifier/` (each input with its `_formatted` golden) and library tables from `qa/data/libraries/`, copied unchanged.
