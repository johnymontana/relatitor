//! Build a single synthetic JSON bundle near the 32 MiB browser input limit.
//! The normal fixture suite stays small. Run only for web/benchmark.js.
use relate::{CloneOptions, Database, OpenMode, OpenOptions, SnapshotCodecKind, Value};
use std::collections::BTreeMap;
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let output = std::env::args().nth(1).ok_or("provide a new .rl path")?;
    if std::path::Path::new(&output).exists() {
        return Err("choose a fresh benchmark destination".into());
    }
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    let uri = source.to_str().ok_or("invalid temporary path")?;
    {
        let db = Database::open_with(uri, OpenOptions::with_mode(OpenMode::Writable))?;
        let mut conn = db.connect()?;
        // Separate startup cost from large result serialization.
        conn.query("UNWIND range(1,200) AS i CREATE (:Small {id:i})")?;
        let params = BTreeMap::from([("value".into(), Value::String("x".repeat(62 << 10).into()))]);
        conn.query_with_params(
            "UNWIND range(1,512) AS i CREATE (:Payload {id:i, body:$value})",
            params,
        )?;
        drop(conn);
        db.checkpoint()?;
    }
    Database::clone(
        uri,
        &output,
        CloneOptions {
            to_snapshot_format: Some(SnapshotCodecKind::Json),
            ..CloneOptions::default()
        },
    )?;
    Ok(())
}
