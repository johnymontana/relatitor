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
    ontology,
    result::{Node, Value},
    search::{self, FALLBACK_HITS, HITS_PER_INDEX, LabelScan, SearchPlan},
    session::{CancelToken, RunOptions, Session, SessionError},
};

#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    Initial(Option<(&'a meaning::Scan, usize)>),
    SelectedFields,
}

pub(super) fn read(
    session: &Session,
    cancel: &CancelToken,
    target: &Target,
    text: &str,
    settings: Option<&Path>,
    scope: Scope<'_>,
) -> Result<Report, SessionError> {
    let origin = Origin::capture(session, settings).map_err(|_| SessionError::Unsupported {
        message: "The selected database cannot be verified.".into(),
    })?;
    let catalog = wait(Catalog::load(session, RunOptions::background()), cancel)?;
    let document = wait(ontology::observe(session), cancel).map(Arc::new);
    let mapping = match wait(
        evidence::mapping::inspect_catalog(session, &catalog, document.clone()),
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
    let meaning = match scope {
        Scope::Initial(Some((scan, i))) => {
            scan.in_snapshot(i, session, &origin, &catalog, document, cancel)
        }
        _ => Err(meaning::Issue::NotRequested),
    };
    let mut report = Report {
        origin,
        hits: Vec::new(),
        text: Vec::new(),
        omitted: Vec::new(),
        vector_indexes: meaning::declared_indexes(&catalog).len(),
        meaning,
        limited: mapping.is_err() || mapping_issue.is_some(),
        partial: false,
        applied_mapping: valid.cloned(),
        mapping,
        mapping_issue,
    };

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
    let sources = match scope {
        Scope::Initial(_) => sources(&catalog, &target.fields, valid, &fields),
        Scope::SelectedFields => target.fields.iter().map(scan).collect(),
    };
    let mut found = report.text_matches(session, cancel, &fields, sources, text)?;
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
        report.limited |= trace.truncated || trace.neighbours_truncated || graph_error.is_some();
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
    report.omitted = fields;
    report.update_coverage();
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
    fn update_coverage(&mut self) {
        self.omitted.retain(|field| {
            !self
                .text
                .iter()
                .any(|r| r.matches.is_ok() && covers(&r.source, field))
        });
        self.partial = self.limited
            || !self.omitted.is_empty()
            || self.text.is_empty()
            || self
                .text
                .iter()
                .any(|read| read.matches.is_err() || read.capped);
    }

    /// Never reorder earlier hits. Selection and citation positions refer
    /// to them. Across snapshots the whole record must agree, not just its id.
    pub(super) fn extend_fields(&mut self, more: Report) {
        for hit in more.hits {
            if let Some(old) = self
                .hits
                .iter_mut()
                .find(|old| old.trace.hit.node == hit.trace.hit.node)
            {
                old.reasons.extend(hit.reasons);
            } else {
                self.hits.push(hit);
            }
        }
        for read in more.text {
            self.text.retain(|old| old.source != read.source);
            self.text.push(read);
        }
        self.limited |= more.limited;
        self.update_coverage();
    }

    fn semantic_matches(&mut self, found: &mut Vec<Candidate>) {
        let indexes = match &self.meaning {
            Ok(indexes) => indexes,
            Err(issue) => {
                self.limited |= *issue != meaning::Issue::NotRequested;
                return;
            }
        };
        for index in indexes {
            let (Some(model), meaning::State::Complete(hits)) = (index.model(), &index.state)
            else {
                self.limited = true;
                continue;
            };
            self.limited |= hits.len() >= DEFAULT_NEIGHBOURS;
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
        fields: &[Field],
        sources: Vec<SearchSource>,
        text: &str,
    ) -> Result<Vec<Candidate>, SessionError> {
        let mut found = Vec::new();
        self.limited |= sources.len() > MAX_TEXT_READS;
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
                                self.limited = true;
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
            self.text.push(read);
        }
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
        model::{Embedding, RecordedClient, RecordedReply, RecordedRequest, Usage},
        session::Location,
    };

    const ONTOLOGY: &str = "CALL db.ontology.get()";
    const EXCERPT: &str = "legacy download endpoint";
    const WORDING: &str = "Keep the legacy download endpoint available through 2.4";

    const INDEX: &str = "decision_embedding";
    const CREATE_SECOND_INDEX: &str = "
        CREATE VECTOR INDEX decision_embedding FOR (d:Decision) ON (d.embedding)
        OPTIONS {indexConfig:{`vector.dimensions`:4,`vector.similarity_function`:'cosine'}};
        MATCH (d:Decision) SET d.embedding = vector([1.0,0.0,0.0,0.0],4,FLOAT32),
            d.embeddingModel = 'text-embedding-3-small'";

    fn write(path: &Path, script: &str) {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        store::run_script(&mut db.connect().unwrap(), script).unwrap();
        db.checkpoint().unwrap();
    }

    #[test]
    fn identifier_search_reads_only_the_requested_fields_and_reports_a_disappeared_one() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("coding.rl");
        write(&path, "CREATE (:Task {title:'T-42', id:'T-42'})");
        let row = Registry::default()
            .scan(&Sources {
                recents: vec![path],
                ..Default::default()
            })
            .rows
            .remove(0);
        let (tx, calls) = mpsc::channel();
        let session = Session::open_snapshot(
            &recording::RecordingEngine(tx, None),
            &Location::path(&row.path),
        )
        .unwrap();
        let target = Target {
            row,
            mapping: None,
            fields: vec![Field::new("Task", "id"), Field::new("Task", "gone")],
        };
        let report = read(
            &session,
            &CancelToken::new(),
            &target,
            "T-42",
            None,
            Scope::SelectedFields,
        )
        .unwrap();
        assert_eq!(report.text.len(), 2);
        assert_eq!(report.text[0].matches, Ok(1));
        assert_eq!(report.text[0].limit, FALLBACK_HITS);
        assert!(report.text[1].matches.is_err());
        assert!(report.partial);
        assert!(
            matches!(&report.hits[0].reasons[..], [Reason::Text {field, ..}] if *field == target.fields[0])
        );
        let scans = calls
            .try_iter()
            .filter(|(s, _)| s.contains("CONTAINS"))
            .collect::<Vec<_>>();
        assert_eq!(scans.len(), 1);
        assert!(!scans[0].0.contains("T-42"));
        assert!(scans[0].0.contains('$'));
        assert!(scans[0].1.timeout.is_some());
    }

    fn recorded_search(
        fail: Option<&'static str>,
        semantic: bool,
        change_index: bool,
    ) -> (Report, Vec<String>) {
        let temp = tempfile::tempdir().unwrap();
        let docs = temp.path().join("docs");
        store::build_store(
            &store::repository_root().join("fixtures/src"),
            "agent-context/docs.cypher",
            Some("agent-context/docs.yaml"),
            &docs,
        )
        .unwrap();
        let docs = docs.canonicalize().unwrap();
        if semantic {
            write(&docs, CREATE_SECOND_INDEX);
        }
        let location = Location::path(&docs);
        let session = Session::open_snapshot(&RelateEngine, &location).unwrap();
        let mapping = evidence::inspect(&session).wait().unwrap().suggestions[0]
            .mapping
            .clone();
        drop(session);
        let row = Registry::default()
            .scan(&Sources {
                recents: vec![docs.clone()],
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
        let cancel = CancelToken::new();
        let scan = semantic.then(|| {
            let (tx, calls) = mpsc::channel();
            let session =
                Session::open_snapshot(&recording::RecordingEngine(tx, None), &location).unwrap();
            let plan = meaning::Plan::recorded_snapshot(target.row.clone(), &session, &cancel);
            assert_eq!(plan.models(), [crate::explore::meaning::MODELS[0]]);
            let indexes = &plan.databases()[0].result.as_ref().unwrap().indexes;
            assert_eq!(indexes.len(), 2);
            assert!(
                indexes
                    .iter()
                    .all(|index| matches!(index.state, meaning::State::Ready))
            );
            drop(session);
            assert_metadata_count(
                &calls
                    .try_iter()
                    .map(|(statement, _)| statement)
                    .collect::<Vec<_>>(),
                1,
            );
            let client = RecordedClient::new([RecordedReply::Embedding(Embedding {
                vector: store::AGENT_VECTOR.to_vec(),
                usage: Usage::default(),
            })]);
            let scan = plan
                .verify(None, &cancel)
                .unwrap()
                .prepare(EXCERPT, &client, &cancel);
            assert!(
                client.take_requests()
                    == [RecordedRequest::Embedding {
                        model: crate::explore::meaning::MODELS[0].into(),
                        text: EXCERPT.into(),
                    }]
            );
            if change_index {
                write(&docs, "DROP INDEX decision_embedding");
            }
            scan
        });
        let (tx, calls) = mpsc::channel();
        let session =
            Session::open_snapshot(&recording::RecordingEngine(tx, fail), &location).unwrap();
        let report = read(
            &session,
            &cancel,
            &target,
            EXCERPT,
            None,
            Scope::Initial(scan.as_ref().map(|scan| (scan, 0))),
        )
        .unwrap();
        (
            report,
            calls.try_iter().map(|(statement, _)| statement).collect(),
        )
    }

    fn assert_metadata_count(calls: &[String], dimensions: usize) {
        for (statement, expected) in [
            (crate::catalog::VECTOR_INDEX_OPTIONS, dimensions),
            (ONTOLOGY, 1),
        ] {
            assert_eq!(
                calls.iter().filter(|s| *s == statement).count(),
                expected,
                "{statement}"
            );
        }
    }

    #[test]
    fn passages_first_shows_declared_indexes_without_checking_meaning() {
        let (report, calls) = recorded_search(None, false, false);
        assert_eq!(report.vector_indexes, 1);
        assert!(matches!(report.meaning, Err(meaning::Issue::NotRequested)));
        assert_metadata_count(&calls, 0);
    }

    #[test]
    fn two_indexes_share_snapshot_metadata_and_recheck_changed_targets() {
        let (report, calls) = recorded_search(None, true, false);
        assert_metadata_count(&calls, 1);
        let mut semantic: Vec<_> = report
            .hits
            .iter()
            .flat_map(|hit| &hit.reasons)
            .filter_map(|reason| match reason {
                Reason::Meaning {
                    index, rank, score, ..
                } => Some((index.as_str(), *rank, *score)),
                _ => None,
            })
            .collect();
        semantic.sort_by_key(|(name, _, _)| *name);
        assert_eq!(semantic.len(), 2);
        assert_eq!((semantic[0].0, semantic[0].1), (INDEX, 1));
        assert_eq!((semantic[1].0, semantic[1].1), ("statement_embedding", 1));
        assert_ne!(semantic[0].2, semantic[1].2);
        assert!(report.hits.iter().any(|hit| {
            hit.trace
                .paths
                .iter()
                .any(|path| path.outcome == evidence::Outcome::Source)
        }));

        let (report, calls) = recorded_search(None, true, true);
        assert_metadata_count(&calls, 1);
        let indexes = report.meaning.unwrap();
        assert!(indexes.iter().any(|index| index.choice.index == INDEX
            && matches!(
                index.state,
                meaning::State::Unavailable(meaning::Issue::Changed)
            )));
        assert!(
            indexes
                .iter()
                .any(|index| index.choice.index == "statement_embedding"
                    && matches!(index.state, meaning::State::Complete(_)))
        );
    }

    #[test]
    fn reuses_catalog_and_hit_nodes_for_a_multi_hit_search() {
        let (report, calls) = recorded_search(None, false, false);
        assert_metadata_count(&calls, 0);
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
            let (report, calls) = recorded_search(Some(statement), true, false);
            assert_metadata_count(&calls, 1);
            assert!(report.partial);
            let issue = report.mapping.unwrap_err();
            assert!(issue.contains(statement));
            assert_eq!(report.hits.len(), 3);
            for hit in report.hits {
                assert!(
                    hit.reasons
                        .iter()
                        .any(|reason| matches!(reason, Reason::Text { .. }))
                );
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
