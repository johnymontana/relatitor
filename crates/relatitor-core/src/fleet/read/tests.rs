use super::*;
use crate::fleet::{Registry, Sources};
use std::{collections::BTreeMap, fs, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(30);

// Unbootstrapped notes open in memory, so even hosts with restrictive file
// locks allow a real replacement while a snapshot is being read.
fn notes(path: &Path) {
    fs::create_dir(path).unwrap();
    fs::write(path.join("Note.md"), "# Test\n").unwrap();
}

fn stores(count: usize) -> (tempfile::TempDir, Vec<Row>) {
    let temp = tempfile::tempdir().unwrap();
    let mut sources = Sources::default();
    for i in 0..count {
        let path = temp.path().join(format!("store-{i}"));
        notes(&path);
        sources.recents.push(path);
    }
    let rows = Registry::default().scan(&sources).rows;
    assert_eq!(rows.len(), count);
    (temp, rows)
}

fn results(reads: &Reads<usize>) -> BTreeMap<usize, Result<usize, SessionError>> {
    let mut done = BTreeMap::new();
    loop {
        match reads.updates.recv_timeout(TIMEOUT) {
            Ok(Event::Started(_)) => {}
            Ok(Event::Done(i, result)) => assert!(done.insert(i, result).is_none()),
            Err(mpsc::RecvTimeoutError::Disconnected) => return done,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("Fleet reader stalled"),
        }
    }
}

#[test]
fn replacements_while_queued_and_in_flight_cannot_publish_results() {
    let (_temp, rows) = stores(MAX_READERS + 1);
    let (started, opened) = mpsc::channel();
    let reads = Reads::reviewed_jobs(&rows, None, move |index, _, _| {
        let (resume, paused) = mpsc::channel();
        started.send((index, resume)).unwrap();
        if index < MAX_READERS {
            paused.recv_timeout(TIMEOUT).unwrap();
        }
        Ok(index)
    })
    .unwrap();

    // Every worker is inside its snapshot now. The last store is queued.
    let held = (0..MAX_READERS)
        .map(|_| opened.recv_timeout(TIMEOUT).unwrap())
        .collect::<BTreeMap<_, _>>();
    assert!(held.keys().copied().eq(0..MAX_READERS));
    for i in [0, MAX_READERS] {
        let path = &rows[i].path;
        fs::rename(path, path.with_extension("old")).unwrap();
        notes(path);
    }
    for resume in held.into_values() {
        resume.send(()).unwrap();
    }

    let done = results(&reads);
    assert!(opened.try_recv().is_err(), "queued replacement ran a job");
    assert_eq!(done[&0], Err(context::changed()));
    assert_eq!(done[&MAX_READERS], Err(context::changed()));
    for i in 1..MAX_READERS {
        assert_eq!(done[&i], Ok(i));
    }
}

#[test]
fn a_review_without_file_identity_cannot_approve_the_current_path() {
    let (_temp, mut rows) = stores(1);
    rows[0].context = Default::default();
    let reads = Reads::reviewed_jobs(&rows, None, |_, _, _| Ok(0)).unwrap();
    assert_eq!(results(&reads)[&0], Err(context::changed()));
}
