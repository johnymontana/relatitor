//! Back up and convert without the engine: names, target checks and the
//! command shown. `tests/clone.rs` makes real copies.

use chrono::TimeZone;

use super::*;

fn at_1530() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 12, 12, 15, 30, 7)
        .single()
        .expect("a clock time that exists")
}

#[test]
fn the_default_name_is_the_store_name_and_the_time_to_the_minute() {
    let at = at_1530();
    for (source, form, name) in [
        (
            "/data/basic",
            TargetForm::Directory,
            "basic-backup-2026-12-12-1530",
        ),
        (
            "/data/basic/",
            TargetForm::Directory,
            "basic-backup-2026-12-12-1530",
        ),
        (
            "/data/basic",
            TargetForm::Bundle,
            "basic-backup-2026-12-12-1530.rl",
        ),
        (
            "/data/basic.rl",
            TargetForm::Directory,
            "basic-backup-2026-12-12-1530",
        ),
        (
            "/data/basic.RL",
            TargetForm::Bundle,
            "basic-backup-2026-12-12-1530.rl",
        ),
        (
            "/data/my store.rl",
            TargetForm::Bundle,
            "my store-backup-2026-12-12-1530.rl",
        ),
        ("/", TargetForm::Directory, "store-backup-2026-12-12-1530"),
    ] {
        assert_eq!(
            default_backup_name(Path::new(source), form, at),
            name,
            "{source}"
        );
    }
}

#[test]
fn the_form_follows_the_suffix_as_the_engine_reads_it() {
    for (path, form) in [
        ("/a/b.rl", TargetForm::Bundle),
        ("/a/b.RL", TargetForm::Bundle),
        ("/a/b.cl", TargetForm::Bundle),
        ("/a/b.rl/", TargetForm::Bundle),
        ("/a/b", TargetForm::Directory),
        ("/a/b.rlx", TargetForm::Directory),
        ("/a/b.rl.wal", TargetForm::Directory),
    ] {
        assert_eq!(TargetForm::of(Path::new(path)), form, "{path}");
    }
}

#[test]
fn with_form_adds_or_takes_off_the_suffix() {
    let cases = [
        ("/a/copy", TargetForm::Bundle, "/a/copy.rl"),
        ("/a/copy.rl", TargetForm::Bundle, "/a/copy.rl"),
        ("/a/copy.rl", TargetForm::Directory, "/a/copy"),
        ("/a/copy", TargetForm::Directory, "/a/copy"),
        ("/a/copy/", TargetForm::Bundle, "/a/copy.rl"),
        ("/a/v1.2", TargetForm::Bundle, "/a/v1.2.rl"),
    ];
    for (path, form, out) in cases {
        assert_eq!(
            with_form(Path::new(path), form),
            PathBuf::from(out),
            "{path}"
        );
    }
}

#[test]
fn the_next_free_name_counts_up_before_the_suffix() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    assert_eq!(
        next_free_name(dir.path(), "copy.rl"),
        dir.path().join("copy.rl")
    );
    std::fs::write(dir.path().join("copy.rl"), b"x").expect("a file");
    assert_eq!(
        next_free_name(dir.path(), "copy.rl"),
        dir.path().join("copy-2.rl")
    );
    std::fs::write(dir.path().join("copy-2.rl"), b"x").expect("a file");
    assert_eq!(
        next_free_name(dir.path(), "copy.rl"),
        dir.path().join("copy-3.rl")
    );
    std::fs::create_dir(dir.path().join("copy")).expect("a folder");
    assert_eq!(
        next_free_name(dir.path(), "copy"),
        dir.path().join("copy-2")
    );
    // Nothing was made or removed.
    let mut names: Vec<_> = std::fs::read_dir(dir.path())
        .expect("a readable folder")
        .map(|e| e.expect("an entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["copy", "copy-2.rl", "copy.rl"]);
}

#[test]
fn the_target_is_checked_without_writing() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let source = dir.path().join("store");
    std::fs::create_dir(&source).expect("a folder");
    let bundle = dir.path().join("store.rl");
    std::fs::write(&bundle, b"x").expect("a file");
    let plan = |source: &Path, target: PathBuf| ClonePlan {
        source: source.to_path_buf(),
        target,
        format: None,
    };
    let cases = [
        (plan(&source, dir.path().join("copy")), TargetCheck::Free),
        (plan(&source, dir.path().join("copy.rl")), TargetCheck::Free),
        (plan(&source, bundle.clone()), TargetCheck::Exists),
        (
            plan(&source, PathBuf::from("copy")),
            TargetCheck::NotAbsolute,
        ),
        (plan(&source, PathBuf::new()), TargetCheck::NotAbsolute),
        (
            plan(&source, dir.path().join("missing").join("copy")),
            TargetCheck::ParentMissing,
        ),
        (plan(&source, source.clone()), TargetCheck::SameAsSource),
        (
            plan(&source, dir.path().join(".").join("store")),
            TargetCheck::SameAsSource,
        ),
        (
            plan(&source, source.join("inner")),
            TargetCheck::InsideSource,
        ),
        (plan(&bundle, bundle.clone()), TargetCheck::SameAsSource),
        (plan(&bundle, dir.path().join("copy")), TargetCheck::Free),
    ];
    for (plan, check) in cases {
        assert_eq!(check_target(&plan), check, "{}", plan.target.display());
        assert_eq!(check.notice().is_none(), check == TargetCheck::Free);
    }
    assert!(!dir.path().join("copy").exists());
    assert!(!source.join("inner").exists());
}

#[test]
fn the_command_names_the_format_then_the_source_and_the_target() {
    let plan = ClonePlan {
        source: PathBuf::from("/data/basic"),
        target: PathBuf::from("/backups/basic.rl"),
        format: None,
    };
    assert_eq!(
        command_for(&plan, false),
        "relate clone /data/basic /backups/basic.rl"
    );
    for (format, flag) in [
        (SnapshotFormat::Parquet, "parquet"),
        (SnapshotFormat::Json, "json"),
        (SnapshotFormat::Markdown, "markdown"),
    ] {
        let plan = ClonePlan {
            format: Some(format),
            ..plan.clone()
        };
        assert_eq!(
            command_for(&plan, false),
            format!("relate clone --to-snapshot-format {flag} /data/basic /backups/basic.rl")
        );
    }
}

#[test]
fn paths_with_spaces_or_quotes_are_quoted_for_each_platform() {
    let plan = ClonePlan {
        source: PathBuf::from("/data/my store"),
        target: PathBuf::from("/data/it's.rl"),
        format: None,
    };
    assert_eq!(
        command_for(&plan, false),
        r"relate clone '/data/my store' '/data/it'\''s.rl'"
    );
    let plan = ClonePlan {
        source: PathBuf::from(r"C:\Data\basic"),
        target: PathBuf::from(r"C:\Back ups\basic.rl"),
        format: Some(SnapshotFormat::Json),
    };
    assert_eq!(
        command_for(&plan, true),
        r#"relate clone --to-snapshot-format json C:\Data\basic "C:\Back ups\basic.rl""#
    );
}

#[test]
fn counts_read_in_words_with_thousands_grouped() {
    let counts = StoreCounts {
        nodes: 2037,
        relationships: 1,
    };
    assert_eq!(counts.to_string(), "2,037 nodes, 1 relationship");
    assert_eq!(group(0), "0");
    assert_eq!(group(999), "999");
    assert_eq!(group(1_000_000), "1,000,000");
}

#[test]
fn a_report_matches_only_when_both_counts_agree() {
    let same = StoreCounts {
        nodes: 50,
        relationships: 120,
    };
    let report = CloneReport {
        source: same,
        target: same,
        elapsed: Duration::from_secs(1),
    };
    assert!(report.matches());
    let fewer = CloneReport {
        target: StoreCounts {
            relationships: 119,
            ..same
        },
        ..report
    };
    assert!(!fewer.matches());
}

#[test]
fn every_form_is_offered_with_every_format() {
    let offered = offered_targets();
    assert_eq!(offered.len(), 6);
    for form in TargetForm::ALL {
        for format in [
            SnapshotFormat::Parquet,
            SnapshotFormat::Json,
            SnapshotFormat::Markdown,
        ] {
            assert!(offers(form, &format), "{form:?} {format}");
        }
        assert!(!offers(form, &SnapshotFormat::Other("rkyv".into())));
    }
}

#[test]
fn the_default_target_is_beside_the_source_and_free() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let source = dir.path().join("basic.rl");
    std::fs::write(&source, b"x").expect("a file");
    for form in TargetForm::ALL {
        let target = default_target(&source, form);
        assert_eq!(target.parent(), Some(dir.path()));
        assert_eq!(TargetForm::of(&target), form);
        let name = target.file_name().and_then(|n| n.to_str()).expect("a name");
        assert!(name.starts_with("basic-backup-"), "{name}");
        assert_eq!(
            check_target(&ClonePlan {
                source: source.clone(),
                target,
                format: None,
            }),
            TargetCheck::Free
        );
    }
}

#[test]
fn elapsed_time_reads_in_seconds_then_minutes() {
    assert_eq!(elapsed_words(Duration::from_millis(400)), "0 s");
    assert_eq!(elapsed_words(Duration::from_secs(12)), "12 s");
    assert_eq!(elapsed_words(Duration::from_secs(185)), "3 min 5 s");
}
