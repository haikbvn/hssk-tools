use std::fs;
use std::path::{Path, PathBuf};

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read directory {}: {err}", dir.display()));
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|err| panic!("failed to read entry in {}: {err}", dir.display()));
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn shell_sources_never_reference_hssk_crate_or_portal() {
    let shell_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell");
    let mut files = Vec::new();
    collect_rs_files(&shell_dir, &mut files);
    files.sort();

    assert!(
        !files.is_empty(),
        "expected at least one .rs file under {}",
        shell_dir.display()
    );

    let forbidden = ["nexa_tool_hssk", "hososuckhoe"];
    let mut violations = Vec::new();

    for path in &files {
        let content = fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        for (idx, line) in content.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            for needle in forbidden {
                if lower.contains(needle) {
                    violations.push(format!(
                        "{}:{} contains forbidden token {:?}: {}",
                        path.display(),
                        idx + 1,
                        needle,
                        line.trim()
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "shell isolation violation(s) found:\n{}",
        violations.join("\n")
    );
}
