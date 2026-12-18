use super::*;
use crate::engine::{ENGINE_VERSION, StoreMetadata};
use crate::fleet::group_key;
use crate::session::{Location, SnapshotFormat, Store};

fn row(path: &str, nodes: Option<u64>) -> Row {
    let path = PathBuf::from(path);
    Row {
        status: Status::Idle,
        group: group_key(&path),
        form: StoreForm::Bundle,
        tags: Vec::new(),
        cached_while_locked: false,
        context: Default::default(),
        metadata: Some(
            StoreMetadata {
                store: Store {
                    location: Location::path(&path),
                    form: StoreForm::Bundle,
                    snapshot_format: Some(SnapshotFormat::Parquet),
                    format_version: None,
                    bundle_version: None,
                    engine_version: ENGINE_VERSION.into(),
                },
                total_bytes: 200,
                wal_segments: 0,
                checkpoint_lsn: Some(123),
                commit_ts: None,
                catalog: nodes.map(|nodes| ColdCatalog {
                    nodes,
                    relationships: 0,
                    indexes: vec![],
                    constraints: vec![],
                }),
            }
            .into(),
        ),
        path,
    }
}

#[test]
fn sort_real_counts_with_missing_always_last() {
    let mut t = Table::default();
    let mut rows = vec![
        row("a.rl", None),
        row("b.rl", Some(10)),
        row("c.rl", Some(2)),
    ];
    rows[0].tags.push("personal".into());
    rows[1].status = Status::WriterActive;
    t.replace(Snapshot {
        rows,
        issues: vec![],
    });
    t.sort_by(Column::Nodes);
    assert!(matches!(
        t.entries(),
        [Entry::Store(2), Entry::Store(1), Entry::Store(0)]
    ));
    t.sort_by(Column::Nodes);
    assert!(matches!(
        t.entries(),
        [Entry::Store(1), Entry::Store(2), Entry::Store(0)]
    ));
    t.filter("Writer PARQUET");
    assert_eq!(t.preview().unwrap().name(), "b.rl");
    t.click(0, true, false);
    t.filter("");
    t.filter_tag(Some("personal".into()));
    assert!(t.targets().is_empty());
    assert_eq!(t.preview().unwrap().name(), "a.rl");
    t.filter("unknown");
    assert!(t.preview().is_none());
}

#[test]
fn group_select_fold_and_refresh_keep_paths() {
    let mut t = Table::default();
    let mut snapshot = Snapshot {
        rows: vec![
            row("ab.rl", None),
            row("ab-backup.rl", Some(2)),
            row("b.rl", None),
        ],
        issues: vec![],
    };
    t.replace(snapshot.clone());
    assert_eq!(t.entries().len(), 4);
    t.click(0, true, false);
    assert_eq!(t.targets().len(), 2);
    t.click(0, false, false);
    assert_eq!(t.entries().len(), 2);
    assert_eq!(t.checked(&t.entries()[0]), 2);
    snapshot.rows.swap_remove(0);
    t.replace(snapshot);
    assert_eq!(t.targets()[0].name(), "ab-backup.rl");
    assert_eq!(t.targets().len(), 1);
}

#[test]
fn fleet_accessibility_cursor_tracks_paths_and_visible_headers_separately_from_checks() {
    let mut table = Table::default();
    let mut snapshot = Snapshot {
        rows: vec![
            row("a/memory.rl", None),
            row("b/memory.rl", None),
            row("z.rl", None),
        ],
        issues: vec![],
    };
    table.replace(snapshot.clone());
    table.move_to(2);
    let preview = Path::new("b/memory.rl");
    assert_eq!(table.preview().unwrap().path, preview);
    table.click(1, true, false);
    assert_eq!(table.cursor(), Some(1));
    assert_eq!(table.preview().unwrap().path, preview);
    assert_eq!(table.checked(&table.entries()[0]), 1);
    let key = table.entry_key(&table.entries()[1]);
    table.sort_by(Column::Name);
    snapshot.rows.reverse();
    table.replace(snapshot);
    assert_eq!(table.cursor(), Some(2));
    assert_eq!(table.entry_key(&table.entries()[2]), key);
    table.move_to(1);
    assert_eq!(table.preview().unwrap().path, preview);
    table.click(1, false, false);
    assert_eq!(table.cursor(), Some(1));
    assert_eq!(table.checked(&table.entries()[1]), 1);
    table.filter("z.rl");
    assert_eq!(table.cursor(), Some(0));
    assert_eq!(table.preview().unwrap().name(), "z.rl");
    assert!(table.selected().is_empty());
    table.filter("absent");
    assert_eq!(table.cursor(), None);
    table.filter("");
    assert_eq!(table.cursor(), Some(0));
}

#[test]
fn shift_click_extends_sorted_visible_rows_only() {
    let mut t = Table::default();
    t.replace(Snapshot {
        rows: (0..500)
            .map(|i| row(&format!("graph-{i:03}.rl"), Some(i)))
            .collect(),
        issues: vec![],
    });
    t.click(4, false, false);
    t.click(499, true, true);
    assert_eq!(t.targets().len(), 496);
    t.sort_by(Column::Name);
    assert_eq!(t.preview().unwrap().name(), "graph-499.rl");
    t.filter("graph-04");
    assert_eq!(t.entries().len(), 10);
    assert_eq!(t.targets().len(), 10);
    t.clear_selection();
    assert!(t.targets().is_empty());
}
