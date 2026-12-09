//! Taking a picture of a screen region and measuring how much of it changed.

use image::RgbaImage;

/// A region of the whole desktop (all monitors), in the units the system places windows in:
/// physical pixels on Windows, points on macOS. On a Retina screen one point is two pixels,
/// so the picture of a region there is twice as wide and high as the region's numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// How much of the picture changed, in percent, and the box around the changed pixels
/// as [x, y, width, height]. A pixel counts when any channel moved by more than `tolerance`.
pub fn diff(a: &RgbaImage, b: &RgbaImage, tolerance: u8) -> (f32, Option<[u32; 4]>) {
    let (w, h) = a.dimensions();
    if (w, h) != b.dimensions() || w == 0 || h == 0 {
        return (100.0, None);
    }
    let mut count = 0u64;
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for (i, (pa, pb)) in a.as_raw().chunks_exact(4).zip(b.as_raw().chunks_exact(4)).enumerate() {
        let d = pa[0].abs_diff(pb[0]).max(pa[1].abs_diff(pb[1])).max(pa[2].abs_diff(pb[2]));
        if d > tolerance {
            count += 1;
            let x = i as u32 % w;
            let y = i as u32 / w;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    let percent = 100.0 * count as f32 / (w as f32 * h as f32);
    let bbox = (count > 0).then(|| [x0, y0, x1 - x0 + 1, y1 - y0 + 1]);
    (percent, bbox)
}

/// Captures the region from the monitor that holds its centre. A region that hangs
/// over the monitor's edge is cut to the part on that monitor. The monitor's place and
/// size come from the system in the same units as `Rect`, so nothing is converted here.
pub fn capture(r: Rect) -> Result<RgbaImage, String> {
    let e = |e: xcap::XCapError| e.to_string();
    let cx = r.x + r.w as i32 / 2;
    let cy = r.y + r.h as i32 / 2;
    let m = xcap::Monitor::from_point(cx, cy).map_err(|_| "That part of the screen is not on any monitor now.".to_string())?;
    let (mx, my, mw, mh) = (m.x().map_err(e)?, m.y().map_err(e)?, m.width().map_err(e)?, m.height().map_err(e)?);
    let left = (r.x - mx).max(0) as u32;
    let top = (r.y - my).max(0) as u32;
    if left >= mw || top >= mh {
        return Err("That part of the screen is not on any monitor now.".into());
    }
    let right = ((r.x - mx) + r.w as i32).clamp(0, mw as i32) as u32;
    let bottom = ((r.y - my) + r.h as i32).clamp(0, mh as i32) as u32;
    if right <= left || bottom <= top {
        return Err("That part of the screen is not on any monitor now.".into());
    }
    m.capture_region(left, top, right - left, bottom - top).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    #[test]
    fn same_picture_is_zero() {
        let a = solid(40, 20, [10, 20, 30, 255]);
        assert_eq!(diff(&a, &a.clone(), 0), (0.0, None));
    }

    #[test]
    fn changed_block_gives_its_share_and_box() {
        let a = solid(100, 50, [0, 0, 0, 255]);
        let mut b = a.clone();
        for y in 10..20 {
            for x in 30..80 {
                b.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let (pct, bbox) = diff(&a, &b, 0);
        assert!((pct - 10.0).abs() < 0.001, "{pct}");
        assert_eq!(bbox, Some([30, 10, 50, 10]));
    }

    #[test]
    fn faint_change_is_ignored_only_with_tolerance() {
        let a = solid(10, 10, [100, 100, 100, 255]);
        let b = solid(10, 10, [100, 100, 112, 255]);
        assert_eq!(diff(&a, &b, 24).0, 0.0);
        assert_eq!(diff(&a, &b, 0).0, 100.0);
    }

    #[test]
    fn different_sizes_count_as_fully_changed() {
        assert_eq!(diff(&solid(10, 10, [0; 4]), &solid(12, 10, [0; 4]), 0).0, 100.0);
    }

    /// Needs a real desktop: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn capture_returns_the_asked_size() {
        for m in xcap::Monitor::all().unwrap() {
            println!("monitor {} at {},{} size {}x{} scale {}", m.name().unwrap(), m.x().unwrap(), m.y().unwrap(), m.width().unwrap(), m.height().unwrap(), m.scale_factor().unwrap());
            let full = m.capture_image().unwrap();
            println!("  full capture {}x{}", full.width(), full.height());
            let r = Rect { x: m.x().unwrap() + 100, y: m.y().unwrap() + 100, w: 300, h: 200 };
            let part = capture(r).unwrap();
            // macOS takes the region in points and gives back the screen's real pixels.
            let scale = if cfg!(target_os = "macos") { m.scale_factor().unwrap().round() as u32 } else { 1 };
            assert_eq!(part.dimensions(), (300 * scale, 200 * scale));
            let crop = image::imageops::crop_imm(&full, 100 * scale, 100 * scale, 300 * scale, 200 * scale).to_image();
            println!("  region vs crop of full: {:.2}% different", diff(&part, &crop, 8).0);
        }
    }
}
