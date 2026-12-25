//! Reading a receipt photo locally: preprocessing (grayscale, contrast stretch, adaptive threshold, small-angle
//! deskew) and the `tesseract` command line. No network, no model; the photo never leaves this process
//! except as pixels piped to tesseract on the same machine.

use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use image::{imageops, DynamicImage, GrayImage, ImageFormat, Luma};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Biggest picture accepted, in pixels (a 12 MB phone JPEG is about 12 MP).
const MAX_PIXELS: u64 = 40_000_000;
/// Longest side : shortest side. A receipt photo is 1:3 to about 1:8; a 100 x 400000 strip is an attack, not a receipt.
const MAX_ASPECT: u64 = 12;
/// Biggest working picture after scaling (pixels, and either side). Scaling a thin strip up to 1400 wide used to make
/// gigabytes out of a few kilobytes (S2 review MED 1); the size is now checked from the header, before anything is allocated.
const MAX_WORK_PIXELS: u64 = 30_000_000;
const MAX_WORK_SIDE: u32 = 20_000;

/// What kind of picture the bytes are, from their first bytes (never trust the Content-Type alone).
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else {
        None
    }
}

/// Is `bin` runnable (`tesseract --version`)?
pub async fn available(bin: &str) -> bool {
    matches!(Command::new(bin).arg("--version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().await, Ok(s) if s.success())
}

/// Width and height from the header only (nothing is decoded).
fn dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| "not a picture")?;
    let (w, h) = reader.into_dimensions().map_err(|_| "not a picture")?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS || w < 100 || h < 100 {
        return Err("picture size is not usable".into());
    }
    if u64::from(w.max(h)) > MAX_ASPECT * u64::from(w.min(h)) {
        return Err("picture is too long and thin to be a receipt".into());
    }
    Ok((w, h))
}

/// The size the picture is scaled to so the text is big enough (or small enough): 1400 to 2600 wide.
fn scaled_size(w: u32, h: u32) -> (u32, u32) {
    let target = if w < 1400 {
        1400.0 / w as f32
    } else if w > 2600 {
        2600.0 / w as f32
    } else {
        1.0
    };
    if (target - 1.0).abs() > 0.01 {
        ((w as f32 * target) as u32, (h as f32 * target) as u32)
    } else {
        (w, h)
    }
}

fn decode(bytes: &[u8]) -> Result<GrayImage, String> {
    let (w, h) = dimensions(bytes)?;
    let (sw, sh) = scaled_size(w, h);
    if u64::from(sw) * u64::from(sh) > MAX_WORK_PIXELS || sw.max(sh) > MAX_WORK_SIDE {
        return Err("picture would be too big to read".into());
    }
    let img = image::load_from_memory(bytes).map_err(|_| "not a picture")?;
    Ok(img.to_luma8())
}

/// Stretch so the 1st percentile is black and the 99th white.
fn stretch(g: &mut GrayImage) {
    let mut hist = [0u64; 256];
    for p in g.pixels() {
        hist[p.0[0] as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let (mut lo, mut hi, mut acc) = (0usize, 255usize, 0u64);
    for (v, n) in hist.iter().enumerate() {
        acc += n;
        if acc * 100 >= total {
            lo = v;
            break;
        }
    }
    acc = 0;
    for (v, n) in hist.iter().enumerate().rev() {
        acc += n;
        if acc * 100 >= total {
            hi = v;
            break;
        }
    }
    if hi <= lo + 8 {
        return;
    }
    let span = (hi - lo) as f32;
    for p in g.pixels_mut() {
        p.0[0] = (((f32::from(p.0[0]) - lo as f32) / span).clamp(0.0, 1.0) * 255.0) as u8;
    }
}

/// Black where the pixel is clearly darker than its neighbourhood (a window of about 1/24 of the width).
fn threshold(g: &GrayImage) -> GrayImage {
    let (w, h) = g.dimensions();
    let (wu, hu) = (w as usize, h as usize);
    let mut integral = vec![0u64; (wu + 1) * (hu + 1)];
    for y in 0..hu {
        let mut row = 0u64;
        for x in 0..wu {
            row += u64::from(g.get_pixel(x as u32, y as u32).0[0]);
            integral[(y + 1) * (wu + 1) + x + 1] = integral[y * (wu + 1) + x + 1] + row;
        }
    }
    let r = (wu / 48).max(8);
    let mut out = GrayImage::new(w, h);
    for y in 0..hu {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(hu));
        for x in 0..wu {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(wu));
            let sum = integral[y1 * (wu + 1) + x1] + integral[y0 * (wu + 1) + x0] - integral[y0 * (wu + 1) + x1] - integral[y1 * (wu + 1) + x0];
            let mean = sum / (((x1 - x0) * (y1 - y0)) as u64);
            let v = u64::from(g.get_pixel(x as u32, y as u32).0[0]);
            out.put_pixel(x as u32, y as u32, Luma([if v * 100 < mean * 86 { 0 } else { 255 }]));
        }
    }
    out
}

/// The small rotation (degrees, -6..6) that makes text rows sharpest, from the row-projection variance of a thumbnail.
fn skew_degrees(bin: &GrayImage) -> f32 {
    let (w, h) = bin.dimensions();
    let k = (w / 400).max(1);
    let thumb = imageops::resize(bin, w / k, h / k, imageops::FilterType::Triangle);
    let (tw, th) = thumb.dimensions();
    let dark: Vec<(f32, f32)> =
        thumb.enumerate_pixels().filter(|(_, _, p)| p.0[0] < 128).map(|(x, y, _)| (x as f32 - tw as f32 / 2.0, y as f32 - th as f32 / 2.0)).collect();
    if dark.len() < 200 {
        return 0.0;
    }
    let mut best = (0.0f32, -1.0f64);
    let score_at = |deg: f32| {
        let (s, c) = deg.to_radians().sin_cos();
        let mut rows = vec![0f64; th as usize * 2 + 2];
        for (x, y) in &dark {
            let ry = (-x * s + y * c + th as f32) as isize;
            if ry >= 0 && (ry as usize) < rows.len() {
                rows[ry as usize] += 1.0;
            }
        }
        let mean = rows.iter().sum::<f64>() / rows.len() as f64;
        rows.iter().map(|r| (r - mean) * (r - mean)).sum::<f64>()
    };
    let mut d = -6.0f32;
    while d <= 6.0 {
        let s = score_at(d);
        if s > best.1 {
            best = (d, s);
        }
        d += 0.5;
    }
    let zero = score_at(0.0);
    // Only turn the picture when that clearly beats leaving it alone.
    if best.1 > zero * 1.04 {
        best.0
    } else {
        0.0
    }
}

fn rotate(g: &GrayImage, deg: f32) -> GrayImage {
    let (w, h) = g.dimensions();
    let (s, c) = deg.to_radians().sin_cos();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let mut out = GrayImage::from_pixel(w, h, Luma([255]));
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let (sx, sy) = (cx + dx * c - dy * s, cy + dx * s + dy * c);
            if sx >= 0.0 && sy >= 0.0 && (sx as u32) < w && (sy as u32) < h {
                out.put_pixel(x, y, *g.get_pixel(sx as u32, sy as u32));
            }
        }
    }
    out
}

/// Grayscale, scaled so the text is big enough, contrast stretched, thresholded, straightened; as PNG bytes.
pub fn preprocess(bytes: &[u8]) -> Result<Vec<u8>, String> {
    prepare(bytes, true)
}

/// Gentler: scale, contrast stretch and deskew, but keep the grey levels (tesseract does its own binarisation).
pub fn preprocess_light(bytes: &[u8]) -> Result<Vec<u8>, String> {
    prepare(bytes, false)
}

fn prepare(bytes: &[u8], binarise: bool) -> Result<Vec<u8>, String> {
    let mut g = decode(bytes)?;
    let (w, h) = g.dimensions();
    let (sw, sh) = scaled_size(w, h);
    if (sw, sh) != (w, h) {
        g = imageops::resize(&g, sw, sh, imageops::FilterType::CatmullRom);
    }
    stretch(&mut g);
    let mut bin = if binarise { threshold(&g) } else { g.clone() };
    let deg = skew_degrees(&threshold(&g));
    if deg.abs() >= 0.5 {
        bin = rotate(&bin, deg);
    }
    let mut out = Vec::new();
    DynamicImage::ImageLuma8(bin).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).map_err(|_| "could not encode".to_string())?;
    Ok(out)
}

/// The picture without its metadata: no EXIF (a phone's GPS fix, the device, the time), XMP/IPTC, comments or PNG text.
/// Nothing is decoded or re-encoded (no quality loss): JPEG segments APP1..APP13, APP15 and COM are dropped (JFIF
/// APP0 and Adobe APP14 stay), PNG chunks eXIf, tEXt, zTXt, iTXt and tIME are dropped, and anything after the end of
/// the picture goes. None when the bytes are not a well-formed JPEG/PNG. The orientation tag goes too, which changes
/// nothing here: the reader ignored it (the phone's canvas re-encode already turned the picture upright).
pub fn strip_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    match sniff(bytes)? {
        "jpg" => strip_jpeg(bytes),
        _ => strip_png(bytes),
    }
}

fn strip_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut i = 2;
    loop {
        // Markers start with 0xFF; any number of 0xFF fill bytes may precede the marker code.
        if *b.get(i)? != 0xFF {
            return None;
        }
        while *b.get(i + 1)? == 0xFF {
            i += 1;
        }
        let m = b[i + 1];
        match m {
            0x00 => return None,
            0x01 | 0xD0..=0xD8 => {
                out.extend_from_slice(&b[i..i + 2]);
                i += 2;
            }
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                return Some(out);
            }
            0xDA => {
                // The scan: the entropy-coded data runs to the end, copied as it is.
                out.extend_from_slice(&b[i..]);
                return Some(out);
            }
            _ => {
                let len = usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]));
                let end = i.checked_add(2)?.checked_add(len)?;
                if len < 2 || end > b.len() {
                    return None;
                }
                let drop = matches!(m, 0xE1..=0xED | 0xEF | 0xFE);
                if !drop {
                    out.extend_from_slice(&b[i..end]);
                }
                i = end;
            }
        }
    }
}

fn strip_png(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = b[..8].to_vec();
    let mut i = 8;
    loop {
        let len = usize::try_from(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)).ok()?;
        let kind = b.get(i + 4..i + 8)?;
        let end = i.checked_add(12)?.checked_add(len)?;
        if end > b.len() {
            return None;
        }
        if !matches!(kind, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend_from_slice(&b[i..end]);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        i = end;
    }
}

/// Run tesseract on the picture's bytes (stdin to stdout) and return its text.
pub async fn tesseract(bin: &str, png: &[u8], psm: u8, timeout: Duration) -> Result<String, String> {
    let mut child = Command::new(bin)
        .args(["stdin", "stdout", "-l", "eng", "--psm", &psm.to_string(), "-c", "preserve_interword_spaces=1"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "tesseract could not start".to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let data = png.to_vec();
    let feed = tokio::spawn(async move {
        let _ = stdin.write_all(&data).await;
        let _ = stdin.shutdown().await;
    });
    let out = tokio::time::timeout(timeout, child.wait_with_output()).await;
    feed.abort();
    match out {
        Ok(Ok(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(_) => Err("tesseract failed".into()),
        Err(_) => Err("reading the photo took too long".into()),
    }
}

/// Where photos live and that the folder can be written. Creates it (0700) when missing.
pub fn prepare_dir(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let probe = dir.join(".probe");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(g: &GrayImage) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::ImageLuma8(g.clone()).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    /// Dark text-like bars on light paper.
    fn bars(w: u32, h: u32) -> GrayImage {
        let mut g = GrayImage::from_pixel(w, h, Luma([225]));
        for row in 0..(h / 30) {
            let y0 = 20 + row * 30;
            for y in y0..(y0 + 10).min(h) {
                for x in 40..(w - 40) {
                    if (x / 6) % 3 != 0 {
                        g.put_pixel(x, y, Luma([40]));
                    }
                }
            }
        }
        g
    }

    #[test]
    fn sniffs_real_formats_only() {
        assert_eq!(sniff(&png_of(&bars(200, 200))), Some("png"));
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(sniff(b"GIF89a"), None);
        assert_eq!(sniff(b"<html>"), None);
    }

    #[test]
    fn preprocess_makes_a_black_and_white_picture_at_least_1400_wide() {
        let out = preprocess(&png_of(&bars(700, 900))).unwrap();
        let g = image::load_from_memory(&out).unwrap().to_luma8();
        assert!(g.width() >= 1400);
        assert!(g.pixels().all(|p| p.0[0] == 0 || p.0[0] == 255));
        assert!(g.pixels().filter(|p| p.0[0] == 0).count() > 1000, "the text survives");
    }

    #[test]
    fn a_tilted_picture_is_straightened() {
        let flat = threshold(&bars(900, 900));
        assert!(skew_degrees(&flat).abs() < 0.6, "level text is left alone");
        let tilted = rotate(&flat, 3.0);
        let found = skew_degrees(&tilted);
        assert!((found.abs() - 3.0).abs() <= 1.0, "a 3 degree tilt is found, got {found}");
        assert!(skew_degrees(&rotate(&tilted, found)).abs() < 0.6, "and turning by it levels the text");
    }

    #[test]
    fn junk_and_tiny_pictures_are_refused() {
        assert!(preprocess(b"not a picture").is_err());
        assert!(preprocess(&png_of(&GrayImage::new(20, 20))).is_err());
    }
}
