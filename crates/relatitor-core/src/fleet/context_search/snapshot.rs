//! Everything here runs on one bounded Fleet worker. In particular, a local
//! node id is only ever used in the session which supplied it.

use std::path::Path;
use std::sync::Arc;

use super::{
    Field, Hit, MAX_TEXT_READS, Reason, Report, SearchSource, Target, TextRead, evidence, meaning,
};
use crate::{
    catalog::{Catalog, base_types},
    fleet::{
        evidence::{Mapping, Record, Trace},
        read::wait,
        references::Origin,
    },
    inspect::similar::DEFAULT_NEIGHBOURS,
    result::{Node, Value},
    search::{self, FALLBACK_HITS, HITS_PER_INDEX, LabelScan, SearchPlan},
    session::{CancelToken, RunOptions, Session, SessionError},
};

pub(super) fn read(
    session: &Session,
    cancel: &CancelToken,
    target: &Target,
    text: &str,
    settings: Option<&Path>,
    scan: Option<(&meaning::Scan, usize)>,
) -> Result<Report, SessionError> {
    let origin = Origin::capture(session, settings).map_err(|_| SessionError::Unsupported {
        message: "The selected database cannot be verified.".into(),
    })?;
    let catalog = wait(Catalog::load(session, RunOptions::background()), cancel)?;
    let mapping = match wait(
        evidence::mapping::inspect_catalog(session, &catalog),
        cancel,
    ) {
        Ok(report) => Ok(Arc::new(report)),
        Err(SessionError::Cancelled) => return Err(SessionError::Cancelled),
        Err(error) => Err(error.to_string()),
    };
    let mapping_issue = target.mapping.as_ref().and_then(|m| {
        mapping
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|r| r.validate(m))
            .err()
    });
    let valid = target.mapping.as_ref().filter(|_| mapping_issue.is_none());
    let meaning = match scan {
        Some((scan, i)) => scan.in_snapshot(i, session, &origin, &catalog, cancel),
        None => Err(meaning::Issue::NotRequested),
    };
    let mut report = Report {
        origin,
        hits: Vec::new(),
        text: Vec::new(),
        omitted: Vec::new(),
        meaning,
        partial: mapping.is_err() || mapping_issue.is_some(),
        mapping,
        mapping_issue,
    };

    let mut found = report.text_matches(session, cancel, &catalog, target, valid, text)?;
    report.semantic_matches(&mut found);
    for candidate in found {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let (trace, graph_error) = match wait(
            evidence::trace_candidate(
                session,
                candidate.node.clone(),
                valid.cloned(),
                report
                    .mapping_issue
                    .clone()
                    .or_else(|| report.mapping.as_ref().err().cloned()),
            ),
            cancel,
        ) {
            Ok(trace) => (trace, None),
            Err(SessionError::Cancelled) => return Err(SessionError::Cancelled),
            Err(e) => (
                Trace {
                    location: session.store().location.clone(),
                    hit: Record::new(candidate.node, None),
                    paths: Vec::new(),
                    truncated: false,
                    neighbours: Vec::new(),
                    neighbours_truncated: false,
                    mapping_issue: None,
                },
                Some(e.to_string()),
            ),
        };
        report.partial |= trace.truncated || trace.neighbours_truncated || graph_error.is_some();
        report.hits.push(Hit {
            context: target.row.context_name(),
            origin: report.origin.clone(),
            passage: candidate
                .passage
                .unwrap_or_else(|| passage(&trace.hit, target, text)),
            reasons: candidate.reasons,
            trace,
            graph_error,
        });
    }
    Ok(report)
}

fn passage(record: &Record, target: &Target, text: &str) -> String {
    let chosen = record
        .field
        .iter()
        .chain(&target.fields)
        .filter(|f| record.node.labels.contains(&f.label))
        .map(|f| f.property.as_str());
    chosen
        .chain(["text", "body", "content", "summary", "result"])
        .chain(search::NAME_LIKE)
        .find_map(|key| record.text(key))
        .map(|s| search::snippet(s, text, search::SNIPPET_WIDTH))
        .unwrap_or_else(|| format!("#{}", record.node.id))
}

struct Candidate {
    node: Node,
    reasons: Vec<Reason>,
    passage: Option<String>,
}

fn add(found: &mut Vec<Candidate>, node: Node, reason: Reason, passage: Option<String>) {
    if let Some(existing) = found.iter_mut().find(|hit| hit.node.id == node.id) {
        existing.reasons.push(reason);
    } else {
        found.push(Candidate {
            node,
            reasons: vec![reason],
            passage,
        });
    }
}

impl Report {
    fn semantic_matches(&mut self, found: &mut Vec<Candidate>) {
        let indexes = match &self.meaning {
            Ok(indexes) => indexes,
            Err(issue) => {
                self.partial |= *issue != meaning::Issue::NotRequested;
                return;
            }
        };
        for index in indexes {
            let (Some(model), meaning::State::Complete(hits)) = (index.model(), &index.state)
            else {
                self.partial = true;
                continue;
            };
            self.partial |= hits.len() >= DEFAULT_NEIGHBOURS;
            for (i, hit) in hits.iter().enumerate() {
                add(
                    found,
                    hit.node.clone(),
                    Reason::Meaning {
                        index: index.choice.index.clone(),
                        model,
                        rank: i + 1,
                        score: hit.score,
                    },
                    None,
                );
            }
        }
    }

    fn text_matches(
        &mut self,
        session: &Session,
        cancel: &CancelToken,
        catalog: &Catalog,
        target: &Target,
        valid: Option<&Mapping>,
        text: &str,
    ) -> Result<Vec<Candidate>, SessionError> {
        let mut found = Vec::new();
        let fields = catalog
            .labels
            .iter()
            .flat_map(|label| {
                label
                    .properties
                    .iter()
                    .filter(|p| base_types(&p.types).contains(&"STRING"))
                    .map(|p| Field::new(&label.name, &p.name))
            })
            .collect::<Vec<_>>();
        let sources = sources(catalog, &target.fields, valid, &fields);
        self.partial |= sources.len() > MAX_TEXT_READS;
        for source in sources.into_iter().take(MAX_TEXT_READS) {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let (plan, limit) = match &source {
                SearchSource::Index(i) => (SearchPlan::Fulltext(vec![i.clone()]), HITS_PER_INDEX),
                SearchSource::Scan(s) => (SearchPlan::Contains(vec![s.clone()]), FALLBACK_HITS),
            };
            // One plan per source preserves separate reasons and partial results.
            let mut read = TextRead {
                source,
                limit,
                matches: Ok(0),
                capped: false,
            };
            if matches!(&read.source, SearchSource::Scan(_))
                && !fields.iter().any(|f| covers(&read.source, f))
            {
                read.matches = Err("No observed string values in this field.".into());
            } else {
                let result = wait(
                    search::search_nodes(
                        session,
                        plan,
                        text.into(),
                        Default::default(),
                        RunOptions::background(),
                    ),
                    cancel,
                );
                match result {
                    Err(SessionError::Cancelled) => return Err(SessionError::Cancelled),
                    Err(e) => read.matches = Err(e.to_string()),
                    Ok(result) => {
                        read.capped = result.capped;
                        let mut count = 0;
                        for hit in result.hits {
                            // The shared CONTAINS scan also casts non-strings.
                            // A mixed field contributes only its actual text.
                            if !matches!(
                                hit.node.properties.get(&hit.property),
                                Some(Value::String(_))
                            ) {
                                self.partial = true;
                                continue;
                            }
                            count += 1;
                            add(
                                &mut found,
                                hit.node,
                                Reason::Text {
                                    field: Field::new(&hit.label, &hit.property),
                                    index: hit.index,
                                    score: hit.score,
                                },
                                Some(hit.snippet),
                            );
                        }
                        read.matches = Ok(count);
                    }
                }
            }
            self.partial |= read.matches.is_err() || read.capped;
            self.text.push(read);
        }
        self.omitted = fields
            .into_iter()
            .filter(|field| {
                !self
                    .text
                    .iter()
                    .any(|r| r.matches.is_ok() && covers(&r.source, field))
            })
            .collect();
        self.partial |= !self.omitted.is_empty() || self.text.is_empty();
        Ok(found)
    }
}

fn sources(
    catalog: &Catalog,
    extra: &[Field],
    valid: Option<&Mapping>,
    fields: &[Field],
) -> Vec<SearchSource> {
    let mut sources = Vec::new();
    for field in valid
        .into_iter()
        .flat_map(|m| std::iter::once(&m.claim).chain(m.steps.iter().map(|s| &s.source)))
        .chain(extra)
    {
        if !sources.iter().any(|s| covers(s, field)) {
            sources.push(scan(field));
        }
    }
    match search::plan(catalog, None) {
        SearchPlan::Fulltext(indexes) => {
            sources.extend(indexes.into_iter().map(SearchSource::Index))
        }
        fallback => {
            if let SearchPlan::Contains(scans) = fallback {
                for item in scans {
                    let source = SearchSource::Scan(item);
                    if !sources.contains(&source) {
                        sources.push(source);
                    }
                }
            }
            // The palette's name-like fields miss observations and messages.
            for field in fields {
                if matches!(
                    field.property.as_str(),
                    "result" | "summary" | "body" | "content"
                ) && !sources.iter().any(|s| covers(s, field))
                {
                    sources.push(scan(field));
                }
            }
        }
    }
    sources
}

fn scan(field: &Field) -> SearchSource {
    SearchSource::Scan(LabelScan {
        label: field.label.clone(),
        property: field.property.clone(),
    })
}

fn covers(source: &SearchSource, field: &Field) -> bool {
    match source {
        SearchSource::Scan(s) => s.label == field.label && s.property == field.property,
        SearchSource::Index(i) => {
            i.labels.contains(&field.label) && i.properties.contains(&field.property)
        }
    }
}

#[test]
fn one_record_keeps_each_models_own_rank_and_score_in_discovery_order() {
    let node = Node {
        id: 1,
        labels: vec!["Observation".into()],
        properties: Default::default(),
    };
    let mut found = Vec::new();
    for (model, rank, score) in [("first", 3, 0.7), ("second", 1, 0.9)] {
        add(
            &mut found,
            node.clone(),
            Reason::Meaning {
                index: model.into(),
                model,
                rank,
                score,
            },
            None,
        );
    }
    assert_eq!(found.len(), 1);
    assert!(matches!(
        found[0].reasons[..],
        [
            Reason::Meaning {
                model: "first",
                rank: 3,
                score: 0.7,
                ..
            },
            Reason::Meaning {
                model: "second",
                rank: 1,
                score: 0.9,
                ..
            }
        ]
    ));
}

#[cfg(test)]
#[path = "../../../tests/support/store.rs"]
mod store;

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::{
        engine::{RelateEngine, recording},
        fleet::{Registry, Sources},
        session::Location,
    };

    const ONTOLOGY: &str = "CALL db.ontology.get()";
    const EXCERPT: &str = "legacy download endpoint";
    const WORDING: &str = "Keep the legacy download endpoint available through 2.4";

    fn recorded_search(fail: Option<&'static str>) -> (Report, Vec<String>) {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("watched");
        let stores = store::agent_context(&folder).unwrap();
        let docs = stores.docs.canonicalize().unwrap();
        let location = Location::path(&docs);
        let session = Session::open_snapshot(&RelateEngine, &location).unwrap();
        let mapping = evidence::inspect(&session).wait().unwrap().suggestions[0]
            .mapping
            .clone();
        drop(session);
        let row = Registry::default()
            .scan(&Sources {
                watched_folders: vec![folder],
                ..Sources::default()
            })
            .rows
            .into_iter()
            .find(|row| row.path == docs)
            .unwrap();
        let mut target = Target::from(row);
        target.mapping = Some(mapping);
        target.fields = vec![
            Field::new("Statement", "text"),
            Field::new("Message", "text"),
            Field::new("Decision", "text"),
        ];
        let (tx, calls) = mpsc::channel();
        let session =
            Session::open_snapshot(&recording::RecordingEngine(tx, fail), &location).unwrap();
        let report = read(&session, &CancelToken::new(), &target, EXCERPT, None, None).unwrap();
        (
            report,
            calls.try_iter().map(|(statement, _)| statement).collect(),
        )
    }

    #[test]
    fn reuses_catalog_and_hit_nodes_for_a_multi_hit_search() {
        let (report, calls) = recorded_search(None);
        assert_eq!(report.hits.len(), 3);
        for statement in [
            "CALL db.schema.nodeTypeProperties()",
            "CALL db.schema.relTypeProperties()",
            crate::catalog::OBSERVED,
            ONTOLOGY,
        ] {
            assert_eq!(
                calls.iter().filter(|s| *s == statement).count(),
                1,
                "{statement}"
            );
        }
        assert!(!calls.iter().any(|s| s == crate::inspect::NODE_BY_ID));
        assert_eq!(
            calls
                .iter()
                .filter(|s| *s == crate::inspect::EXPAND_ALL)
                .count(),
            report.hits.len()
        );

        let hit = report
            .hits
            .iter()
            .find(|h| h.trace.hit.reference.as_deref() == Some("S-1"))
            .unwrap();
        assert!(hit.passage.contains(EXCERPT));
        assert_eq!(hit.trace.hit.text("text"), Some(WORDING));
        assert!(matches!(
            hit.trace.hit.node.properties["date"],
            Value::Date(_)
        ));
        let path = &hit.trace.paths[0];
        assert_eq!(path.outcome, evidence::Outcome::Source);
        assert_eq!(path.steps.len(), 2);
        let links = [("EXTRACTED_FROM", "M-8"), ("CITES", "D-17")];
        for (step, (kind, id)) in path.steps.iter().zip(links) {
            assert!(step.forward);
            assert_eq!(step.relationship.rel_type, kind);
            assert_eq!(step.record.reference.as_deref(), Some(id));
        }
        let source = hit.source_reference(0, 1).unwrap();
        assert_eq!(
            source
                .citation("D-17", "text", 9..9 + EXCERPT.len())
                .unwrap()
                .excerpt(),
            EXCERPT
        );
    }

    #[test]
    fn failed_mapping_reads_keep_text_and_generic_neighbours() {
        for statement in [ONTOLOGY, crate::catalog::OBSERVED] {
            let (report, _) = recorded_search(Some(statement));
            assert!(report.partial);
            let issue = report.mapping.unwrap_err();
            assert!(issue.contains(statement));
            assert_eq!(report.hits.len(), 3);
            for hit in report.hits {
                assert!(matches!(hit.reasons.as_slice(), [Reason::Text { .. }]));
                assert!(hit.graph_error.is_none());
                assert!(!hit.trace.neighbours.is_empty());
                assert_eq!(hit.trace.mapping_issue.as_deref(), Some(issue.as_str()));
                assert!(
                    matches!(hit.trace.paths.as_slice(), [evidence::EvidencePath { outcome: evidence::Outcome::UnknownRoles, steps }] if steps.is_empty())
                );
            }
        }
    }
}
