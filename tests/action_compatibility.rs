use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static SCRATCH_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let sequence = SCRATCH_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "reg-actions-{}-{unique}-{sequence}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test directory: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

fn prepare(root: &Path) -> Output {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("images/sample.png");
    fs::create_dir_all(root.join("images/nested")).unwrap();
    fs::copy(source, root.join("images/nested/sample #1.png")).unwrap();
    fs::write(root.join("event.json"), r#"{"number":42}"#).unwrap();

    Command::new(env!("CARGO_BIN_EXE_reg-actions"))
        .args(["prepare", "state.json"])
        .current_dir(root)
        .env_remove("GITHUB_OUTPUT")
        .env("GITHUB_EVENT_PATH", root.join("event.json"))
        .env("GITHUB_REPOSITORY", "example/editor")
        .env("GITHUB_RUN_ID", "17")
        .env("GITHUB_WORKSPACE", root)
        .env("INPUT_GITHUB_TOKEN", "unused-in-this-test")
        .env("INPUT_IMAGE_DIRECTORY_PATH", "images")
        .env("INPUT_REPORT_FILE_PATH", "reports/test report.html")
        .env("INPUT_COMMENT_MODE", "never")
        .output()
        .unwrap()
}

#[test]
fn prepare_exports_a_portable_report_and_respects_silent_mode_without_a_baseline() {
    let scratch = Scratch::new();
    let root = &scratch.0;
    let output = prepare(root);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_eq!(fs::read_to_string(root.join("state.json")).unwrap(), "null");
    let artifact_report = fs::read_to_string(root.join("__reg__/report.html")).unwrap();
    let local_report = fs::read_to_string(root.join("reports/test report.html")).unwrap();
    assert!(artifact_report.contains(r#""actualDir":"1_actual""#));
    assert!(artifact_report.contains(r#""expectedDir":"2_expected""#));
    assert!(artifact_report.contains(r#""diffDir":"0_diff""#));
    assert!(local_report.contains(r#""actualDir":"test%20report.html.assets/1_actual""#));
    assert!(local_report.contains("sample%20%231.png"));

    let image = "nested/sample #1.png";
    let expected = fs::read(root.join("images").join(image)).unwrap();
    let local_image = root
        .join("reports/test report.html.assets/1_actual")
        .join(image);
    let artifact_image = root.join("__reg__/1_actual").join(image);
    assert_eq!(fs::read(local_image).unwrap(), expected);
    assert_eq!(fs::read(artifact_image).unwrap(), expected);
}

#[cfg(unix)]
#[test]
fn prepare_refuses_to_write_through_export_symlinks() {
    use std::os::unix::fs::symlink;

    for unsafe_path in [
        "reports/test report.html",
        "reports/test report.html.assets/1_actual/nested/sample #1.png",
    ] {
        let scratch = Scratch::new();
        let root = &scratch.0;
        let link = root.join(unsafe_path);
        let unrelated = root.join("unrelated");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::write(&unrelated, "leave this untouched").unwrap();
        symlink(&unrelated, &link).unwrap();

        let output = prepare(root);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("symbolic link"));
        assert_eq!(
            fs::read_to_string(&unrelated).unwrap(),
            "leave this untouched"
        );
    }
}
