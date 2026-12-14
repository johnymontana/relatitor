use super::*;

#[test]
fn safe_mode_refuses_an_unbounded_match_and_can_be_switched_off() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let unbounded = "MATCH (p:Person) RETURN p.name AS name";

    let err = session
        .run(unbounded, Params::new(), RunOptions::default())
        .wait()
        .expect_err("safe mode refuses an unbounded MATCH");
    assert!(
        matches!(
            err,
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            }
        ),
        "{err:?}"
    );

    let off = RunOptions {
        safe_mode: Some(false),
        ..RunOptions::default()
    };
    let rows = session
        .run(unbounded, Params::new(), off)
        .wait()
        .expect("runs with safe mode off");
    assert_eq!(rows.rows.len(), 5);

    // And back on again.
    assert!(
        session
            .run(unbounded, Params::new(), RunOptions::default())
            .wait()
            .is_err()
    );
}

/// Issue #433: the change has already finished by the time the statement
/// is sent, so the protection for a change still in flight cannot help.
#[test]
fn a_background_read_prepared_before_a_finished_change_follows_the_new_safe_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people");
    build_people(&path);
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let unbounded = "MATCH (p:Person) RETURN p.name AS name";

    assert!(session.safe_mode());
    let options = RunOptions::background();
    let loaded = session.set_safe_mode(false).wait().unwrap();
    let result = session
        .run(unbounded, Params::new(), options)
        .wait()
        .unwrap();
    assert_eq!(result.rows.len(), 5);
    assert!(!session.safe_mode());
    assert_eq!(session.snapshot_time(), loaded, "no second reopen");

    let options = RunOptions::background();
    let loaded = session.set_safe_mode(true).wait().unwrap();
    let err = session
        .run(unbounded, Params::new(), options)
        .wait()
        .unwrap_err();
    assert!(
        matches!(
            err,
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(session.safe_mode());
    assert_eq!(session.snapshot_time(), loaded, "no second reopen");
}
