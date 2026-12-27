//! Golden-file tests: every `tests/golden/NAME.crontab` is converted with the
//! arguments in `NAME.args` (one per line) and compared with `NAME.stdout`,
//! `NAME.stderr` and `NAME.status` (missing files mean empty / 0).
//!
//! On a mismatch the actual output is written to `target/tmp/golden-actual/`.

use std::fs;
use std::path::Path;
use std::process::Command;

fn read_or_empty(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|text| normalize(&text))
        .unwrap_or_default()
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn golden_crontabs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("tests").join("golden");
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir).expect("tests/golden exists") {
        let path = entry.expect("readable directory entry").path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("crontab") {
            let stem = path.file_stem().expect("file stem");
            names.push(stem.to_string_lossy().into_owned());
        }
    }
    names.sort();
    assert!(!names.is_empty(), "no golden crontabs found");

    let actual_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden-actual");
    let mut failures = Vec::new();
    for name in &names {
        let mut args = vec!["convert".to_string()];
        let args_file = read_or_empty(&dir.join(format!("{name}.args")));
        args.extend(
            args_file
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(String::from),
        );
        // A relative path with forward slashes keeps the output identical on Windows.
        args.push(format!("tests/golden/{name}.crontab"));

        let output = Command::new(env!("CARGO_BIN_EXE_cron2systemd"))
            .current_dir(root)
            .args(&args)
            .output()
            .expect("failed to run cron2systemd");
        let stdout = normalize(&String::from_utf8_lossy(&output.stdout));
        let stderr = normalize(&String::from_utf8_lossy(&output.stderr));
        let status = output.status.code().unwrap_or(-1);

        let expected_stdout = read_or_empty(&dir.join(format!("{name}.stdout")));
        let expected_stderr = read_or_empty(&dir.join(format!("{name}.stderr")));
        let expected_status: i32 = read_or_empty(&dir.join(format!("{name}.status")))
            .trim()
            .parse()
            .unwrap_or(0);

        if stdout != expected_stdout || stderr != expected_stderr || status != expected_status {
            fs::create_dir_all(&actual_dir).expect("create golden-actual directory");
            fs::write(actual_dir.join(format!("{name}.stdout")), &stdout).expect("write stdout");
            fs::write(actual_dir.join(format!("{name}.stderr")), &stderr).expect("write stderr");
            fs::write(
                actual_dir.join(format!("{name}.status")),
                format!("{status}\n"),
            )
            .expect("write status");
            failures.push(format!(
                "== {name}: status {status} (expected {expected_status})\n\
                 -- stdout --\n{stdout}\n-- stderr --\n{stderr}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "golden mismatches (actual output written to {}):\n{}",
        actual_dir.display(),
        failures.join("\n")
    );
}
