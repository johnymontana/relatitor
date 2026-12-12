//! Renders the app icon into a macOS iconset (issue #38, ADR-0044).
//!
//! ```sh
//! cargo run -p relatitor --example app_icon --locked -- assets/brand/relate-app-icon.svg dist/AppIcon.iconset
//! iconutil -c icns dist/AppIcon.iconset -o dist/AppIcon.icns
//! ```
//!
//! `scripts/package-macos.sh` runs both steps. The SVG master is only scaled to
//! each size: no recolour, no padding, no other change (`assets/brand/README.md`).
//! Nothing this writes is committed.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use resvg::{tiny_skia, usvg};

/// One PNG of a macOS iconset: its file name and its size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IconFile {
    name: &'static str,
    pixels: u32,
}

/// The files `iconutil -c icns` expects in an iconset: 16, 32, 128, 256 and 512
/// points, each at 1x and 2x.
const ICONSET: [IconFile; 10] = [
    IconFile {
        name: "icon_16x16.png",
        pixels: 16,
    },
    IconFile {
        name: "icon_16x16@2x.png",
        pixels: 32,
    },
    IconFile {
        name: "icon_32x32.png",
        pixels: 32,
    },
    IconFile {
        name: "icon_32x32@2x.png",
        pixels: 64,
    },
    IconFile {
        name: "icon_128x128.png",
        pixels: 128,
    },
    IconFile {
        name: "icon_128x128@2x.png",
        pixels: 256,
    },
    IconFile {
        name: "icon_256x256.png",
        pixels: 256,
    },
    IconFile {
        name: "icon_256x256@2x.png",
        pixels: 512,
    },
    IconFile {
        name: "icon_512x512.png",
        pixels: 512,
    },
    IconFile {
        name: "icon_512x512@2x.png",
        pixels: 1024,
    },
];

const USAGE: &str = "usage: app_icon <icon.svg> <out.iconset>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [svg, out] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match render_iconset(Path::new(svg), Path::new(out)) {
        Ok(written) => {
            for path in written {
                println!("wrote {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("app_icon: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Renders `svg` at every size of [`ICONSET`] into the folder `out`, which is
/// created if missing. Returns the files written.
fn render_iconset(svg: &Path, out: &Path) -> Result<Vec<PathBuf>, String> {
    let data = std::fs::read(svg).map_err(|err| format!("cannot read {}: {err}", svg.display()))?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default())
        .map_err(|err| format!("cannot parse {}: {err}", svg.display()))?;
    std::fs::create_dir_all(out)
        .map_err(|err| format!("cannot create {}: {err}", out.display()))?;
    ICONSET
        .iter()
        .map(|file| {
            let pixmap = render(&tree, file.pixels)?;
            let path = out.join(file.name);
            pixmap
                .save_png(&path)
                .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
            Ok(path)
        })
        .collect()
}

/// The whole SVG scaled uniformly to a square of `pixels`, nothing else changed.
fn render(tree: &usvg::Tree, pixels: u32) -> Result<tiny_skia::Pixmap, String> {
    let mut pixmap = tiny_skia::Pixmap::new(pixels, pixels)
        .ok_or_else(|| format!("cannot make a {pixels} px image"))?;
    let size = tree.size();
    let scale = pixels as f32 / size.width().max(size.height());
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_iconset_has_every_size_iconutil_expects() {
        assert_eq!(ICONSET.len(), 10);
        for points in [16, 32, 128, 256, 512] {
            let one = format!("icon_{points}x{points}.png");
            let two = format!("icon_{points}x{points}@2x.png");
            let find = |name: &str| ICONSET.iter().find(|f| f.name == name).copied();
            assert_eq!(find(&one).map(|f| f.pixels), Some(points), "{one}");
            assert_eq!(find(&two).map(|f| f.pixels), Some(points * 2), "{two}");
        }
    }

    #[test]
    fn the_iconset_covers_16_to_1024_pixels() {
        let mut pixels: Vec<u32> = ICONSET.iter().map(|f| f.pixels).collect();
        pixels.sort_unstable();
        pixels.dedup();
        assert_eq!(pixels, [16, 32, 64, 128, 256, 512, 1024]);
    }

    #[test]
    fn the_master_renders_at_each_size_unchanged_in_colour() {
        let svg =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand/relate-app-icon.svg");
        let data = std::fs::read(&svg).expect("assets/brand/relate-app-icon.svg");
        let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).unwrap();
        for pixels in [16, 1024] {
            let pixmap = render(&tree, pixels).unwrap();
            assert_eq!((pixmap.width(), pixmap.height()), (pixels, pixels));
            // The navy tile fills the corner: scaled, not padded or recoloured.
            let corner = pixmap.pixel(0, 0).unwrap();
            assert_eq!(
                (corner.red(), corner.green(), corner.blue(), corner.alpha()),
                (0x00, 0x2B, 0x43, 0xFF)
            );
        }
    }

    #[test]
    fn it_writes_the_iconset() {
        let svg =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand/relate-app-icon.svg");
        let out = std::env::temp_dir().join(format!("relatitor-iconset-{}", std::process::id()));
        let written = render_iconset(&svg, &out).unwrap();
        assert_eq!(written.len(), ICONSET.len());
        assert!(written.iter().all(|path| path.is_file()));
        std::fs::remove_dir_all(&out).unwrap();
    }
}
