//! Vectors lens metadata and interactions (#92). The projection is never
//! used to measure similarity. It supplies screen locations only.
use std::collections::HashMap;
use std::sync::Arc;

use super::{
    PropertyKind, TypeProfile,
    filter::{CompiledFilter, Filter, FilterError, Output, compile},
    projection::{Point, Projection, Property},
};
use crate::{
    catalog::Owner,
    graph::{
        LABEL_SLOTS,
        style::{GroupChip, colour_groups},
    },
    inspect::similar::{MAX_NEIGHBOURS, SimilarHit, SimilarSearch},
    query::QueryRequest,
    result::{
        Map, ResultSet, Value, group_thousands,
        table::{RankedTable, cell_text},
    },
    session::{Params, Pending, RunOptions, Session, SessionError},
};

pub fn properties(profile: &TypeProfile) -> Vec<Property> {
    profile
        .vectors()
        .filter_map(|item| {
            let Owner::Label(label) = &item.owner else {
                return None;
            };
            let PropertyKind::Vector {
                dimension: Some(dimension),
                ..
            } = item.kind
            else {
                return None;
            };
            (dimension > 0).then(|| Property {
                label: label.clone(),
                name: item.property.clone(),
                dimension,
            })
        })
        .collect()
}

pub fn colours(profile: &TypeProfile, label: &str) -> Vec<String> {
    profile
        .properties
        .iter()
        .filter(|p| {
            matches!(&p.owner,Owner::Label(l) if l==label)
                && !matches!(
                    p.kind,
                    PropertyKind::Vector { .. }
                        | PropertyKind::LongText
                        | PropertyKind::Point { .. }
                )
        })
        .map(|p| p.property.clone())
        .collect()
}

/// Prefer a compact category covering a meaningful share of the label.
/// The explicit picker still offers all colour properties and Label.
pub fn default_colour(profile: &TypeProfile, label: &str) -> Option<String> {
    profile
        .properties
        .iter()
        .filter(|p| {
            matches!(&p.owner, Owner::Label(l) if l == label) && p.kind == PropertyKind::Plain
        })
        .map(|p| (p, p.category_coverage * p.share))
        .filter(|(_, coverage)| *coverage >= 0.25)
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(p, _)| p.property.clone())
}

/// One point's colour is a group, never the magnitude of an amount.
#[derive(Debug, Clone)]
pub struct Dot {
    pub point: Point,
    pub slot: u32,
}

#[derive(Debug)]
pub struct Plot {
    pub projection: Arc<Projection>,
    pub dots: Vec<Dot>,
    pub legend: Vec<GroupChip>,
    centre: XY,
    span: XY,
}

pub fn metadata(
    filter: &Filter,
    projection: &Projection,
    colour: Option<&str>,
) -> Result<CompiledFilter, FilterError> {
    compile(
        filter,
        &Output::Scatter {
            ids: projection.points.iter().map(|p| p.id).collect(),
            colour: colour.map(str::to_owned),
        },
    )
}

pub fn read(
    session: &Session,
    projection: Arc<Projection>,
    filter: Filter,
    colour: Option<String>,
    options: RunOptions,
) -> Pending<Plot> {
    session.submit(move |engine, cancel| {
        let query = metadata(&filter, &projection, colour.as_deref()).map_err(|e| {
            SessionError::Unsupported {
                message: e.to_string(),
            }
        })?;
        let options = RunOptions {
            safe_mode: None,
            ..options.as_background()
        };
        let result = super::Runner::new(engine, &options, cancel).filtered(&query)?;
        let mut values = HashMap::new();
        for row in result.rows {
            let [Value::Integer(id), value] = row.as_slice() else {
                return Err(SessionError::Engine {
                    message: "The scatter read returned an unexpected row.".into(),
                });
            };
            values.insert(
                *id,
                if colour.is_some() {
                    value.clone()
                } else {
                    Value::String(filter.label.clone())
                },
            );
        }
        Ok(Plot::build(projection, &values))
    })
}

pub const SHOW_TABLE: &str = "MATCH (n) WHERE id(n) IN $ids RETURN id(n) AS id, labels(n) AS labels, properties(n) AS properties LIMIT $limit";

pub const SHOW_NODES: &str = "MATCH (n) WHERE id(n) IN $ids RETURN n LIMIT $limit";

pub const SHOW_RANKED: &str = "UNWIND $selection.hits AS hit MATCH (node) WHERE id(node) = hit.id \
RETURN hit.rank AS rank, hit.score AS score, node ORDER BY rank LIMIT $limit";

#[derive(Debug, Clone, PartialEq, Eq)]
struct RankingColumns {
    rank: &'static str,
    score: &'static str,
    node: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedOrigin {
    pub search: SimilarSearch,
    pub caption: String,
    columns: RankingColumns,
}

#[derive(Clone)]
pub struct RankedSelection {
    pub params: Params,
    pub origin: RankedOrigin,
}

/// Preserve the index's order (including ties) and exact scores. Only the
/// node ids need a fresh read. Never forward a search vector or prompt.
pub fn ranked_neighbours(
    hits: &[SimilarHit],
    search: SimilarSearch,
    caption: String,
) -> RankedSelection {
    let hits: Vec<_> = hits
        .iter()
        .take(MAX_NEIGHBOURS)
        .enumerate()
        .map(|(i, hit)| {
            Value::Map(Map::from([
                ("id".into(), Value::Integer(hit.node.id)),
                ("rank".into(), Value::Integer(i as i64 + 1)),
                ("score".into(), Value::Float(hit.score)),
            ]))
        })
        .collect();
    RankedSelection {
        params: Params::from([
            ("limit".into(), Value::Integer(hits.len() as i64)),
            (
                "selection".into(),
                Value::Map(Map::from([("hits".into(), Value::List(hits))])),
            ),
        ]),
        origin: RankedOrigin {
            search,
            caption,
            columns: RankingColumns {
                rank: "rank",
                score: "score",
                node: "node",
            },
        },
    }
}

/// Resolve the projected roles against the returned columns, regardless of
/// their order. Ordinary requests have no ranked roles.
pub fn ranked_table(request: &QueryRequest, rows: &ResultSet) -> Option<RankedTable> {
    let origin = request.ranked_origin.as_ref()?;
    rows.column_index(origin.columns.rank)?;
    rows.column_index(origin.columns.node)?;
    Some(RankedTable {
        source: origin.caption.clone(),
        score_column: Some(rows.column_index(origin.columns.score)?),
    })
}

/// Graph and unranked Table selections only need the node ids.
pub fn selected_nodes(ids: &[i64]) -> Params {
    Params::from([
        (
            "ids".to_owned(),
            Value::List(ids.iter().map(|id| Value::Integer(*id)).collect()),
        ),
        ("limit".to_owned(), Value::Integer(ids.len() as i64)),
    ])
}

impl Plot {
    fn build(projection: Arc<Projection>, values: &HashMap<i64, Value>) -> Self {
        let (groups, _) = colour_groups(values.values().filter(|v| !matches!(v, Value::Null)));
        let mut legend: Vec<_> = groups
            .into_iter()
            .map(|(value, slot)| GroupChip {
                value,
                slot,
                count: 0,
            })
            .collect();
        let mut others = 0;
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        let dots = projection
            .points
            .iter()
            .filter_map(|point| {
                let value = values.get(&point.id)?;
                let text = cell_text(value);
                let slot = if let Some(group) = legend
                    .iter_mut()
                    .find(|g| g.value == text && !matches!(value, Value::Null))
                {
                    group.count += 1;
                    group.slot
                } else {
                    others += 1;
                    LABEL_SLOTS
                };
                for (i, v) in [point.x, point.y].into_iter().enumerate() {
                    low[i] = low[i].min(v);
                    high[i] = high[i].max(v);
                }
                Some(Dot {
                    point: *point,
                    slot,
                })
            })
            .collect::<Vec<_>>();
        if others > 0 {
            legend.push(GroupChip {
                value: "Other".into(),
                slot: LABEL_SLOTS,
                count: others,
            });
        }
        if dots.is_empty() {
            low = [0.; 2];
            high = [0.; 2];
        }
        let centre = std::array::from_fn(|i| (high[i] + low[i]) / 2.);
        let span = std::array::from_fn(|i| high[i] - low[i]);
        Self {
            projection,
            dots,
            legend,
            centre,
            span,
        }
    }

    pub fn in_view(&self, size: XY, view: View) -> usize {
        if !view.can_clip() {
            return self.dots.len();
        }
        let screen = self.screen(size, view);
        self.dots
            .iter()
            .filter(|dot| {
                let [x, y] = screen.position(dot.point);
                x >= 0. && y >= 0. && x < size[0] && y < size[1]
            })
            .count()
    }

    pub fn visible_count(&self, visible: usize) -> Option<String> {
        visible_words(visible, self.projection.points.len())
    }

    pub fn note(&self) -> String {
        let p = &self.projection;
        let sample = sample_words(p.points.len(), p.eligible);
        let skipped = p.skipped_zero + p.skipped_dimension + p.skipped_invalid;
        let excluded = if skipped > 0 {
            format!(
                " {} zero, invalid or mismatched vectors skipped.",
                group_thousands(skipped)
            )
        } else {
            String::new()
        };
        format!(
            "{sample} PCA keeps {:.1}% of variance. Positions are a rough guide. Neighbours use all {} dimensions.{excluded}",
            p.variance.iter().sum::<f64>() * 100.,
            group_thousands(p.property.dimension)
        )
    }

    pub fn screen(&self, size: XY, view: View) -> Screen {
        let scale = (0..2)
            .filter(|i| self.span[*i] > 0.)
            .map(|i| (size[i] - 64.).max(1.) / self.span[i])
            .reduce(f64::min)
            .unwrap_or(1.)
            * view.zoom;
        Screen {
            origin: std::array::from_fn(|i| size[i] / 2. + view.pan[i]),
            centre: self.centre,
            scale,
        }
    }
}

fn visible_words(visible: usize, projected: usize) -> Option<String> {
    (visible < projected).then(|| format!("{} in view", group_thousands(visible)))
}

fn sample_words(projected: usize, eligible: usize) -> String {
    let total = group_thousands(eligible);
    if projected < eligible {
        format!(
            "Showing a sample of {} of {total} vectors.",
            group_thousands(projected)
        )
    } else if eligible == 1 {
        "1 vector.".to_owned()
    } else {
        format!("{total} vectors.")
    }
}

pub type XY = [f64; 2];

#[derive(Debug, Clone, Copy)]
pub struct View {
    pub pan: XY,
    zoom: f64,
}
impl Default for View {
    fn default() -> Self {
        Self {
            pan: [0., 0.],
            zoom: 1.,
        }
    }
}
impl View {
    /// A fitted or zoomed-out, centred plot shows every filtered point.
    pub fn can_clip(self) -> bool {
        self.zoom > 1. || self.pan != [0., 0.]
    }

    /// Keep the point under the pointer fixed.
    pub fn zoom(&mut self, at: XY, size: XY, factor: f64) {
        let old = self.zoom;
        self.zoom = (self.zoom * factor).clamp(0.1, 80.);
        for i in 0..2 {
            let delta = at[i] - size[i] / 2.;
            self.pan[i] = delta - (delta - self.pan[i]) * self.zoom / old;
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Screen {
    origin: XY,
    centre: XY,
    scale: f64,
}
impl Screen {
    pub fn position(&self, point: Point) -> XY {
        [
            self.origin[0] + (point.x - self.centre[0]) * self.scale,
            self.origin[1] - (point.y - self.centre[1]) * self.scale,
        ]
    }

    pub fn pick(&self, dots: &[Dot], at: XY) -> Option<i64> {
        dots.iter()
            .filter_map(|dot| {
                let [x, y] = self.position(dot.point);
                let d = (x - at[0]).hypot(y - at[1]);
                (d <= 8.).then_some((d, dot.point.id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    pub fn lasso(&self, dots: &[Dot], path: &[XY]) -> Vec<i64> {
        if path.len() < 3 {
            return Vec::new();
        }
        dots.iter()
            .filter(|dot| {
                let [x, y] = self.position(dot.point);
                let mut inside = false;
                let mut prev = path[path.len() - 1];
                for &next in path {
                    if (prev[1] > y) != (next[1] > y)
                        && x < (next[0] - prev[0]) * (y - prev[1]) / (next[1] - prev[1]) + prev[0]
                    {
                        inside = !inside;
                    }
                    prev = next;
                }
                inside
            })
            .map(|dot| dot.point.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranked_neighbours_cap_hits() {
        use crate::{inspect::similar::SimilarSource, result::Node};
        let hit = SimilarHit {
            node: Node {
                id: 1,
                labels: vec![],
                properties: Map::new(),
            },
            score: 0.5,
        };
        let ranked = ranked_neighbours(
            &vec![hit; MAX_NEIGHBOURS + 1],
            SimilarSearch {
                index: "item_embedding".into(),
                source: SimilarSource::Meaning,
            },
            "Search by meaning".into(),
        );
        assert_eq!(
            ranked.params["limit"],
            Value::Integer(MAX_NEIGHBOURS as i64)
        );
    }

    #[test]
    fn ranked_neighbours_keep_ties_and_full_scores_in_safe_mode() {
        use crate::{
            engine::RelateEngine, inspect::similar::SimilarSource, result::Node, session::Location,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.rl");
        let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
        writer
            .run_in_transaction(
                vec![("CREATE (:Item), (:Item), (:Item)".into(), Params::new())],
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap();
        drop(writer);
        let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        assert!(session.safe_mode());
        let hits =
            [(2, 0.765_012_345_678_912_3), (0, 0.5), (1, 0.5)].map(|(id, score)| SimilarHit {
                node: Node {
                    id,
                    labels: vec!["Item".into()],
                    properties: Map::new(),
                },
                score,
            });
        let selection = ranked_neighbours(
            &hits,
            SimilarSearch {
                index: "item_embedding".into(),
                source: SimilarSource::Node(18),
            },
            "Item 18".into(),
        );
        assert_eq!(selection.params["limit"], Value::Integer(3));
        let mut request = QueryRequest {
            statement: SHOW_RANKED.into(),
            params: selection.params,
            ranked_origin: Some(selection.origin),
            kind: crate::query::RunKind::Run,
            options: RunOptions::default(),
        };
        let result = session
            .run(SHOW_RANKED, request.params.clone(), RunOptions::default())
            .wait()
            .unwrap();
        let ranked = ranked_table(&request, &result).unwrap();
        assert_eq!(ranked.source, "Item 18");
        assert_eq!(ranked.score_column, Some(1));
        request.ranked_origin = None;
        assert!(ranked_table(&request, &result).is_none());
        assert_eq!(result.rows.len(), hits.len());
        for (i, hit) in hits.iter().enumerate() {
            assert_eq!(
                result.rows[i],
                [
                    Value::Integer(i as i64 + 1),
                    Value::Float(hit.score),
                    Value::Node(hit.node.clone())
                ]
            );
        }
    }

    #[test]
    fn vector_counts_group_thousands_and_only_repeat_changed_totals() {
        assert_eq!(
            sample_words(20000, 45336),
            "Showing a sample of 20,000 of 45,336 vectors."
        );
        assert_eq!(visible_words(20000, 20000), None);
        assert_eq!(visible_words(1453, 20000).as_deref(), Some("1,453 in view"));
        assert_eq!(sample_words(2541, 2541), "2,541 vectors.");
        assert_eq!(visible_words(2, 2541).as_deref(), Some("2 in view"));
    }

    #[test]
    fn six_groups_collapse_and_interaction_obeys_the_view() {
        let p = Arc::new(Projection {
            property: Property {
                label: "Label".into(),
                name: "vec".into(),
                dimension: 42,
            },
            points: (0..8)
                .map(|id| Point {
                    id,
                    x: id as f64,
                    y: 0.,
                })
                .collect(),
            variance: [0.25, 0.15],
            eligible: 9,
            skipped_zero: 1,
            skipped_invalid: 0,
            skipped_dimension: 0,
        });
        let values = (0..8)
            .map(|id| {
                (
                    id,
                    if id == 7 {
                        Value::Null
                    } else {
                        Value::Integer(id % 6)
                    },
                )
            })
            .collect();
        let plot = Plot::build(p, &values);
        assert_eq!(plot.legend.len(), 6);
        assert_eq!(
            plot.legend.iter().map(|g| g.slot).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, LABEL_SLOTS]
        );
        assert_eq!(plot.legend[0].count, 2);
        assert_eq!(plot.legend[5].count, 2);
        assert!(plot.note().contains("40.0%"));
        assert!(plot.note().contains("sample"));
        let mut view = View::default();
        let size = [540., 290.];
        let screen = plot.screen(size, view);
        let at = screen.position(plot.dots[2].point);
        assert_eq!(plot.in_view(size, view), 8);
        view.zoom(at, size, 2.);
        assert!(plot.in_view(size, view) < 8);
        let screen = plot.screen(size, view);
        assert_eq!(screen.pick(&plot.dots, at), Some(2));
        let [x, y] = at;
        let ids = screen.lasso(
            &plot.dots,
            &[
                [x - 10., y - 10.],
                [x + 10., y - 10.],
                [x + 10., y + 10.],
                [x - 10., y + 10.],
            ],
        );
        assert_eq!(ids, [2]);
    }
}
