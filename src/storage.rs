use std::path::{Path, PathBuf};

use uuid::Uuid;

pub const MAX_PHOTO_BYTES: usize = 10 * 1024 * 1024;

pub fn data_dir() -> PathBuf {
    std::env::var("DATA_DIR")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./data"))
}

pub fn uploads_dir() -> PathBuf {
    data_dir().join("uploads")
}

pub fn ensure_uploads_dir() -> std::io::Result<PathBuf> {
    let dir = uploads_dir();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn photo_path(stored_name: &str) -> PathBuf {
    uploads_dir().join(stored_name)
}

pub fn allowed_content_type(ct: &str) -> Option<&'static str> {
    match ct.trim().to_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub fn content_type_for_name(name: &str) -> &'static str {
    match Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

pub fn new_stored_name(ext: &str) -> String {
    format!("{}.{}", Uuid::new_v4().simple(), ext)
}

pub fn save_photo_bytes(bytes: &[u8], ext: &str) -> Result<String, String> {
    let dir = ensure_uploads_dir().map_err(|e| format!("could not create uploads dir: {e}"))?;
    let name = new_stored_name(ext);
    let path = dir.join(&name);
    std::fs::write(&path, bytes).map_err(|e| format!("could not save photo: {e}"))?;
    Ok(name)
}

pub fn delete_photo_file(stored_name: &str) {
    // Only delete plain filenames (no path separators) inside uploads dir.
    if stored_name.is_empty()
        || stored_name.contains('/')
        || stored_name.contains('\\')
        || stored_name.contains("..")
    {
        return;
    }
    let path = photo_path(stored_name);
    if let Err(err) = std::fs::remove_file(&path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), error = %err, "could not delete photo file");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_name_helpers_round_trip_extension() {
        let name = new_stored_name("jpg");
        assert!(name.ends_with(".jpg"));
        assert_eq!(content_type_for_name(&name), "image/jpeg");
        assert_eq!(content_type_for_name("x.png"), "image/png");
        assert_eq!(content_type_for_name("x.webp"), "image/webp");
    }

    #[test]
    fn allowed_content_type_maps_known_types() {
        assert_eq!(allowed_content_type("image/jpeg"), Some("jpg"));
        assert_eq!(allowed_content_type("image/png"), Some("png"));
        assert_eq!(allowed_content_type("image/webp"), Some("webp"));
        assert_eq!(allowed_content_type("image/gif"), None);
    }
}
