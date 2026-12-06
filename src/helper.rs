use std::path::{Path, PathBuf};

pub fn target_dir(run_id: u64, artifact_name: &str, date: &str) -> String {
    format!("{date}_{run_id}_{artifact_name}")
}

pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub(crate) fn diff_image_path(item: &str, diff_items: &[String]) -> PathBuf {
    let item = Path::new(item);
    diff_items
        .iter()
        .map(Path::new)
        .find(|diff| diff.parent() == item.parent() && diff.file_stem() == item.file_stem())
        .map_or_else(|| item.with_extension("webp"), Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_dir_format() {
        assert_eq!(target_dir(123, "reg", "2026-05-06"), "2026-05-06_123_reg");
    }

    #[test]
    fn diff_path_prefers_the_reported_file_and_keeps_the_legacy_fallback() {
        let diffs = ["other/a.v2.png".to_owned(), "sub/a.v2.png".to_owned()];
        assert_eq!(
            diff_image_path("sub/a.v2.jpg", &diffs),
            Path::new("sub/a.v2.png")
        );
        assert_eq!(diff_image_path("a.v2.jpg", &diffs), Path::new("a.v2.webp"));
    }
}
