#!/usr/bin/env python3
"""Derive the point locator's land mask from Natural Earth admin 0 countries.

Usage:

    python3 -I scripts/derive-land-mask.py <folder> assets/geo/land-mask.txt

<folder> holds the unpacked Natural Earth 1:10m admin 0 countries shapefile
(`ne_10m_admin_0_countries.shp` and its `.VERSION.txt`). The script reads only
those two files, as data, and uses the standard library alone.

The mask is a grid of 2-degree cells: 180 columns from longitude -180 eastwards
and 90 rows from latitude 90 southwards. A cell is land when its centre lies
inside a country polygon, by the even-odd rule over every ring of the country,
so holes (lakes, enclaves) stay out. Each row is written as 45 hexadecimal
digits, 180 bits, the first column in the highest bit of the first digit.

Running it twice on the same input writes the same bytes.
"""

import math
import re
import struct
import sys
from pathlib import Path

COLUMNS = 180
ROWS = 90
CELL_DEGREES = 2.0
SHAPEFILE = "ne_10m_admin_0_countries.shp"
VERSION_FILE = "ne_10m_admin_0_countries.VERSION.txt"
# Polygon, PolygonZ and PolygonM all start with the same x and y layout.
POLYGON_TYPES = (5, 15, 25)


def fail(message):
    sys.stderr.write("derive-land-mask: " + message + "\n")
    sys.exit(1)


def read_version(folder):
    path = folder / VERSION_FILE
    try:
        text = path.read_bytes()[:64].decode("ascii").strip()
    except (OSError, UnicodeDecodeError) as err:
        fail("cannot read " + str(path) + ": " + str(err))
    if not re.fullmatch(r"[0-9][0-9.]*", text):
        fail("unexpected version text in " + VERSION_FILE)
    return text


def read_rings(path):
    """Yields each polygon record as a list of rings, each a list of (x, y)."""
    data = path.read_bytes()
    if len(data) < 100:
        fail("the shapefile is shorter than its header")
    file_code = struct.unpack_from(">i", data, 0)[0]
    if file_code != 9994:
        fail("not a shapefile (file code %d)" % file_code)
    offset = 100
    while offset + 8 <= len(data):
        _number, words = struct.unpack_from(">ii", data, offset)
        offset += 8
        length = words * 2
        if length < 4 or offset + length > len(data):
            fail("a record runs past the end of the file")
        record = memoryview(data)[offset : offset + length]
        offset += length
        shape_type = struct.unpack_from("<i", record, 0)[0]
        if shape_type == 0:
            continue
        if shape_type not in POLYGON_TYPES:
            fail("unexpected shape type %d" % shape_type)
        if length < 44:
            fail("a polygon record is too short")
        parts_count, points_count = struct.unpack_from("<ii", record, 36)
        parts_at = 44
        points_at = parts_at + 4 * parts_count
        if parts_count < 1 or points_count < 0 or points_at + 16 * points_count > length:
            fail("a polygon record has inconsistent counts")
        parts = list(struct.unpack_from("<%di" % parts_count, record, parts_at))
        coords = struct.unpack_from("<%dd" % (2 * points_count), record, points_at)
        bounds = parts[1:] + [points_count]
        rings = []
        for start, end in zip(parts, bounds):
            if not 0 <= start <= end <= points_count:
                fail("a polygon part is out of range")
            ring = [(coords[2 * i], coords[2 * i + 1]) for i in range(start, end)]
            if len(ring) >= 3:
                rings.append(ring)
        yield rings


def row_centre(row):
    return 90.0 - CELL_DEGREES * (row + 0.5)


def mark_record(rings, mask):
    """Sets the cells whose centre lies inside the record (even-odd rule)."""
    crossings = {}
    for ring in rings:
        previous = ring[-1]
        for point in ring:
            (x1, y1), (x2, y2) = previous, point
            previous = point
            if y1 == y2:
                continue
            low, high = min(y1, y2), max(y1, y2)
            first = max(0, math.ceil((90.0 - high) / CELL_DEGREES - 0.5))
            last = min(ROWS - 1, math.floor((90.0 - low) / CELL_DEGREES - 0.5))
            for row in range(first, last + 1):
                y = row_centre(row)
                if (y1 > y) != (y2 > y):
                    x = x1 + (y - y1) * (x2 - x1) / (y2 - y1)
                    crossings.setdefault(row, []).append(x)
    for row, xs in crossings.items():
        xs.sort()
        for west, east in zip(xs[0::2], xs[1::2]):
            # Columns whose centre lon = -180 + 2 * (col + 0.5) is in [west, east).
            first = max(0, math.ceil((west + 180.0) / CELL_DEGREES - 0.5))
            last = min(COLUMNS - 1, math.ceil((east + 180.0) / CELL_DEGREES - 0.5) - 1)
            for col in range(first, last + 1):
                mask[row][col] = True


def main(argv):
    if len(argv) != 3:
        fail("usage: derive-land-mask.py <natural-earth-folder> <output-file>")
    folder, output = Path(argv[1]), Path(argv[2])
    version = read_version(folder)
    mask = [[False] * COLUMNS for _ in range(ROWS)]
    records = 0
    for rings in read_rings(folder / SHAPEFILE):
        mark_record(rings, mask)
        records += 1
    lines = [
        "# Natural Earth 1:10m admin 0 countries %s, 2-degree land mask, "
        "derived by scripts/derive-land-mask.py" % version,
        "# %d columns from longitude -180 east, %d rows from latitude 90 south; "
        "one bit per cell, first column in the high bit" % (COLUMNS, ROWS),
    ]
    for row in mask:
        value = 0
        for land in row:
            value = (value << 1) | int(land)
        lines.append("%045x" % value)
    output.write_text("\n".join(lines) + "\n", encoding="ascii", newline="\n")
    land = sum(sum(row) for row in mask)
    sys.stdout.write(
        "%d records, %d of %d cells are land, wrote %s\n"
        % (records, land, COLUMNS * ROWS, output)
    )


if __name__ == "__main__":
    main(sys.argv)
