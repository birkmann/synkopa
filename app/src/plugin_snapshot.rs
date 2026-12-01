//! Optional, pre-rendered artwork supplied by a VST3 bundle. Never open the plugin for a thumbnail.
use std::fs;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};

fn snapshot_scale(name: &str, cid: &str) -> Option<f32> {
    let name = name.to_ascii_lowercase();
    let (id, suffix) = name.strip_suffix(".png")?.split_once("_snapshot")?;
    if !id.eq_ignore_ascii_case(cid) {
        return None;
    }
    if suffix.is_empty() {
        return Some(1.0);
    }
    let scale: f32 = suffix.strip_prefix('_')?.strip_suffix('x')?.parse().ok()?;
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

pub fn thumbnail(bundle: &Path, cid: &str) -> Option<String> {
    if cid.len() != 32 || !cid.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let root = bundle.canonicalize().ok()?;
    let dir = root.join("Contents/Resources/Snapshots").canonicalize().ok()?;
    if !dir.starts_with(&root) {
        return None;
    }
    // Windows TUIDs in the scan cache are raw COM bytes; SDK snapshot names use the printed UID.
    #[cfg(windows)]
    let sdk_id = format!(
        "{}{}{}{}{}{}{}{}{}",
        &cid[6..8],
        &cid[4..6],
        &cid[2..4],
        &cid[..2],
        &cid[10..12],
        &cid[8..10],
        &cid[14..16],
        &cid[12..14],
        &cid[16..]
    );
    let mut candidates = Vec::new();
    for entry in fs::read_dir(&dir).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let scale = snapshot_scale(&name, cid);
        #[cfg(windows)]
        let scale = snapshot_scale(&name, &sdk_id).or(scale);
        if let Some(scale) = scale {
            candidates.push((scale, entry.path()));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidates.into_iter().find_map(|(_, path)| {
        let path = path.canonicalize().ok()?;
        if !path.starts_with(&dir) || !path.is_file() {
            return None;
        }
        let file = fs::File::open(path).ok()?;
        let mut reader = ImageReader::with_format(BufReader::new(file.take(8 * 1024 * 1024)), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let img = reader.decode().ok()?.thumbnail(128, 80);
        let mut bytes = Cursor::new(Vec::new());
        img.write_to(&mut bytes, ImageFormat::Png).ok()?;
        Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes.into_inner())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_only_artwork_for_the_class_and_falls_back_to_a_valid_scale() {
        let bundle = tempfile::tempdir().unwrap();
        let dir = bundle.path().join("Contents/Resources/Snapshots");
        fs::create_dir_all(&dir).unwrap();
        let cid = "84E8DE5F92554F5396FAE4133C935A18";
        fs::write(dir.join(format!("{cid}_snapshot.png")), b"bad").unwrap();
        image::RgbImage::new(220, 100).save(dir.join(format!("{cid}_snapshot_2.0x.png"))).unwrap();
        assert!(thumbnail(bundle.path(), cid).unwrap().starts_with("data:image/png;base64,"));
        assert!(thumbnail(bundle.path(), "11111111111111111111111111111111").is_none());
    }
}
