use super::*;

fn words(text: &str) -> Vec<StartWord> {
    let (words, errors) = parse_start(text);
    assert!(
        errors.is_empty(),
        "unexpected errors for {text:?}: {errors:?}"
    );
    words
}

fn errors(text: &str) -> Vec<StartError> {
    parse_start(text).1
}

fn run(statement: &str) -> StartWord {
    StartWord::Run {
        kind: RunKind::Run,
        statement: statement.to_owned(),
    }
}

#[test]
fn the_words_from_before_issue_244_read_as_they_did() {
    assert_eq!(
        words("query,ask-panel"),
        vec![StartWord::Tab(DatabaseTab::Query), StartWord::AskPanel]
    );
    assert_eq!(
        words("fleet, open:/x, sample, QUERY"),
        vec![
            StartWord::Fleet,
            StartWord::Open(PathBuf::from("/x")),
            StartWord::Sample,
            StartWord::Tab(DatabaseTab::Query),
        ]
    );
    assert_eq!(
        words("settings,palette"),
        vec![StartWord::Settings, StartWord::PaletteCheck]
    );
}

#[test]
fn every_tab_title_is_a_word_in_any_case() {
    for tab in DatabaseTab::ALL {
        assert_eq!(words(tab.title()), vec![StartWord::Tab(tab)]);
        assert_eq!(
            words(&tab.title().to_ascii_uppercase()),
            vec![StartWord::Tab(tab)]
        );
    }
}

#[test]
fn every_simple_word_reads() {
    assert_eq!(
        words(
            "Open-Palette, STYLE ,expand,pin,about,shortcuts,live,compose-demo,Database-Menu,sample,fleet,settings,ask-panel"
        ),
        vec![
            StartWord::OpenPalette,
            StartWord::Style,
            StartWord::Expand,
            StartWord::Pin,
            StartWord::About,
            StartWord::Shortcuts,
            StartWord::Live,
            StartWord::ComposeDemo,
            StartWord::DatabaseMenu,
            StartWord::Sample,
            StartWord::Fleet,
            StartWord::Settings,
            StartWord::AskPanel,
        ]
    );
}

#[test]
fn database_menu_opens_the_menu_and_prints_as_it_reads() {
    assert_eq!(
        words("open:/a.rl,open:/b.rl,query,database-menu"),
        vec![
            StartWord::Open(PathBuf::from("/a.rl")),
            StartWord::Open(PathBuf::from("/b.rl")),
            StartWord::Tab(DatabaseTab::Query),
            StartWord::DatabaseMenu,
        ]
    );
    assert_eq!(StartWord::DatabaseMenu.to_string(), "database-menu");
    assert_eq!(
        errors("database-menu:x")[0].reason,
        "not a start word",
        "it takes no value"
    );
}

#[test]
fn every_word_with_a_value_reads() {
    assert_eq!(
        words(
            "view:graph,VIEW:Table,view:plan,view:raw,select:node:0,select:rel:3,\
             select:relationship:1,select:label:Person,SELECT:TYPE:WORKS_AT,hide:City,\
             save:People sample,popover:namespace,popover:timeout,popover:safe-mode,\
             popover:rows,theme:dark,theme:LIGHT,theme:auto,wait:2.5,wait:0,safe-mode:off,Safe-Mode:ON"
        ),
        vec![
            StartWord::View(StartView::Graph),
            StartWord::View(StartView::Table),
            StartWord::View(StartView::Plan),
            StartWord::View(StartView::Raw),
            StartWord::Select(StartSelect::Node(0)),
            StartWord::Select(StartSelect::Relationship(3)),
            StartWord::Select(StartSelect::Relationship(1)),
            StartWord::Select(StartSelect::Label("Person".to_owned())),
            StartWord::Select(StartSelect::Type("WORKS_AT".to_owned())),
            StartWord::Hide("City".to_owned()),
            StartWord::SaveQuery("People sample".to_owned()),
            StartWord::Popover(StartPopover::Namespace),
            StartWord::Popover(StartPopover::Timeout),
            StartWord::Popover(StartPopover::SafeMode),
            StartWord::Popover(StartPopover::RowLimit),
            StartWord::Theme(ThemeChoice::Dark),
            StartWord::Theme(ThemeChoice::Light),
            StartWord::Theme(ThemeChoice::Auto),
            StartWord::Wait(Duration::from_millis(2500)),
            StartWord::Wait(Duration::ZERO),
            StartWord::SafeMode(false),
            StartWord::SafeMode(true),
        ]
    );
}

#[test]
fn values_keep_their_case_and_paths_their_colons() {
    assert_eq!(
        words("OPEN:/tmp/Review/Basic.rl, hide:MixedCase"),
        vec![
            StartWord::Open(PathBuf::from("/tmp/Review/Basic.rl")),
            StartWord::Hide("MixedCase".to_owned()),
        ]
    );
    assert_eq!(
        words(r"open:C:\stores\basic"),
        vec![StartWord::Open(PathBuf::from(r"C:\stores\basic"))]
    );
}

#[test]
fn the_three_statement_words_read() {
    assert_eq!(
        words("run:RETURN 1;explain:RETURN 2;PROFILE:RETURN 3"),
        vec![
            run("RETURN 1"),
            StartWord::Run {
                kind: RunKind::Explain,
                statement: "RETURN 2".to_owned(),
            },
            StartWord::Run {
                kind: RunKind::Profile,
                statement: "RETURN 3".to_owned(),
            },
        ]
    );
}

#[test]
fn a_statement_keeps_its_commas_and_ends_at_the_semicolon() {
    assert_eq!(
        words("run:MATCH (n:Person) RETURN n, n.name LIMIT 5;view:table"),
        vec![
            run("MATCH (n:Person) RETURN n, n.name LIMIT 5"),
            StartWord::View(StartView::Table),
        ]
    );
    // A comma after the semicolon is skipped; so is the space around it.
    assert_eq!(
        words("run: RETURN 1, 2 ; , view:raw"),
        vec![run("RETURN 1, 2"), StartWord::View(StartView::Raw)]
    );
}

#[test]
fn a_statement_with_no_semicolon_runs_to_the_end() {
    assert_eq!(
        words("query, run:MATCH (a)-[r]->(b) RETURN a, r, b"),
        vec![
            StartWord::Tab(DatabaseTab::Query),
            run("MATCH (a)-[r]->(b) RETURN a, r, b"),
        ]
    );
}

#[test]
fn a_semicolon_inside_quotes_is_part_of_the_statement() {
    assert_eq!(
        words(r#"run:RETURN 'a;b', "c;d", `e;f` AS x;pin"#),
        vec![run(r#"RETURN 'a;b', "c;d", `e;f` AS x"#), StartWord::Pin]
    );
    // An escaped quote does not close the string.
    assert_eq!(
        words(r"run:RETURN 'it\'s; fine' AS x;pin"),
        vec![run(r"RETURN 'it\'s; fine' AS x"), StartWord::Pin]
    );
}

#[test]
fn the_statement_is_kept_verbatim() {
    let statement = "MATCH (n) WHERE n.name = 'x' RETURN n  LIMIT 2";
    assert_eq!(words(&format!("run:{statement};")), vec![run(statement)]);
}

#[test]
fn an_empty_statement_is_an_error() {
    let errors = errors("run:  ;query");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].reason, "the statement is empty");
    assert_eq!(
        parse_start("run:;query").0,
        vec![StartWord::Tab(DatabaseTab::Query)]
    );
}

#[test]
fn unknown_words_and_bad_values_are_errors_and_the_rest_still_read() {
    let (words, errors) = parse_start(
        "query,nonsense,view:tree,select:node:x,select:node:-1,select:thing:1,select:label:,\
         popover:colour,theme:blue,safe-mode:maybe,wait:abc,wait:61,wait:-1,open:,hide:,save:,fleet",
    );
    assert_eq!(
        words,
        vec![StartWord::Tab(DatabaseTab::Query), StartWord::Fleet]
    );
    let bad: Vec<&str> = errors.iter().map(|e| e.word.as_str()).collect();
    assert_eq!(
        bad,
        vec![
            "nonsense",
            "view:tree",
            "select:node:x",
            "select:node:-1",
            "select:thing:1",
            "select:label:",
            "popover:colour",
            "theme:blue",
            "safe-mode:maybe",
            "wait:abc",
            "wait:61",
            "wait:-1",
            "open:",
            "hide:",
            "save:",
        ]
    );
    assert!(errors.iter().all(|e| !e.reason.is_empty()));
}

#[test]
fn empty_words_and_empty_text_are_skipped() {
    assert!(parse_start("").0.is_empty());
    assert!(parse_start("").1.is_empty());
    assert_eq!(
        words(" , query ,, fleet ,"),
        vec![StartWord::Tab(DatabaseTab::Query), StartWord::Fleet]
    );
}

#[test]
fn the_capture_scripts_read() {
    assert_eq!(
        words(
            "open:/tmp/relatitor-review/basic,query,\
             run:MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 25;wait:3"
        ),
        vec![
            StartWord::Open(PathBuf::from("/tmp/relatitor-review/basic")),
            StartWord::Tab(DatabaseTab::Query),
            run("MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 25"),
            StartWord::Wait(Duration::from_secs(3)),
        ]
    );
    assert_eq!(
        words(
            "open:/tmp/relatitor-review/typed,query,\
             run:MATCH (e:Event)-[:HELD_IN]->(p:Place) RETURN e, p, e.on, e.startsAt, p.location LIMIT 20;\
             view:table"
        ),
        vec![
            StartWord::Open(PathBuf::from("/tmp/relatitor-review/typed")),
            StartWord::Tab(DatabaseTab::Query),
            run(
                "MATCH (e:Event)-[:HELD_IN]->(p:Place) RETURN e, p, e.on, e.startsAt, p.location LIMIT 20"
            ),
            StartWord::View(StartView::Table),
        ]
    );
    assert_eq!(
        words(
            "open:/tmp/relatitor-review/basic,query,run:MATCH (n) RETURN n LIMIT 25;\
             select:node:0,expand,hide:City,run:MATCH (p:Person) RETURN p LIMIT 3;save:People sample,pin"
        ),
        vec![
            StartWord::Open(PathBuf::from("/tmp/relatitor-review/basic")),
            StartWord::Tab(DatabaseTab::Query),
            run("MATCH (n) RETURN n LIMIT 25"),
            StartWord::Select(StartSelect::Node(0)),
            StartWord::Expand,
            StartWord::Hide("City".to_owned()),
            run("MATCH (p:Person) RETURN p LIMIT 3"),
            StartWord::SaveQuery("People sample".to_owned()),
            StartWord::Pin,
        ]
    );
    assert_eq!(
        words("open:/tmp/relatitor-review/basic,query,run:MATCH (n) RETURN n;wait:4,theme:light"),
        vec![
            StartWord::Open(PathBuf::from("/tmp/relatitor-review/basic")),
            StartWord::Tab(DatabaseTab::Query),
            run("MATCH (n) RETURN n"),
            StartWord::Wait(Duration::from_secs(4)),
            StartWord::Theme(ThemeChoice::Light),
        ]
    );
}

#[test]
fn each_word_prints_as_it_reads() {
    let text = "query,open:/x,run:RETURN 1, 2;explain:RETURN 3;view:plan,select:rel:2,\
                popover:safe-mode,safe-mode:off,theme:light,wait:1.5,hide:City,save:A name";
    for word in words(text) {
        let printed = word.to_string();
        assert_eq!(words(&printed), vec![word], "{printed}");
    }
}

#[test]
fn save_field_opens_the_name_field_and_prints_as_it_reads() {
    assert_eq!(
        words("open:/x,query,run:MATCH (n) WHERE n.name = $name RETURN n;save-field"),
        vec![
            StartWord::Open(PathBuf::from("/x")),
            StartWord::Tab(DatabaseTab::Query),
            run("MATCH (n) WHERE n.name = $name RETURN n"),
            StartWord::SaveField,
        ]
    );
    assert_eq!(words("SAVE-FIELD"), vec![StartWord::SaveField]);
    assert_eq!(StartWord::SaveField.to_string(), "save-field");
    assert_eq!(words("save-field"), vec![StartWord::SaveField]);
    assert_eq!(
        errors("save-field:x")[0].reason,
        "not a start word",
        "it takes no value"
    );
}

#[test]
fn library_words_name_a_query_and_print_as_they_read() {
    assert_eq!(
        words("save:people,library-copy:people,LIBRARY-RUN: People (2) "),
        vec![
            StartWord::SaveQuery("people".into()),
            StartWord::LibraryCopy("people".into()),
            StartWord::LibraryRun("People (2)".into()),
        ]
    );
    for word in words("library-copy:A name,library-run:A name") {
        let printed = word.to_string();
        assert_eq!(words(&printed), vec![word], "{printed}");
    }
    assert_eq!(errors("library-copy:")[0].reason, "the name is empty");
    assert_eq!(errors("library-run:  ")[0].reason, "the name is empty");
}

#[test]
fn row_menu_names_a_list_and_a_row_and_prints_as_it_reads() {
    assert_eq!(
        words("row-menu:saved:0,ROW-MENU: Library : 2 "),
        vec![
            StartWord::RowMenu {
                library: false,
                index: 0
            },
            StartWord::RowMenu {
                library: true,
                index: 2
            },
        ]
    );
    for word in words("row-menu:saved:3,row-menu:library:0") {
        let printed = word.to_string();
        assert_eq!(words(&printed), vec![word], "{printed}");
    }
    let needs = "row-menu needs saved or library and a row: row-menu:saved:<n>";
    assert_eq!(errors("row-menu:saved")[0].reason, needs);
    assert_eq!(errors("row-menu:history:0")[0].reason, needs);
    assert_eq!(
        errors("row-menu:library:-1")[0].reason,
        "the row is not a whole number from 0"
    );
}

#[test]
fn colour_by_names_a_label_and_a_property() {
    let colour_by = |label: &str, property: &str| StartWord::ColourBy {
        label: label.to_owned(),
        property: property.to_owned(),
    };
    assert_eq!(
        words("Colour-By:Person:name, colour-by: City : country ,style"),
        vec![
            colour_by("Person", "name"),
            colour_by("City", "country"),
            StartWord::Style,
        ]
    );
    let bad: Vec<String> = errors("colour-by:,colour-by:Person,colour-by::name,colour-by:Person:")
        .into_iter()
        .map(|e| e.word)
        .collect();
    assert_eq!(
        bad,
        [
            "colour-by:",
            "colour-by:Person",
            "colour-by::name",
            "colour-by:Person:"
        ]
    );
    let word = colour_by("Person", "name");
    assert_eq!(words(&word.to_string()), vec![word]);
}

#[test]
fn schema_profile_names_a_label_and_a_property() {
    let schema_profile = |label: &str, property: &str| StartWord::SchemaProfile {
        label: label.to_owned(),
        property: property.to_owned(),
    };
    assert_eq!(
        words("open:x,Schema,Schema-Profile:Event:startsAt, schema-profile: City : name "),
        vec![
            StartWord::Open("x".into()),
            StartWord::Tab(DatabaseTab::Schema),
            schema_profile("Event", "startsAt"),
            schema_profile("City", "name"),
        ]
    );
    // Not read as a `profile:` statement.
    assert_eq!(
        words("schema-profile:Event:on,query"),
        vec![
            schema_profile("Event", "on"),
            StartWord::Tab(DatabaseTab::Query),
        ]
    );
    let bad: Vec<String> =
        errors("schema-profile:,schema-profile:Event,schema-profile::on,schema-profile:Event:")
            .into_iter()
            .map(|e| e.word)
            .collect();
    assert_eq!(
        bad,
        [
            "schema-profile:",
            "schema-profile:Event",
            "schema-profile::on",
            "schema-profile:Event:"
        ]
    );
    let word = schema_profile("Event", "startsAt");
    assert_eq!(word.to_string(), "schema-profile:Event:startsAt");
    assert_eq!(words(&word.to_string()), vec![word]);
}

#[test]
fn layout_words_lay_the_graph_out_and_print_as_they_read() {
    assert_eq!(
        words("layout:force, LAYOUT:Hierarchy ,layout: rerun"),
        vec![
            StartWord::Layout(StartLayout::Force),
            StartWord::Layout(StartLayout::Hierarchy),
            StartWord::Layout(StartLayout::Rerun),
        ]
    );
    for layout in [
        StartLayout::Force,
        StartLayout::Hierarchy,
        StartLayout::Rerun,
    ] {
        let word = StartWord::Layout(layout);
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    let bad = errors("layout:grid,layout:,layout,query");
    let read: Vec<(&str, &str)> = bad
        .iter()
        .map(|e| (e.word.as_str(), e.reason.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            ("layout:grid", "the layout is not force, hierarchy or rerun"),
            ("layout:", "the layout is not force, hierarchy or rerun"),
            ("layout", "not a start word"),
        ]
    );
}

#[test]
fn zoom_words_take_a_scale_above_zero_and_print_as_they_read() {
    assert_eq!(
        words("zoom:2.5, ZOOM: 0.4 ,zoom:1"),
        vec![
            StartWord::Zoom(2.5),
            StartWord::Zoom(0.4),
            StartWord::Zoom(1.)
        ]
    );
    assert_eq!(
        words("zoom:2,VIEWPORT"),
        vec![StartWord::Zoom(2.), StartWord::Viewport]
    );
    assert_eq!(StartWord::Viewport.to_string(), "viewport");
    for scale in [2.5, 0.125, 3.] {
        let word = StartWord::Zoom(scale);
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    let bad = errors("zoom:0,zoom:-1,zoom:big,zoom:,zoom:inf,zoom:NaN,zoom");
    let read: Vec<(&str, &str)> = bad
        .iter()
        .map(|e| (e.word.as_str(), e.reason.as_str()))
        .collect();
    let above_zero = "the zoom is not a number above 0";
    assert_eq!(
        read,
        [
            ("zoom:0", above_zero),
            ("zoom:-1", above_zero),
            ("zoom:big", above_zero),
            ("zoom:", above_zero),
            ("zoom:inf", above_zero),
            ("zoom:NaN", above_zero),
            ("zoom", "not a start word"),
        ]
    );
}

#[test]
fn backup_takes_the_rest_of_its_word_as_the_path() {
    assert_eq!(
        words("open:/tmp/review/basic, operate, BACKUP: /tmp/review/out/basic copy.rl ,wait:1"),
        vec![
            StartWord::Open(PathBuf::from("/tmp/review/basic")),
            StartWord::Tab(DatabaseTab::Operate),
            StartWord::Backup(PathBuf::from("/tmp/review/out/basic copy.rl")),
            StartWord::Wait(Duration::from_secs(1)),
        ]
    );
    assert_eq!(
        words(r"backup:C:\backups\basic"),
        vec![StartWord::Backup(PathBuf::from(r"C:\backups\basic"))]
    );
    let bad = errors("backup:,backup");
    let read: Vec<(&str, &str)> = bad
        .iter()
        .map(|e| (e.word.as_str(), e.reason.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            ("backup:", "the path is empty"),
            ("backup", "not a start word")
        ]
    );
    let word = StartWord::Backup(PathBuf::from("/tmp/out/basic.rl"));
    assert_eq!(word.to_string(), "backup:/tmp/out/basic.rl");
    assert_eq!(words(&word.to_string()), vec![word]);
}

#[test]
fn scroll_names_a_panel_in_lower_case_and_prints_as_it_reads() {
    assert_eq!(
        words("scroll:limits-panel"),
        vec![StartWord::Scroll("limits-panel".to_owned())]
    );
    assert_eq!(
        words("SCROLL: Limits-Panel "),
        vec![StartWord::Scroll("limits-panel".to_owned())]
    );
    // The parser does not know the panels: any name reads, and the app
    // skips one its tab does not have.
    assert_eq!(
        words("scroll:nope"),
        vec![StartWord::Scroll("nope".to_owned())]
    );
    assert_eq!(
        words("scroll:limits-panel,operate"),
        vec![
            StartWord::Scroll("limits-panel".to_owned()),
            StartWord::Tab(DatabaseTab::Operate),
        ]
    );
    assert_eq!(
        words("open:/tmp/review/basic,operate,scroll:limits-panel,wait:1"),
        vec![
            StartWord::Open(PathBuf::from("/tmp/review/basic")),
            StartWord::Tab(DatabaseTab::Operate),
            StartWord::Scroll("limits-panel".to_owned()),
            StartWord::Wait(Duration::from_secs(1)),
        ]
    );
    let bad = errors("scroll:,scroll: ,scroll");
    let read: Vec<(&str, &str)> = bad
        .iter()
        .map(|e| (e.word.as_str(), e.reason.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            ("scroll:", "the panel is empty"),
            ("scroll:", "the panel is empty"),
            ("scroll", "not a start word"),
        ]
    );
    let word = StartWord::Scroll("backup-panel".to_owned());
    assert_eq!(word.to_string(), "scroll:backup-panel");
    assert_eq!(words(&word.to_string()), vec![word]);
}

#[test]
fn serve_words_set_ports_start_and_stop() {
    use crate::serve::{ServeMode, Surface};
    assert_eq!(
        words("operate,serve:http:7474,SERVE:Bolt:7687,serve-start,serve-stop"),
        vec![
            StartWord::Tab(DatabaseTab::Operate),
            StartWord::ServePort {
                surface: Surface::Http,
                port: 7474
            },
            StartWord::ServePort {
                surface: Surface::Bolt,
                port: 7687
            },
            StartWord::ServeStart(ServeMode::ReadOnly),
            StartWord::ServeStop,
        ]
    );
    assert_eq!(
        words("serve-start:read-write"),
        vec![StartWord::ServeStart(ServeMode::ReadWrite)]
    );
    for bad in [
        "serve:grpc:1",
        "serve:http",
        "serve:http:70000",
        "serve-start:maybe",
    ] {
        assert_eq!(errors(bad).len(), 1, "{bad}");
    }
    for word in [
        StartWord::ServePort {
            surface: Surface::Mcp,
            port: 7475,
        },
        StartWord::ServeStart(ServeMode::ReadOnly),
        StartWord::ServeStart(ServeMode::ReadWrite),
        StartWord::ServeStop,
    ] {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
}

#[test]
fn similar_runs_find_similar_and_prints_as_it_reads() {
    assert_eq!(
        words("query,select:node:0,SIMILAR"),
        vec![
            StartWord::Tab(DatabaseTab::Query),
            StartWord::Select(StartSelect::Node(0)),
            StartWord::Similar,
        ]
    );
    assert_eq!(StartWord::Similar.to_string(), "similar");
    assert_eq!(
        errors("similar:5")[0].reason,
        "not a start word",
        "it takes no value"
    );
}

#[test]
fn explore_words_read_and_print_as_they_read() {
    let read = words(
        "open:/tmp/typed,explore,lens:MAP,filter-label:Place,filter-text:name:Ada: L,show-cypher",
    );
    assert_eq!(
        read,
        vec![
            StartWord::Open(PathBuf::from("/tmp/typed")),
            StartWord::Tab(DatabaseTab::Explore),
            StartWord::Lens(Lens::Map),
            StartWord::FilterLabel("Place".into()),
            StartWord::FilterText {
                property: "name".into(),
                text: "Ada: L".into(),
            },
            StartWord::ShowCypher,
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for lens in crate::explore::frame::LENSES {
        assert_eq!(
            words(&format!("lens:{}", lens_word(lens))),
            vec![StartWord::Lens(lens)]
        );
    }
    assert_eq!(
        errors("lens:globe")[0].reason,
        "the lens is not graph, table, map, time, vectors or reader"
    );
    assert_eq!(errors("filter-label:")[0].reason, "the label is empty");
    for bad in ["filter-text:name", "filter-text::ada", "filter-text:name:"] {
        assert_eq!(
            errors(bad)[0].reason,
            "filter-text needs a property and a text: filter-text:<property>:<text>",
            "{bad}"
        );
    }
    assert_eq!(errors("show-cypher:x")[0].reason, "not a start word");
}

#[test]
fn search_opens_the_palette_with_its_text_and_prints_as_it_reads() {
    assert_eq!(
        words("open:/a.rl,search:oceans,SEARCH: Item 0 "),
        vec![
            StartWord::Open(PathBuf::from("/a.rl")),
            StartWord::Search("oceans".to_owned()),
            StartWord::Search("Item 0".to_owned()),
        ]
    );
    assert_eq!(
        StartWord::Search("oceans".to_owned()).to_string(),
        "search:oceans"
    );
    assert_eq!(errors("search:")[0].reason, "the text is empty");
    assert_eq!(errors("search")[0].reason, "not a start word");
}

#[test]
fn lens_select_reads_an_index_from_zero() {
    assert_eq!(words("lens-select:0"), vec![StartWord::LensSelect(0)]);
    assert_eq!(words("lens-select:12"), vec![StartWord::LensSelect(12)]);
    assert_eq!(
        words(&StartWord::LensSelect(3).to_string()),
        vec![StartWord::LensSelect(3)]
    );
    for bad in ["lens-select:", "lens-select:-1", "lens-select:x"] {
        assert_eq!(
            errors(bad)[0].reason,
            "the index is not a whole number from 0",
            "{bad}"
        );
    }
}

#[test]
fn time_words_read_and_print_as_they_read() {
    let day = |year, month, day| crate::result::Date { year, month, day };
    let read = words(
        "time-property:Event.on,time-year:2024,time-grain:MONTH,\
         time-select:2024-03-01,time-select:2024-03-09:2024-03-01",
    );
    assert_eq!(
        read,
        vec![
            StartWord::TimeProperty("Event.on".into()),
            StartWord::TimeYear(2024),
            StartWord::TimeGrain(crate::explore::time::TimeGrain::Month),
            StartWord::TimeSelect {
                from: day(2024, 3, 1),
                to: day(2024, 3, 1),
            },
            StartWord::TimeSelect {
                from: day(2024, 3, 9),
                to: day(2024, 3, 1),
            },
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in [
        "time-property:Event",
        "time-property:.on",
        "time-property:Event.",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "time-property needs a label and a property: time-property:<Label>.<property>",
            "{bad}"
        );
    }
    assert_eq!(
        errors("time-year:MMXXIV")[0].reason,
        "the year is not a whole number"
    );
    assert_eq!(
        errors("time-grain:decade")[0].reason,
        "the grain is not day, week, month or year"
    );
    for bad in [
        "time-select:2024-02-30",
        "time-select:",
        "time-select:2024-03-01:soon",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "time-select needs a day or two: time-select:<yyyy-mm-dd>[:<yyyy-mm-dd>]",
            "{bad}"
        );
    }
}

#[test]
fn map_words_read_and_print_as_they_read() {
    let read = words("lens:map,map-property:City.location,map-select:0,map-select: 12");
    assert_eq!(
        read,
        vec![
            StartWord::Lens(Lens::Map),
            StartWord::MapProperty {
                label: "City".into(),
                property: "location".into(),
            },
            StartWord::MapSelect(0),
            StartWord::MapSelect(12),
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in [
        "map-property:City",
        "map-property:.location",
        "map-property:City.",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "map-property needs a label and a property: map-property:<Label>.<property>",
            "{bad}"
        );
    }
    for bad in ["map-select:", "map-select:-1", "map-select:first"] {
        assert_eq!(
            errors(bad)[0].reason,
            "map-select needs a place number from 0: map-select:<n>",
            "{bad}"
        );
    }
}

#[test]
fn inspector_open_query_reads_and_prints_as_it_reads() {
    assert_eq!(
        words("select:node:0,Inspector-Open-Query"),
        vec![
            StartWord::Select(StartSelect::Node(0)),
            StartWord::InspectorOpenQuery,
        ]
    );
    assert_eq!(
        StartWord::InspectorOpenQuery.to_string(),
        "inspector-open-query"
    );
    assert_eq!(
        errors("inspector-open-query:1")[0].reason,
        "not a start word",
        "it takes no value"
    );
}

#[test]
fn search_hit_reads_and_prints_as_it_reads() {
    let read = words("search:Member 1999,search-hit:0,SEARCH-HIT: 3");
    assert_eq!(
        read,
        vec![
            StartWord::Search("Member 1999".into()),
            StartWord::SearchHit(0),
            StartWord::SearchHit(3),
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in ["search-hit:", "search-hit:-1", "search-hit:first"] {
        assert_eq!(
            errors(bad)[0].reason,
            "search-hit needs a hit number from 0: search-hit:<n>",
            "{bad}"
        );
    }
}

#[test]
fn the_time_gap_word_reads_and_prints_as_it_reads() {
    let read = words("lens:time,time-gap, TIME-GAP ");
    assert_eq!(
        read,
        vec![
            StartWord::Lens(Lens::Time),
            StartWord::TimeGap,
            StartWord::TimeGap
        ]
    );
    assert_eq!(StartWord::TimeGap.to_string(), "time-gap");
    assert_eq!(words(&StartWord::TimeGap.to_string()), [StartWord::TimeGap]);
    assert_eq!(errors("time-gap:1")[0].reason, "not a start word");
}

#[test]
fn date_picker_words_read_and_print_as_they_read() {
    let day = |year, month, day| crate::result::Date { year, month, day };
    let read = words(
        "date-picker,date-pick:day:2024-03-01,date-pick:WEEK:2024-03-13,\
         date-pick:range:2024-03-09:2024-03-01",
    );
    assert_eq!(
        read,
        vec![
            StartWord::DatePicker,
            StartWord::DatePick {
                mode: PickMode::Day,
                from: day(2024, 3, 1),
                to: day(2024, 3, 1),
            },
            StartWord::DatePick {
                mode: PickMode::Week,
                from: day(2024, 3, 13),
                to: day(2024, 3, 13),
            },
            StartWord::DatePick {
                mode: PickMode::Range,
                from: day(2024, 3, 9),
                to: day(2024, 3, 1),
            },
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in [
        "date-pick:",
        "date-pick:day",
        "date-pick:year:2024-03-01",
        "date-pick:day:2024-02-30",
        "date-pick:range:2024-03-01:soon",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "date-pick needs a mode and a day or two: \
             date-pick:<day|week|month|range>:<yyyy-mm-dd>[:<yyyy-mm-dd>]",
            "{bad}"
        );
    }
}

#[test]
fn map_area_words_read_and_print_as_they_read() {
    let read = words(
        "map-tool:box,map-tool:Circle,map-tool:select,map-box:-30:30:40:70,\
         map-box:130:-40:-70:50,map-circle:-9.14:38.72:3000000,map-clear-area",
    );
    assert_eq!(
        read,
        vec![
            StartWord::MapTool(StartMapTool::Box),
            StartWord::MapTool(StartMapTool::Circle),
            StartWord::MapTool(StartMapTool::Select),
            StartWord::MapBox {
                west: -30.,
                south: 30.,
                east: 40.,
                north: 70.,
            },
            StartWord::MapBox {
                west: 130.,
                south: -40.,
                east: -70.,
                north: 50.,
            },
            StartWord::MapCircle {
                longitude: -9.14,
                latitude: 38.72,
                metres: 3_000_000.,
            },
            StartWord::MapClearArea,
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    assert_eq!(
        errors("map-tool:polygon")[0].reason,
        "map-tool takes select, box or circle"
    );
    for bad in [
        "map-box:1:2:3",
        "map-box:1:2:3:x",
        "map-box:1:2:3:4:5",
        "map-box:inf:0:1:1",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "map-box needs four numbers: map-box:<west>:<south>:<east>:<north>",
            "{bad}"
        );
    }
    for bad in ["map-circle:1:2", "map-circle:a:2:3"] {
        assert_eq!(
            errors(bad)[0].reason,
            "map-circle needs three numbers: map-circle:<lon>:<lat>:<metres>",
            "{bad}"
        );
    }
}

#[test]
fn map_lines_reads_and_prints_as_it_reads() {
    let read = words("map-lines:0,map-lines: 3");
    assert_eq!(read, vec![StartWord::MapLines(0), StartWord::MapLines(3)]);
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in ["map-lines:", "map-lines:-1", "map-lines:road"] {
        assert_eq!(
            errors(bad)[0].reason,
            "map-lines needs a path number from 0: map-lines:<n>",
            "{bad}"
        );
    }
}

#[test]
fn the_param_word_reads_a_name_a_kind_and_the_rest_as_text() {
    let read = words("param:p:Time:09:30+02:00, PARAM:$n:integer:7, param:s:string:");
    assert_eq!(
        read,
        vec![
            StartWord::Param {
                name: "p".into(),
                kind: ParamKind::Time,
                text: "09:30+02:00".into(),
            },
            StartWord::Param {
                name: "$n".into(),
                kind: ParamKind::Integer,
                text: "7".into(),
            },
            StartWord::Param {
                name: "s".into(),
                kind: ParamKind::String,
                text: String::new(),
            },
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    let reason = "param needs a name, a kind and a text: param:<name>:<kind>:<text>";
    for bad in ["param:p", "param:p:time", "param::time:09:30"] {
        assert_eq!(errors(bad)[0].reason, reason, "{bad}");
    }
    assert_eq!(
        errors("param:p:clock:09:30")[0].reason,
        "the kind is not one the Params panel offers"
    );
}

#[test]
fn explore_add_words_open_the_add_control_and_add_conditions() {
    let read = words(
        "explore-add,explore-add:text:title:2024-0,explore-add:EQUALS:startsAt:2024-05-01T09:30:00Z",
    );
    assert_eq!(
        read,
        vec![
            StartWord::ExploreAddMenu,
            StartWord::ExploreAdd {
                equals: false,
                property: "title".into(),
                value: "2024-0".into(),
            },
            StartWord::ExploreAdd {
                equals: true,
                property: "startsAt".into(),
                value: "2024-05-01T09:30:00Z".into(),
            },
        ]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in [
        "explore-add:text:title",
        "explore-add:near:title:x",
        "explore-add:equals::2024",
        "explore-add:equals:year:",
    ] {
        assert_eq!(
            errors(bad)[0].reason,
            "explore-add needs text or equals, a property and a value: \
             explore-add:<text|equals>:<property>:<value>",
            "{bad}"
        );
    }
}

#[test]
fn select_many_reads_and_prints_a_node_count() {
    let read = words("SELECT-MANY: 3,select-many:0");
    assert_eq!(
        read,
        vec![StartWord::SelectMany(3), StartWord::SelectMany(0)]
    );
    for word in read {
        assert_eq!(words(&word.to_string()), vec![word]);
    }
    for bad in ["select-many:", "select-many:-1", "select-many:three"] {
        assert_eq!(
            errors(bad)[0].reason,
            "select-many needs a node count: select-many:<n>",
            "{bad}"
        );
    }
}

#[test]
fn every_word_round_trips_through_format_and_parse() {
    use crate::settings::Lens;
    let mut all = vec![
        StartWord::ServeStart(ServeMode::ReadWrite),
        StartWord::Theme(ThemeChoice::Auto),
        StartWord::Zoom(1.5),
        StartWord::Wait(Duration::from_secs(2)),
        StartWord::Lens(Lens::Map),
        StartWord::Open(PathBuf::from("/a.rl")),
        run("MATCH (n) RETURN n"),
    ];
    all.extend(SIMPLE_WORDS.iter().map(|(_, word)| word.clone()));
    all.extend(DatabaseTab::ALL.map(StartWord::Tab));
    all.extend(VIEWS.iter().map(|(_, v)| StartWord::View(*v)));
    all.extend(THEMES.iter().map(|(_, t)| StartWord::Theme(*t)));
    all.extend(LAYOUTS.iter().map(|(_, l)| StartWord::Layout(*l)));
    all.extend(POPOVERS.iter().map(|(_, p)| StartWord::Popover(*p)));
    all.extend(MAP_TOOLS.iter().map(|(_, t)| StartWord::MapTool(*t)));
    for word in all {
        assert_eq!(words(&word.to_string()), vec![word.clone()], "{word}");
    }
}
