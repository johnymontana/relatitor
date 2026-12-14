//! Query results, typed (issue #6, ADR-0020).
//!
//! A [`ResultSet`] keeps the type of every value Relate returns, so the
//! table, the graph, the inspector and the lenses can draw each one by type
//! (story L1), and the Raw tab can show it as JSON (story Q2). `EXPLAIN` and
//! `PROFILE` add a [`Plan`] and [`Notification`]s (story Q3).
//!
//! These types do not depend on the engine crate. The desktop engine's
//! results are converted in [`crate::engine::convert`]; the web engine
//! (ADR-0013) will produce the same types.

mod display;
mod graph;
mod notification;
mod plan;
mod set;
#[cfg(not(target_arch = "wasm32"))]
pub mod table;
mod temporal;
mod value;
mod zoned;

pub use display::{
    Align, CAPTION_KEYS, Folded, HIDDEN_COUNT_LIMIT, Link, LinkKind, MAX_LINK_LEN, align, as_link,
    bytes_summary, collection_summary, duration_in_words, fold_text, format_float, format_integer,
    group_thousands, node_caption, path_caption, point_text, readable_date, readable_datetime,
    readable_local_datetime, readable_local_time, readable_time, relationship_caption,
};
pub use graph::Graph;
pub use notification::{Category, Notification, Severity};
pub use plan::{Operator, Plan, PlanRow};
pub use set::{Column, ColumnType, QueryKind, ResultSet, Timings};
pub use temporal::{Date, DateTime, Duration, LocalDateTime, LocalTime, Time};
pub use value::{
    Map, Node, Path, Point, Relationship, Uuid, Value, Vector, VectorCoordinateType,
    VectorCoordinates,
};
pub use zoned::{Tz, parse_zone, readable_datetime_in, to_zone};
