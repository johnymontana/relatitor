//! Consent and dispatch for Fleet searches by meaning.
use super::*;

#[gpui::test]
fn late_send_cannot_replace_a_new_local_search_or_renew_consent(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        demo.shell.update(demo.ui, |s, cx| {
            s.approve_meaning(cx);
            assert!(s.fleet.investigation().unwrap().meaning_check().is_some());
            s.search_locally(cx);
        });
        demo.wait();
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Results));
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
        demo.click("fleet-search-review");
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-search-disclosure").is_some());
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-send");
        demo.wait();
        assert_eq!(recorded.take_requests().len(), 1);
        demo.read(|tab| {
            assert_eq!(
                tab.run.as_ref().unwrap().databases()[0]
                    .report
                    .as_ref()
                    .unwrap()
                    .hits
                    .len(),
                1
            )
        });
    }
}

#[gpui::test]
fn replaced_store_cannot_receive_consent_or_replace_results(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-0");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-review");
        demo.wait();
        let path = demo.read(|tab| tab.rows[0].path.clone());
        // A transient writer observation withdraws consent even if the
        // writer has gone away by the time the user would press Send.
        demo.shell.update(demo.ui, |s, cx| {
            let mut snapshot = Registry::default().scan(&Sources {
                watched_folders: vec![path.parent().unwrap().to_owned()],
                ..Default::default()
            });
            snapshot
                .rows
                .iter_mut()
                .find(|r| r.path == path)
                .unwrap()
                .status = relatitor_core::fleet::Status::WriterActive;
            s.fleet.replace(snapshot, cx);
        });
        demo.ui.run_until_parked();
        demo.read(|tab| assert!(matches!(tab.page, Page::Results)));
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-review");
        demo.wait();
        // A watcher update can also arrive after Send, before the UI
        // receives the worker's final check. The file itself stays ready.
        demo.shell.update(demo.ui, |s, cx| {
            s.approve_meaning(cx);
            assert!(s.fleet.investigation().unwrap().busy());
            s.fleet.check_investigation_selection(true, cx);
            assert!(!s.fleet.investigation().unwrap().busy());
        });
        demo.ui.run_until_parked();
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-review");
        demo.wait();
        let old = path.with_extension("old");
        fs::rename(&path, &old).unwrap();
        fs::copy(old, &path).unwrap();
        demo.click("fleet-search-send");
        demo.wait();
        assert!(recorded.take_requests().is_empty());
        demo.read(|tab| {
            assert!(tab.notice.as_ref().unwrap().contains("changed"));
            assert_eq!(tab.selected.len(), 1);
            assert!(tab.selected[0].reference(tab).is_ok());
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
    }
}

fn assert_review_invalidated(
    cx: &mut TestAppContext,
    change: impl Fn(&mut Shell, &mut Context<Shell>),
) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        demo.click("fleet-select-1-0");
        let client = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        demo.shell.update(demo.ui, &change);
        demo.wait();
        assert!(client.take_requests().is_empty());
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Results));
            assert_eq!(tab.notice.as_deref(), Some(REVIEW_AGAIN));
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
            assert!(tab.selected[0].reference(tab).is_ok());
        });
    }
}

// set_text emits no input event. Approval and the worker callback must
// each notice the edit without relying on an earlier cancellation.
fn edit_query(shell: &Shell, cx: &mut Context<Shell>) {
    let input = &shell.fleet.investigation().unwrap().query;
    input.update(cx, |input, cx| input.set_text("edited query", cx));
}

#[gpui::test]
fn editing_before_approval_invalidates_the_review(cx: &mut TestAppContext) {
    assert_review_invalidated(cx, |s, cx| {
        edit_query(s, cx);
        s.approve_meaning(cx);
        assert!(!s.fleet.investigation().unwrap().busy());
    });
}

#[gpui::test]
fn editing_during_verification_invalidates_the_review(cx: &mut TestAppContext) {
    assert_review_invalidated(cx, |s, cx| {
        s.approve_meaning(cx);
        assert!(s.fleet.investigation().unwrap().meaning_check().is_some());
        edit_query(s, cx);
    });
}

#[gpui::test]
fn replacing_a_target_without_changing_the_count_invalidates_the_review(cx: &mut TestAppContext) {
    assert_review_invalidated(cx, |s, cx| {
        s.approve_meaning(cx);
        assert!(s.fleet.investigation().unwrap().meaning_check().is_some());
        let table = &mut s.fleet.table;
        table.click(1, true, false);
        table.click(3, true, false);
        assert_eq!(table.selected().len(), 2);
    });
}

#[gpui::test]
fn approval_sends_the_reviewed_text_once_per_distinct_model(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        // Docs and its copy use small. A third store uses large.
        change_store(
            &demo._dir.0.join("agents/exporter.rl"),
            "CREATE VECTOR INDEX samples FOR (n:Sample) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:4}};
             CREATE (:Sample {v:vector([0.5,1.0,0.5,-0.5],4,FLOAT32), embedding_model:'text-embedding-3-large'});",
        );
        demo.click("fleet-check-0");
        demo.click("fleet-search");
        let client = Arc::new(RecordedClient::new([0, 1].map(|_| {
            RecordedReply::Embedding(Embedding {
                vector: AGENT_VECTOR.to_vec(),
                usage: Usage::default(),
            })
        })));
        let text = "  Export API?  ";
        demo.shell.update(demo.ui, |s, cx| {
            let tab = s.fleet.investigation_mut().unwrap();
            tab.client = client.clone();
            tab.query.update(cx, |input, cx| input.set_text(text, cx));
        });
        demo.click("fleet-search-review");
        demo.wait();
        assert!(client.take_requests().is_empty());
        let models = ["text-embedding-3-small", "text-embedding-3-large"];
        demo.read(|tab| {
            let Page::Consent(p) = &tab.page else {
                panic!("no disclosure")
            };
            assert_eq!(p.text(), text);
            assert_eq!(p.plan().models(), models);
        });
        demo.click("fleet-search-send");
        demo.wait();
        assert!(
            client.take_requests()
                == models.map(|model| RecordedRequest::Embedding {
                    model: model.into(),
                    text: text.into(),
                })
        );
        demo.read(|tab| assert_eq!(tab.text, text));
    }
}

#[gpui::test]
fn rejected_review_preserves_local_work_and_refresh_rejects_old_rows(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        let recorded = demo.record();
        let old = demo.read(|tab| tab.results_id.clone());
        demo.shell.update(demo.ui, |s, cx| {
            s.search_locally(cx);
            let tab = s.fleet.investigation_mut().unwrap();
            let Some(Check::Local(job)) = &tab.job else {
                panic!()
            };
            let job = job.clone();
            tab.unavailable.insert(0, Status::Unknown);
            s.review_meaning(cx);
            let tab = s.fleet.investigation_mut().unwrap();
            assert!(!job.is_cancelled());
            assert!(matches!(tab.job, Some(Check::Local(_))));
            tab.unavailable.clear();
        });
        demo.wait();
        demo.read(|tab| {
            assert!(tab.database_at(&old, 0).is_none());
            assert!(tab.result_at(&old, 0).is_none());
            assert!(tab.result_at(&tab.results_id, 0).is_some());
            assert!(tab.database_at(&tab.results_id, usize::MAX).is_none());
            assert!(tab.result_at(&tab.results_id, usize::MAX).is_none());
        });
        assert!(recorded.take_requests().is_empty());
    }
}
