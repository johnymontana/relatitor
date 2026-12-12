//! A tiny world outline for point locators (issue #26).
//!
//! In M1 a geographic point value shows a dot on a small world picture, in a
//! table cell or the inspector. The picture is a 2-degree land mask derived
//! from Natural Earth admin 0 countries (public domain, ADR-0021) by
//! `scripts/derive-land-mask.py`, and embedded from `assets/geo/land-mask.txt`.
//! The full basemap is separate and arrives in M2 (`docs/design/basemap.md`).
//!
//! The mask is an equirectangular grid: column 0 starts at longitude -180, row
//! 0 at latitude 90. [`locate`] places a point on the same grid as fractions,
//! so a drawing of any size can put the dot over the land.

use std::sync::OnceLock;

use crate::result::Point;

/// The embedded mask, as `scripts/derive-land-mask.py` wrote it.
const LAND_MASK: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/geo/land-mask.txt"
));

/// Land and sea cells on a longitude and latitude grid, north row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandMask {
    width: usize,
    height: usize,
    /// One bit per cell, row by row, `width` bits a row.
    bits: Vec<u64>,
    /// The comment lines at the top of the file, without their `#`.
    header: Vec<String>,
}

/// The embedded mask, read once.
pub fn land_mask() -> &'static LandMask {
    static MASK: OnceLock<LandMask> = OnceLock::new();
    MASK.get_or_init(|| LandMask::parse(LAND_MASK).expect("the embedded land mask is valid"))
}

impl LandMask {
    /// Reads the text form: `#` comment lines, then one line of hexadecimal
    /// digits per row, the first column in the highest bit. Every row must have
    /// the same number of digits. Carriage returns are ignored.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut header = Vec::new();
        let mut rows: Vec<&str> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if let Some(comment) = line.strip_prefix('#') {
                header.push(comment.trim().to_owned());
            } else if !line.is_empty() {
                rows.push(line);
            }
        }
        let digits = rows.first().map_or(0, |row| row.len());
        if rows.is_empty() || digits == 0 {
            return Err("the land mask has no rows".into());
        }
        let width = digits * 4;
        let height = rows.len();
        let mut bits = vec![0u64; (width * height).div_ceil(64)];
        for (row, line) in rows.iter().enumerate() {
            if line.len() != digits {
                return Err(format!("row {row} has {} digits, not {digits}", line.len()));
            }
            for (i, c) in line.chars().enumerate() {
                let nibble = c
                    .to_digit(16)
                    .ok_or_else(|| format!("row {row} has {c:?}, not a hexadecimal digit"))?;
                for b in 0..4 {
                    if nibble & (8 >> b) != 0 {
                        let index = row * width + i * 4 + b;
                        bits[index / 64] |= 1 << (index % 64);
                    }
                }
            }
        }
        Ok(Self {
            width,
            height,
            bits,
            header,
        })
    }

    /// Columns, west to east.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Rows, north to south.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The comment lines at the top of the file: the first names the source and
    /// its version.
    pub fn header(&self) -> &[String] {
        &self.header
    }

    /// Whether the cell is land. Cells outside the grid are sea.
    pub fn is_land(&self, col: usize, row: usize) -> bool {
        if col >= self.width || row >= self.height {
            return false;
        }
        let index = row * self.width + col;
        self.bits[index / 64] & (1 << (index % 64)) != 0
    }

    /// The runs of land in `row`, as `(first column, number of columns)`, west to
    /// east, so a drawing paints one rectangle per run rather than per cell.
    pub fn runs(&self, row: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut col = 0;
        std::iter::from_fn(move || {
            while col < self.width && !self.is_land(col, row) {
                col += 1;
            }
            if col >= self.width {
                return None;
            }
            let start = col;
            while col < self.width && self.is_land(col, row) {
                col += 1;
            }
            Some((start, col - start))
        })
    }

    /// A coarser mask for a small picture: each `factor` by `factor` block of
    /// cells becomes one cell, land when at least half the block is land.
    /// Blocks cut off at the east or south edge count only the cells they have.
    pub fn coarse(&self, factor: usize) -> LandMask {
        let factor = factor.max(1);
        let width = self.width.div_ceil(factor);
        let height = self.height.div_ceil(factor);
        let mut bits = vec![0u64; (width * height).div_ceil(64)];
        for row in 0..height {
            for col in 0..width {
                let (mut land, mut cells) = (0, 0);
                for r in row * factor..((row + 1) * factor).min(self.height) {
                    for c in col * factor..((col + 1) * factor).min(self.width) {
                        cells += 1;
                        land += usize::from(self.is_land(c, r));
                    }
                }
                if land * 2 >= cells {
                    let index = row * width + col;
                    bits[index / 64] |= 1 << (index % 64);
                }
            }
        }
        LandMask {
            width,
            height,
            bits,
            header: self.header.clone(),
        }
    }

    /// The number of land cells.
    pub fn land_cells(&self) -> usize {
        self.bits
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }
}

/// Where a geographic point falls on an equirectangular world, as fractions of
/// the width (west to east) and height (north to south), each in `0..=1`. The
/// longitude is wrapped into -180..180 and the latitude clamped to -90..90.
/// `None` for a point that is not geographic or not finite.
pub fn locate(point: &Point) -> Option<(f32, f32)> {
    if !point.is_geographic() || !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let lon = (point.x + 180.).rem_euclid(360.) - 180.;
    let lat = point.y.clamp(-90., 90.);
    let x = (lon + 180.) / 360.;
    let y = (90. - lat) / 180.;
    Some((x as f32, y as f32))
}

/// The mask cell a geographic point falls in, as `(column, row)`.
pub fn cell(mask: &LandMask, point: &Point) -> Option<(usize, usize)> {
    let (x, y) = locate(point)?;
    let col = ((x * mask.width() as f32) as usize).min(mask.width() - 1);
    let row = ((y * mask.height() as f32) as usize).min(mask.height() - 1);
    Some((col, row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wgs84(lon: f64, lat: f64) -> Point {
        Point {
            srid: Point::SRID_WGS84,
            x: lon,
            y: lat,
            z: None,
        }
    }

    fn is_land(lon: f64, lat: f64) -> bool {
        let mask = land_mask();
        let (col, row) = cell(mask, &wgs84(lon, lat)).expect("geographic");
        mask.is_land(col, row)
    }

    #[test]
    fn the_embedded_file_is_180_by_90_and_names_its_source() {
        let mask = land_mask();
        assert_eq!((mask.width(), mask.height()), (180, 90));
        let first = &mask.header()[0];
        assert!(
            first.starts_with("Natural Earth 1:10m admin 0 countries"),
            "{first}"
        );
        // Roughly 29% of the Earth's surface is land; on a plate carrée grid the
        // polar rows count as much as the equator, and Antarctica fills them.
        let share = mask.land_cells() as f64 / (180. * 90.);
        assert!((0.25..0.45).contains(&share), "{share}");
    }

    #[test]
    fn cities_are_land_and_oceans_are_sea() {
        assert!(is_land(-9.1393, 38.7223), "Lisbon");
        assert!(is_land(139.6917, 35.6895), "Tokyo");
        assert!(is_land(-58.38, -34.6), "Buenos Aires");
        assert!(is_land(151.2, -33.87), "Sydney");
        assert!(!is_land(-35.0, 30.0), "mid-Atlantic");
        assert!(!is_land(-150.0, 0.0), "mid-Pacific");
        assert!(!is_land(80.0, -20.0), "Indian Ocean");
    }

    #[test]
    fn the_poles_clamp_and_longitudes_wrap() {
        assert_eq!(locate(&wgs84(0., 120.)), Some((0.5, 0.)));
        assert_eq!(locate(&wgs84(0., -95.)), Some((0.5, 1.)));
        assert!(is_land(0., -90.), "the south pole is Antarctica");
        let (x, _) = locate(&wgs84(190., 0.)).expect("geographic");
        assert!((x - locate(&wgs84(-170., 0.)).unwrap().0).abs() < 1e-6);
        assert_eq!(locate(&wgs84(-180., 0.)), Some((0., 0.5)));
        let mask = land_mask();
        assert_eq!(cell(mask, &wgs84(179.999, -89.999)), Some((179, 89)));
    }

    #[test]
    fn cartesian_and_non_finite_points_have_no_place() {
        let cartesian = Point {
            srid: Point::SRID_CARTESIAN,
            x: 1.,
            y: 2.,
            z: None,
        };
        assert_eq!(locate(&cartesian), None);
        assert_eq!(locate(&wgs84(f64::NAN, 0.)), None);
        let tall = Point {
            srid: Point::SRID_WGS84_3D,
            z: Some(100.),
            ..wgs84(-9.1, 38.7)
        };
        assert!(locate(&tall).is_some());
    }

    #[test]
    fn runs_cover_exactly_the_land_cells() {
        let mask = land_mask();
        for row in 0..mask.height() {
            let mut from_runs = vec![false; mask.width()];
            for (start, len) in mask.runs(row) {
                assert!(len > 0);
                for flag in &mut from_runs[start..start + len] {
                    *flag = true;
                }
            }
            for (col, flag) in from_runs.iter().enumerate() {
                assert_eq!(*flag, mask.is_land(col, row), "row {row} col {col}");
            }
        }
        // The southernmost row is all Antarctica: one run.
        assert_eq!(mask.runs(89).collect::<Vec<_>>(), [(0, 180)]);
    }

    #[test]
    fn a_coarse_mask_keeps_the_continents() {
        let thumb = land_mask().coarse(5);
        assert_eq!((thumb.width(), thumb.height()), (36, 18));
        let land_at = |lon: f64, lat: f64| {
            let (col, row) = cell(&thumb, &wgs84(lon, lat)).expect("geographic");
            thumb.is_land(col, row)
        };
        assert!(land_at(100., 55.), "Siberia");
        assert!(land_at(20., 5.), "central Africa");
        assert!(!land_at(-150., 0.), "mid-Pacific");
        assert_eq!(land_mask().coarse(1), *land_mask());
        let small = LandMask::parse("c\n0\n").expect("valid").coarse(3);
        assert_eq!((small.width(), small.height()), (2, 1));
        // Block 0 holds columns 0 to 2 of both rows: two of six cells are land.
        assert!(!small.is_land(0, 0));
    }

    #[test]
    fn parse_reads_bits_high_first_and_refuses_bad_text() {
        let mask = LandMask::parse("# test\r\n8\r\n1\r\n").expect("valid");
        assert_eq!((mask.width(), mask.height()), (4, 2));
        assert!(mask.is_land(0, 0) && !mask.is_land(3, 0));
        assert!(mask.is_land(3, 1) && !mask.is_land(0, 1));
        assert!(!mask.is_land(9, 9));
        assert!(LandMask::parse("# nothing\n").is_err());
        assert!(LandMask::parse("8\n10\n").is_err());
        assert!(LandMask::parse("g\n").is_err());
    }
}
