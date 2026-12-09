use std::process::Command;

#[test]
fn tag_catalog_and_reports_use_the_callers_working_directory()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::temp_dir().join(format!(
        "pr-check-tags-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(directory.join("data/tools"))?;
    // Deliberately use a PR-defined value absent from the trusted repository catalog.
    std::fs::write(
        directory.join("data/tags.yml"),
        "- name: PR tag\n  value: pr-defined-tag\n  type: other\n",
    )?;
    std::fs::write(directory.join("custom.yml"), "- value: custom-tag\n")?;
    for (tags, catalog, passes, homepage) in [
        ("tags: [pr-defined-tag]", None, true, true),
        ("tags: [custom-tag]", Some("custom.yml"), true, false),
        (
            "tags: [pr-defined-tag, typo, another-typo]",
            None,
            false,
            true,
        ),
        ("", None, false, false),
        ("tags: []", None, false, false),
        ("tags: ['']", None, false, false),
    ] {
        let website = if homepage {
            "homepage: https://example.com/tool\n"
        } else {
            ""
        };
        // A non-GitHub source avoids network access while retaining manual eligibility review.
        std::fs::write(
            directory.join("data/tools/example.yml"),
            format!("name: Example\nsource: https://gitlab.com/example/tool\n{website}{tags}\n"),
        )?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_pr-check"));
        command.arg("data/tools/example.yml");
        if let Some(catalog) = catalog {
            command.args(["--tags", catalog]);
        }
        let output = command
            .current_dir(&directory)
            .env("GITHUB_TOKEN", "unused-test-token")
            .env("COMMENT_OUTPUT_FILE", "comment.md")
            .output()?;
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let comment = std::fs::read_to_string(directory.join("comment.md"))?;
        assert!(comment.contains(if passes { "[REVIEW]" } else { "[FAIL]" }));
        assert!(comment.contains(if passes {
            "| Tags | pass"
        } else {
            "| Tags | fail"
        }));
        assert!(comment.contains("data/tags.yml"));
        assert!(!comment.contains("closing this pull request"));
        assert_eq!(
            comment.contains("Website: https://example.com/tool"),
            homepage
        );
        if tags.contains("typo") {
            assert!(comment.contains("typo") && comment.contains("another-typo"));
        }
    }
    std::fs::write(directory.join("data/tags.yml"), "[malformed")?;
    let output = Command::new(env!("CARGO_BIN_EXE_pr-check"))
        .arg("data/tools/example.yml")
        .current_dir(&directory)
        .env("GITHUB_TOKEN", "unused-test-token")
        .env_remove("COMMENT_OUTPUT_FILE")
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Cannot parse tag catalog data/tags.yml")
    );
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn unrelated_and_traversing_paths_are_not_loaded() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_pr-check"))
        .args(["README.md", "data/tools/../outside.yml"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("GITHUB_TOKEN", "unused-test-token")
        .env_remove("COMMENT_OUTPUT_FILE")
        .output()?;
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Nothing to check"));
    Ok(())
}

#[test]
fn missing_catalog_file_reports_its_path_without_closing() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_pr-check"))
        .arg("data/tools/missing.yml")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("GITHUB_TOKEN", "unused-test-token")
        .env_remove("COMMENT_OUTPUT_FILE")
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Cannot open data/tools/missing.yml"));
    Ok(())
}

#[test]
fn help_and_version_do_not_require_credentials() -> std::io::Result<()> {
    for (flag, expected) in [("--help", "Usage:"), ("--version", "pr-check")] {
        let output = Command::new(env!("CARGO_BIN_EXE_pr-check"))
            .arg(flag)
            .env_remove("GITHUB_TOKEN")
            .output()?;
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
    }
    Ok(())
}

#[test]
fn invalid_arguments_never_use_the_pr_closure_exit_code() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_pr-check"))
        .arg("--unknown")
        .env_remove("GITHUB_TOKEN")
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--unknown"));
    Ok(())
}
