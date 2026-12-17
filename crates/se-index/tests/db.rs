// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for `se_index::db` against the hand-written synthetic fixtures: `tests/fixtures/idl/`,
//! `tests/fixtures/db/` and `tests/fixtures/help/`, plus small help pages written below. Every
//! expected value is written by hand from the fixture text and the documented rules.

use std::fs;
use std::path::{Path, PathBuf};

use se_index::db::{
    Access, DbError, Direction, HitKind, Index, IndexBuilder, LabelRule, MatchKind, MemberKind,
    PageMatch, SCHEMA_VERSION, SearchFilters, TypeKind, UnmatchReason,
};
use se_index::help::{
    HelpPage, PageKind, PageOutcome, SampleLanguage, list_pages, parse_page_str, read_page,
    read_samples, read_toc,
};
use se_index::idl::{Library, ParseOptions, parse_idl_file};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    pub(crate) fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
    }

    /// A fresh, empty scratch folder under the target directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("db-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn libraries() -> Vec<Library> {
        let mut out = Vec::new();
        for path in [
            fixtures().join("idl").join("synthetic.idl"),
            fixtures().join("db").join("gizmo.idl"),
            fixtures().join("db").join("other.idl"),
        ] {
            out.extend(parse_idl_file(&path, &ParseOptions::default()).unwrap().libraries);
        }
        out
    }

    /// An API help page in the shape the help extractor reads.
    pub(crate) fn api_page(file: &str, title: &str, description: &str, extra: &str) -> HelpPage {
        let html = format!(
            "<html><body><div class=\"i-page-title-text\">{title}</div>\
             <div id=\"i-body-content\"><div id=\"i-description-section-content\">\
             <div class=\"i-description-content\">{description}</div></div>{extra}</div>\
             </body></html>"
        );
        match parse_page_str(file, &html) {
            PageOutcome::Parsed(page) => *page,
            PageOutcome::Skipped { reason, .. } => panic!("{file} skipped: {reason:?}"),
        }
    }

    pub(crate) fn params(list: &[(&str, &str)]) -> String {
        let items: String = list.iter().map(|(n, d)| format!("<dt>{n}</dt><dd>{d}</dd>")).collect();
        format!("<div id=\"i-parameters-section-content\"><dl>{items}</dl></div>")
    }

    pub(crate) fn constants(list: &[(&str, &str, &str)]) -> String {
        let rows: String = list
            .iter()
            .map(|(n, v, d)| {
                format!(
                    "<tr><td>{n}</td><td class=\"i-enum-value\">{v}</td>\
                     <td class=\"i-description\">{d}</td></tr>"
                )
            })
            .collect();
        format!(
            "<div id=\"i-enummembers-section-content\"><table><tr><th>Member</th></tr>{rows}\
             </table></div>"
        )
    }

    /// The invented help pages for `gizmo.idl`, under a help label that is not the library name.
    pub(crate) fn gizmo_pages() -> Vec<HelpPage> {
        vec![
            api_page("GizmoHelp_P.html", "Gizmo Help Library", "Invented gizmo help.", ""),
            api_page(
                "GizmoHelp~Gizmo.html",
                "Gizmo Object",
                "A gizmo seen from the help.",
                "<div id=\"i-remarks-section-content\"><p>Handle with care.</p></div>",
            ),
            api_page(
                "GizmoHelp~Gizmo~Turn.html",
                "Turn Method",
                "Turns the gizmo by a number of turns.",
                &format!(
                    "{}<div id=\"i-returns-section-content\"><div class=\"i-returns-content\">\
                     The final angle.</div></div>\
                     <div id=\"i-remarks-section-content\"><p>A locked gizmo stays put.</p></div>\
                     <div id=\"i-example-section-content\"><div class=\"i-filtered-content-CS\">\
                     <pre>gizmo.Turn(2.0);</pre></div></div>\
                     <div id=\"i-seealso-section-content\">\
                     <a href=\"GizmoHelp~Gizmo.html\">Gizmo Object</a></div>",
                    params(&[
                        ("Turns", "How many turns."),
                        ("Direction", "Which way."),
                        ("Extra", "Not in the signature."),
                    ])
                ),
            ),
            api_page(
                "GizmoHelp~Gizmo~Colour.html",
                "Colour Property",
                " ",
                "<div id=\"i-propertytype-section-content\">Read-write property</div>",
            ),
            api_page("GizmoHelp~Gizmo~Wobbled_EV.html", "Wobbled Event", "Raised on a wobble.", ""),
            api_page(
                "GizmoHelp~_IBracketAuto~Tighten.html",
                "Tighten Method",
                "Tightens the bracket.",
                "",
            ),
            api_page(
                "GizmoHelp~Gizmo~Vanished.html",
                "Vanished Method",
                "Gone from the gizmo.",
                "",
            ),
            api_page(
                "GizmoHelp~Phantom.html",
                "Phantom Object",
                "A ghostly helper that hears gizmo events.",
                "",
            ),
            api_page("GizmoHelp~Phantom~Appear.html", "Appear Method", "Makes it appear.", ""),
            api_page(
                "GizmoHelp~TurnDirection.html",
                "TurnDirection Enumeration",
                "Ways to turn.",
                &constants(&[
                    ("turnLeft", "1", "Turn to the port side"),
                    ("turnRight", "2", "Turn to the starboard side"),
                    ("turnNone", "0", "Ignored: the signature has its own text"),
                ]),
            ),
            api_page(
                "GizmoHelp~Hue.html",
                "Hue Enumeration",
                "Colours only the help knows.",
                &constants(&[("hueWarm", "&H10", "Warm"), ("hueOdd", "lots", "")]),
            ),
            api_page("Nowhere~Thing~Do.html", "Do Method", "Does a thing.", ""),
        ]
    }

    pub(crate) fn fixture_pages() -> Vec<HelpPage> {
        list_pages(&fixtures().join("help"))
            .unwrap()
            .iter()
            .map(|p| match read_page(p).unwrap() {
                PageOutcome::Parsed(page) => *page,
                PageOutcome::Skipped { reason, .. } => panic!("skipped: {reason:?}"),
            })
            .collect()
    }

    /// Build the full index (signatures, help pages, contents, samples) into `dir`.
    pub(crate) fn build_full(dir: &Path) -> (PathBuf, se_index::db::BuildReport) {
        let path = dir.join("index.sqlite");
        let mut builder = IndexBuilder::create(&path).unwrap();
        for library in &libraries() {
            builder.add_library(library).unwrap();
        }
        for page in fixture_pages().iter().chain(&gizmo_pages()) {
            builder.add_help_page(page).unwrap();
        }
        builder.set_toc(&read_toc(&fixtures().join("help").join("toc.hhc")).unwrap()).unwrap();
        for sample in read_samples(&fixtures().join("help").join("samples")).unwrap().files {
            builder.add_sample(&sample).unwrap();
        }
        builder.set_meta("source_kind", "idl").unwrap();
        builder.set_meta("built_at", "2030-01-02T03:04:05Z").unwrap();
        let report = builder.finish().unwrap();
        (path, report)
    }

    pub(crate) fn full_index(name: &str) -> Index {
        let dir = scratch(name);
        let (path, _) = build_full(&dir);
        Index::open(&path).unwrap()
    }

    /// An index of `gizmo.idl` alone: no help, contents or samples.
    pub(crate) fn signatures_only(name: &str) -> Index {
        let dir = scratch(name);
        let path = dir.join("index.sqlite");
        let mut builder = IndexBuilder::create(&path).unwrap();
        let parsed =
            parse_idl_file(&fixtures().join("db").join("gizmo.idl"), &ParseOptions::default())
                .unwrap();
        builder.add_library(&parsed.libraries[0]).unwrap();
        builder.finish().unwrap();
        Index::open(&path).unwrap()
    }

    pub(crate) fn names<T>(items: &[T], name: impl Fn(&T) -> &str) -> Vec<String> {
        items.iter().map(|i| name(i).to_owned()).collect()
    }
}

use support::*;

// ---------------------------------------------------------------------------------------------
// SQLite itself

#[test]
fn bundled_sqlite_has_fts5() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let used: i64 = conn
        .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(used, 1);
    conn.execute_batch(
        "CREATE VIRTUAL TABLE probe USING fts5(body);
         INSERT INTO probe (body) VALUES ('a spinning widget'), ('a still gadget');",
    )
    .unwrap();
    let hit: String = conn
        .query_row("SELECT body FROM probe WHERE probe MATCH 'spin*'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(hit, "a spinning widget");
}

// ---------------------------------------------------------------------------------------------
// Building

#[test]
fn build_report_counts_and_matches() {
    let dir = scratch("report");
    let (path, report) = build_full(&dir);
    assert!(path.is_file());
    // 9 types in synthetic.idl, 11 in gizmo.idl, 1 in other.idl.
    assert_eq!(report.rows_in("libraries"), 3);
    assert_eq!(report.rows_in("types"), 21);
    // One topic page, six contents entries, two sample sources (generated files are skipped).
    assert_eq!(report.rows_in("topics"), 1);
    assert_eq!(report.rows_in("toc"), 6);
    assert_eq!(report.rows_in("samples"), 2);
    // 9 FixtureLib API pages and 12 invented ones.
    assert_eq!(report.rows_in("docs"), 21);
    // _IGizmoAuto with Gizmo (shared names), _ISprocketsAuto with Sprockets (shared names and
    // the name; Cogs ties on members only), _IBracketAuto with the empty Bracket (by name).
    // _IHopperAuto ties between Sprockets and Cogs with no name to choose by: alone.
    assert_eq!(report.twin_interfaces, 3);
    assert_eq!(
        report.pages,
        [
            (PageKind::Library, PageMatch { matched: 2, unmatched: 0 }),
            (PageKind::Type, PageMatch { matched: 4, unmatched: 3 }),
            (PageKind::Members, PageMatch { matched: 1, unmatched: 0 }),
            (PageKind::Member, PageMatch { matched: 4, unmatched: 7 }),
        ]
    );
    let unmatched: Vec<(&str, UnmatchReason)> =
        report.unmatched.iter().map(|u| (u.file_name.as_str(), u.reason)).collect();
    assert_eq!(
        unmatched,
        [
            ("FixtureLib~SpinSettings.html", UnmatchReason::NoType),
            ("FixtureLib~Widget~Colour.html", UnmatchReason::NoMember),
            ("FixtureLib~Widget~Odd.html", UnmatchReason::NoMember),
            // The fixture page documents parameters the IDL member does not have, and the IDL's
            // Spin is on IWidget, which is no twin of the Widget dispinterface.
            ("FixtureLib~Widget~Spin.html", UnmatchReason::NoMember),
            ("FixtureLib~Widget~Wobbled_EV.html", UnmatchReason::NoMember),
            ("GizmoHelp~Gizmo~Vanished.html", UnmatchReason::NoMember),
            ("GizmoHelp~Hue.html", UnmatchReason::NoType),
            ("GizmoHelp~Phantom.html", UnmatchReason::NoType),
            ("GizmoHelp~Phantom~Appear.html", UnmatchReason::NoType),
            ("Nowhere~Thing~Do.html", UnmatchReason::NoLibrary),
        ]
    );
    let labels: Vec<(&str, Option<&str>, LabelRule)> =
        report.labels.iter().map(|l| (l.label.as_str(), l.library.as_deref(), l.rule)).collect();
    // GizmoHelp documents Gizmo, _IBracketAuto, TurnDirection, Phantom and Hue: GizmoLib has three
    // of them, OtherLib one; FixtureLib is taken by its own label.
    assert_eq!(
        labels,
        [
            ("FixtureLib", Some("FixtureLib"), LabelRule::SameName),
            ("GizmoHelp", Some("GizmoLib"), LabelRule::TypeOverlap { shared_types: 3 }),
            ("Nowhere", None, LabelRule::Unmapped),
        ]
    );
    // Nothing but the index is left in the folder.
    let left: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["index.sqlite"]);
}

#[test]
fn refuses_to_overwrite_a_file_that_is_not_an_index() {
    let dir = scratch("refuse");
    let path = dir.join("notes.txt");
    fs::write(&path, "my notes").unwrap();
    assert!(matches!(IndexBuilder::create(&path), Err(DbError::RefuseOverwrite { .. })));
    assert!(matches!(IndexBuilder::create(&dir), Err(DbError::RefuseOverwrite { .. })));
    assert_eq!(fs::read_to_string(&path).unwrap(), "my notes");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_failed_build_leaves_the_old_index_intact() {
    let dir = scratch("atomic");
    let (path, _) = build_full(&dir);
    let before = fs::read(&path).unwrap();

    // Abandoned: dropped without finish.
    let mut builder = IndexBuilder::create(&path).unwrap();
    builder.add_library(&libraries()[2]).unwrap();
    drop(builder);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "temporary file left behind");

    // Failing at finish: the target turned into something that is not an index meanwhile.
    let mut builder = IndexBuilder::create(&path).unwrap();
    builder.add_library(&libraries()[2]).unwrap();
    fs::write(&path, "replaced by the user").unwrap();
    assert!(matches!(builder.finish(), Err(DbError::RefuseOverwrite { .. })));
    assert_eq!(fs::read_to_string(&path).unwrap(), "replaced by the user");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "temporary file left behind");

    // A successful rebuild replaces an index.
    fs::write(&path, &before).unwrap();
    let mut builder = IndexBuilder::create(&path).unwrap();
    builder.add_library(&libraries()[2]).unwrap();
    let report = builder.finish().unwrap();
    assert_eq!(report.rows_in("libraries"), 1);
    assert_eq!(Index::open(&path).unwrap().stats().unwrap().rows[0], ("libraries", 1));
}

#[test]
fn meta_keys_are_checked() {
    let dir = scratch("meta");
    let mut builder = IndexBuilder::create(&dir.join("index.sqlite")).unwrap();
    assert!(matches!(
        builder.set_meta("Schema_Version", "9"),
        Err(DbError::ReservedMetaKey { .. })
    ));
    let long = "x".repeat(5000);
    assert!(matches!(
        builder.set_meta("note", &long),
        Err(DbError::InputTooLong { length: 5000, limit: 4096, .. })
    ));
    builder.set_meta("tool_version", "1").unwrap();
    builder.set_meta("tool_version", "2").unwrap();
    builder.finish().unwrap();
    let stats = Index::open(&dir.join("index.sqlite")).unwrap().stats().unwrap();
    assert_eq!(
        stats.meta,
        [
            ("schema_version".to_owned(), SCHEMA_VERSION.to_string()),
            ("tool_version".to_owned(), "2".to_owned()),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Opening

#[test]
fn open_errors_are_typed() {
    let dir = scratch("open");
    let missing = dir.join("missing.sqlite");
    assert!(matches!(Index::open(&missing), Err(DbError::Missing { .. })));

    let text = dir.join("text.sqlite");
    fs::write(&text, "not a database").unwrap();
    assert!(matches!(Index::open(&text), Err(DbError::NotAnIndex { .. })));

    // A SQLite file of someone else's.
    let foreign = dir.join("foreign.sqlite");
    rusqlite::Connection::open(&foreign).unwrap().execute_batch("CREATE TABLE t (x)").unwrap();
    assert!(matches!(Index::open(&foreign), Err(DbError::NotAnIndex { .. })));
    assert!(matches!(IndexBuilder::create(&foreign), Err(DbError::RefuseOverwrite { .. })));

    // An index of another schema version.
    let (path, _) = build_full(&dir);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE meta SET value = '999' WHERE key = 'schema_version'", [])
        .unwrap();
    let err = Index::open(&path).unwrap_err();
    assert!(
        matches!(err, DbError::SchemaMismatch { found: Some(999), expected: SCHEMA_VERSION, .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("rebuild the index"), "{err}");
}

// ---------------------------------------------------------------------------------------------
// Search

#[test]
fn search_ranks_exact_then_prefix_then_text() {
    let index = full_index("search-rank");
    let all = SearchFilters::default();
    let results = index.search("Turn", &all, 10, 0).unwrap();
    let hits: Vec<(&str, HitKind, MatchKind)> =
        results.hits.iter().map(|h| (h.qualified_name.as_str(), h.kind, h.match_kind)).collect();
    // Exact: the member. Prefix: the enum before its values. The help-only Hue page mentions
    // nothing about turning; prose hits ("Turns the gizmo") come last.
    assert_eq!(hits[0], ("Gizmo.Turn", HitKind::Member, MatchKind::Exact));
    assert_eq!(hits[1], ("TurnDirection", HitKind::Enum, MatchKind::Prefix));
    let values: Vec<&str> = hits[2..5].iter().map(|h| h.0).collect();
    assert!(values.iter().all(|v| v.starts_with("TurnDirection.turn")), "{values:?}");
    assert!(hits[2..5].iter().all(|h| h.2 == MatchKind::Prefix));
    assert!(hits[5..].iter().all(|h| h.2 == MatchKind::Text));
    assert_eq!(
        results.hits[0].signature.as_deref(),
        Some("Turn(Turns: double, [Direction: TurnDirection = 1]) -> double")
    );
    assert_eq!(results.hits[0].summary.as_deref(), Some("Turns the gizmo by a number of turns."));
    assert_eq!(results.hits[0].library.as_deref(), Some("GizmoLib"));
}

#[test]
fn search_finds_qualified_twin_and_camel_case_parts() {
    let index = full_index("search-names");
    let all = SearchFilters::default();
    let first = |q: &str| {
        let r = index.search(q, &all, 5, 0).unwrap();
        r.hits.first().map(|h| (h.qualified_name.clone(), h.match_kind))
    };
    assert_eq!(first("Gizmo.Turn"), Some(("Gizmo.Turn".to_owned(), MatchKind::Exact)));
    // The vtable twin's name answers with the dispinterface.
    assert_eq!(first("_IGizmoAuto"), Some(("Gizmo".to_owned(), MatchKind::Exact)));
    // Words typed apart find the compound identifier exactly.
    assert_eq!(first("turn direction"), Some(("TurnDirection".to_owned(), MatchKind::Exact)));
    // A prefix of an identifier.
    assert_eq!(first("sprock"), Some(("Sprockets".to_owned(), MatchKind::Prefix)));
    // One word inside compound identifiers.
    let r = index.search("direction", &all, 10, 0).unwrap();
    let mut enums: Vec<&str> = r
        .hits
        .iter()
        .filter(|h| h.kind == HitKind::Enum)
        .map(|h| h.qualified_name.as_str())
        .collect();
    enums.sort_unstable();
    assert_eq!(enums, ["SpinDirection", "TurnDirection"]);
}

#[test]
fn search_weights_names_above_prose() {
    let index = full_index("search-weights");
    let r = index.search("events", &SearchFilters::default(), 10, 0).unwrap();
    let hits: Vec<(&str, bool)> =
        r.hits.iter().map(|h| (h.qualified_name.as_str(), h.help_only)).collect();
    // Two types with "Events" as a word of their name, then the help-only page that says
    // "events" in its description.
    assert_eq!(hits.len(), 3, "{hits:?}");
    let mut named = vec![hits[0].0, hits[1].0];
    named.sort_unstable();
    assert_eq!(named, ["GadgetEvents", "GizmoEvents"]);
    assert_eq!(hits[2], ("Phantom", true));
    assert!(r.hits[1].score > r.hits[2].score);
}

#[test]
fn search_pages_filters_and_counts() {
    let index = full_index("search-paging");
    let all = SearchFilters::default();
    let everything = index.search("gizmo", &all, 100, 0).unwrap();
    assert!(everything.total >= 6, "{}", everything.total);
    assert_eq!(everything.hits.len() as u64, everything.total);
    let page1 = index.search("gizmo", &all, 2, 0).unwrap();
    let page2 = index.search("gizmo", &all, 2, 2).unwrap();
    assert_eq!(page1.total, everything.total);
    assert_eq!((page1.limit, page2.offset), (2, 2));
    assert_eq!(page1.hits, everything.hits[0..2]);
    assert_eq!(page2.hits, everything.hits[2..4]);
    // Past the end: no hits, same total.
    let past = index.search("gizmo", &all, 10, 1000).unwrap();
    assert!(past.hits.is_empty());
    assert_eq!(past.total, everything.total);
    // Limits are clamped.
    assert_eq!(index.search("gizmo", &all, 0, 0).unwrap().limit, 1);
    assert_eq!(index.search("gizmo", &all, 10_000, 0).unwrap().limit, 100);

    let other = SearchFilters { library: Some("otherlib".into()), kinds: Vec::new() };
    let r = index.search("gizmo", &other, 10, 0).unwrap();
    let hits: Vec<(&str, HitKind)> =
        r.hits.iter().map(|h| (h.qualified_name.as_str(), h.kind)).collect();
    assert_eq!(hits, [("Gizmo", HitKind::Type), ("Gizmo.Fold", HitKind::Member)]);
    assert_eq!(r.total, 2);
    let members = SearchFilters { library: Some("OtherLib".into()), kinds: vec![HitKind::Member] };
    let r = index.search("gizmo", &members, 10, 0).unwrap();
    assert_eq!(names(&r.hits, |h| &h.qualified_name), ["Gizmo.Fold"]);
    let topics = SearchFilters { library: None, kinds: vec![HitKind::Topic, HitKind::Sample] };
    let r = index.search("gizmo guide", &topics, 10, 0).unwrap();
    assert_eq!(names(&r.hits, |h| &h.qualified_name), ["Getting Started's Guide"]);
    let samples = SearchFilters { library: None, kinds: vec![HitKind::Sample] };
    let mut found =
        names(&index.search("spin", &samples, 10, 0).unwrap().hits, |h| &h.qualified_name);
    found.sort_unstable();
    assert_eq!(
        found,
        [
            "cs/Fixture.Spinner/Fixture.Spinner/Program.cs",
            "vb/Fixture.Spinner/Fixture.Spinner/Module1.vb"
        ]
    );
    // When no item holds every word, items with any word are returned and flagged.
    let r = index.search("gizmo zzzunknown", &all, 10, 0).unwrap();
    assert!(!r.all_terms);
    assert_eq!(r.total, everything.total);
}

#[test]
fn hostile_search_strings_never_fail() {
    let index = full_index("search-hostile");
    let long = "a".repeat(5000);
    let nasty = [
        "",
        " ",
        "\"",
        "\"\"\"",
        "'",
        "*",
        "**",
        "-",
        "--",
        "- - -",
        "+x",
        ":",
        "a:b",
        "name:gizmo",
        "{name prose}: gizmo",
        "^gizmo",
        "NEAR",
        "NEAR(gizmo turn)",
        "NEAR(gizmo turn, 2)",
        "AND",
        "OR",
        "NOT",
        "gizmo NOT turn",
        "gizmo OR",
        "(",
        ")",
        "((gizmo",
        "gizmo)",
        "[x]",
        "x*",
        "*x",
        "%",
        "_",
        "%_",
        "\\",
        "a\"b",
        "gizmo\" OR \"1\"=\"1",
        "'; DROP TABLE items; --",
        "SELECT * FROM items",
        "\0",
        "\u{1F980}",
        "caf\u{e9}",
        "\u{200B}",
        &long,
    ];
    let filters = SearchFilters { library: Some("\"; --".into()), kinds: vec![] };
    for q in nasty {
        let r = index.search(q, &SearchFilters::default(), 10, 0);
        assert!(r.is_ok(), "{q:?}: {r:?}");
        assert!(index.search(q, &filters, 10, 0).is_ok(), "{q:?}");
    }
    assert_eq!(index.search("", &SearchFilters::default(), 10, 0).unwrap().total, 0);
    assert_eq!(index.search("*:-()", &SearchFilters::default(), 10, 0).unwrap().total, 0);
    // Operator words are plain words: "NEAR(gizmo turn)" holds three words, none an operator, and
    // no item holds "near", so items with "gizmo" or "turn" come back.
    let r = index.search("NEAR(gizmo turn)", &SearchFilters::default(), 10, 0).unwrap();
    assert!(!r.all_terms && r.total > 0);
}

// ---------------------------------------------------------------------------------------------
// Types

#[test]
fn type_lookup_groups_members_and_merges_twins() {
    let index = full_index("type");
    let types = index.type_by_name("GIZMO", Some("gizmolib")).unwrap();
    assert_eq!(types.len(), 1);
    let gizmo = &types[0];
    assert_eq!((gizmo.library.as_str(), gizmo.name.as_str()), ("GizmoLib", "Gizmo"));
    assert_eq!(gizmo.kind, TypeKind::Dispinterface);
    assert_eq!(gizmo.other_names, ["_IGizmoAuto"]);
    assert_eq!(gizmo.description.as_deref(), Some("A gizmo seen from the help."));
    assert_eq!(gizmo.remarks.as_deref(), Some("Handle with care."));
    assert!(gizmo.has_help);
    assert_eq!(gizmo.implemented_by, ["GizmoClass"]);
    let props: Vec<(&str, Option<Access>, Option<&str>)> = gizmo
        .properties
        .iter()
        .map(|m| (m.name.as_str(), m.access, m.signature.as_deref()))
        .collect();
    assert_eq!(
        props,
        [
            ("Label", Some(Access::ReadWrite), Some("Label: BSTR")),
            ("Colour", Some(Access::ReadWrite), Some("Colour: long")),
            ("Serial", Some(Access::ReadOnly), Some("Serial: BSTR")),
            ("Secret", Some(Access::WriteOnly), Some("Secret: BSTR")),
            ("Part", Some(Access::ReadOnly), Some("Part(Index: long): VARIANT")),
        ]
    );
    let methods: Vec<(&str, &str, Option<&str>)> = gizmo
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m.declared_in.as_str(), m.signature.as_deref()))
        .collect();
    assert_eq!(
        methods,
        [
            (
                "Turn",
                "Gizmo",
                Some("Turn(Turns: double, [Direction: TurnDirection = 1]) -> double")
            ),
            ("Reset", "Gizmo", Some("Reset()")),
            // Only the vtable twin declares it.
            ("Polish", "_IGizmoAuto", Some("Polish(in out Grits: SAFEARRAY(double)*)")),
        ]
    );
    // Events of the class that implements it.
    let events: Vec<(&str, Option<&str>, Option<&str>)> = gizmo
        .events
        .iter()
        .map(|m| (m.name.as_str(), m.signature.as_deref(), m.description.as_deref()))
        .collect();
    assert_eq!(events, [("Wobbled", Some("Wobbled(Amount: double)"), Some("Raised on a wobble."))]);
    // One-line descriptions: the page's, else the help string; blank ones are absent.
    let colour = &gizmo.properties[1];
    assert_eq!(colour.description.as_deref(), Some("The paint colour"));
    assert_eq!(gizmo.properties[2].description, None);
    assert_eq!(colour.dispid, Some(1));

    // The twin's name gives the same answer.
    assert_eq!(index.type_by_name("_igizmoauto", None).unwrap(), types);
}

#[test]
fn ambiguous_type_names_return_every_candidate() {
    let index = full_index("type-ambiguous");
    let types = index.type_by_name("gizmo", None).unwrap();
    let found: Vec<(&str, usize)> =
        types.iter().map(|t| (t.library.as_str(), t.methods.len())).collect();
    assert_eq!(found, [("GizmoLib", 3), ("OtherLib", 1)]);
    assert_eq!(index.type_by_name("Gizmo", Some("OtherLib")).unwrap().len(), 1);
    assert!(index.type_by_name("Gizmo", Some("NoSuchLib")).unwrap().is_empty());
    assert!(index.type_by_name("NoSuchType", None).unwrap().is_empty());
}

#[test]
fn type_lookup_of_classes_events_modules_enums_and_help_only_types() {
    let index = full_index("type-kinds");
    let class = &index.type_by_name("GizmoClass", None).unwrap()[0];
    assert_eq!(class.kind, TypeKind::Coclass);
    assert_eq!(class.properties.len(), 5);
    assert_eq!(names(&class.events, |m| &m.name), ["Wobbled"]);
    let listed: Vec<(&str, bool, bool)> =
        class.interfaces.iter().map(|i| (i.name.as_str(), i.default, i.source)).collect();
    assert_eq!(listed, [("Gizmo", true, false), ("GizmoEvents", true, true)]);

    let events = &index.type_by_name("GizmoEvents", None).unwrap()[0];
    assert_eq!(names(&events.events, |m| &m.name), ["Wobbled"]);
    assert!(events.methods.is_empty());

    let bracket = &index.type_by_name("_IBracketAuto", None).unwrap()[0];
    assert_eq!(bracket.name, "Bracket");
    assert_eq!(bracket.description.as_deref(), Some("Holds a gizmo"));
    assert_eq!(bracket.methods[0].description.as_deref(), Some("Tightens the bracket."));

    let hopper = &index.type_by_name("_IHopperAuto", None).unwrap()[0];
    assert_eq!((hopper.name.as_str(), hopper.kind), ("_IHopperAuto", TypeKind::Interface));
    assert!(hopper.other_names.is_empty());

    let module = &index.type_by_name("GadgetLimits", None).unwrap()[0];
    assert_eq!(module.kind, TypeKind::Module);
    let constants: Vec<Option<&str>> =
        module.constants.iter().map(|c| c.signature.as_deref()).collect();
    assert_eq!(constants, [Some("const MaxGadgets: int = 64"), Some("const Skew: double = 1.5")]);

    let alias = &index.type_by_name("WidgetHandle", None).unwrap()[0];
    assert_eq!(
        (alias.kind, alias.alias_target.as_deref()),
        (TypeKind::Alias, Some("unsigned long"))
    );

    let turn = &index.type_by_name("TurnDirection", None).unwrap()[0];
    assert_eq!(turn.kind, TypeKind::Enum);
    assert_eq!(names(&turn.enum_values, |v| &v.name), ["turnLeft", "turnRight", "turnNone"]);

    let phantom = index.type_by_name("phantom", None).unwrap();
    assert_eq!(phantom.len(), 1);
    assert_eq!(phantom[0].kind, TypeKind::HelpOnly);
    assert_eq!(phantom[0].library, "GizmoLib");
    assert_eq!(
        phantom[0].description.as_deref(),
        Some("A ghostly helper that hears gizmo events.")
    );
    let appear: Vec<(&str, Option<&str>, Option<&str>)> = phantom[0]
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m.signature.as_deref(), m.description.as_deref()))
        .collect();
    assert_eq!(appear, [("Appear", None, Some("Makes it appear."))]);
}

// ---------------------------------------------------------------------------------------------
// Members

/// A parameter as compared below: name, type, direction, optional, default, description.
type ParamRow<'a> =
    (&'a str, Option<&'a str>, Option<Direction>, bool, Option<&'a str>, Option<&'a str>);

#[test]
fn member_detail_merges_signature_and_help() {
    let index = full_index("member");
    let found = index.member("gizmo", "TURN", Some("GizmoLib")).unwrap();
    assert_eq!(found.len(), 1);
    let turn = &found[0];
    assert_eq!((turn.type_name.as_str(), turn.declared_in.as_str()), ("Gizmo", "Gizmo"));
    assert_eq!(turn.kind, MemberKind::Method);
    assert_eq!(turn.dispid, Some(4));
    assert_eq!(turn.accessors, ["method"]);
    assert_eq!(
        turn.signature.as_deref(),
        Some("Turn(Turns: double, [Direction: TurnDirection = 1]) -> double")
    );
    assert_eq!(turn.return_type.as_deref(), Some("double"));
    let params: Vec<ParamRow<'_>> = turn
        .params
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                p.type_text.as_deref(),
                p.direction,
                p.optional,
                p.default_value.as_deref(),
                p.description.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        params,
        [
            ("Turns", Some("double"), Some(Direction::In), false, None, Some("How many turns.")),
            (
                "Direction",
                Some("TurnDirection"),
                Some(Direction::In),
                true,
                Some("1"),
                Some("Which way.")
            ),
        ]
    );
    assert_eq!(names(&turn.other_help_params, |p| &p.name), ["Extra"]);
    assert_eq!(turn.description.as_deref(), Some("Turns the gizmo by a number of turns."));
    assert_eq!(turn.returns.as_deref(), Some("The final angle."));
    assert_eq!(turn.remarks.as_deref(), Some("A locked gizmo stays put."));
    assert_eq!(turn.examples.len(), 1);
    assert_eq!(
        (turn.examples[0].language.as_str(), turn.examples[0].code.as_str()),
        ("csharp", "gizmo.Turn(2.0);")
    );
    assert_eq!(turn.see_also.len(), 1);
    assert_eq!(turn.see_also[0].target.as_deref(), Some("GizmoHelp~Gizmo.html"));
    assert_eq!(turn.help_page.as_deref(), Some("GizmoHelp~Gizmo~Turn.html"));
    assert!(!turn.help_only);
}

#[test]
fn member_access_events_twins_constants_and_help_only() {
    let index = full_index("member-kinds");
    let one = |t: &str, m: &str| {
        let mut found = index.member(t, m, Some("GizmoLib")).unwrap();
        assert_eq!(found.len(), 1, "{t}.{m}");
        found.remove(0)
    };
    let colour = one("Gizmo", "Colour");
    assert_eq!((colour.kind, colour.access), (MemberKind::Property, Some(Access::ReadWrite)));
    assert_eq!(colour.accessors, ["get", "put"]);
    // The page's description is a single space: absent, so the help string answers.
    assert_eq!(colour.description.as_deref(), Some("The paint colour"));
    assert_eq!(colour.kind_line.as_deref(), Some("Read-write property"));
    assert_eq!(one("Gizmo", "Serial").access, Some(Access::ReadOnly));
    assert_eq!(one("Gizmo", "Serial").description, None);
    assert_eq!(one("Gizmo", "Secret").access, Some(Access::WriteOnly));
    assert_eq!(one("Gizmo", "Label").accessors, ["field"]);

    let wobbled = one("Gizmo", "Wobbled");
    assert_eq!(wobbled.kind, MemberKind::Event);
    assert_eq!(wobbled.declared_in, "GizmoEvents");
    assert_eq!(wobbled.signature.as_deref(), Some("Wobbled(Amount: double)"));
    assert_eq!(wobbled.description.as_deref(), Some("Raised on a wobble."));

    let polish = one("Gizmo", "Polish");
    assert_eq!(polish.declared_in, "_IGizmoAuto");
    assert_eq!(polish.params[0].direction, Some(Direction::InOut));
    assert_eq!(polish.description, None);

    let tighten = one("Bracket", "Tighten");
    assert_eq!(tighten.help_page.as_deref(), Some("GizmoHelp~_IBracketAuto~Tighten.html"));

    let none = one("TurnDirection", "turnNone");
    assert_eq!(none.kind, MemberKind::Constant);
    assert_eq!(none.signature.as_deref(), Some("turnNone = 0"));
    assert_eq!(none.description.as_deref(), Some("Stay put"));

    let skew = &index.member("GadgetLimits", "skew", None).unwrap()[0];
    assert_eq!(skew.signature.as_deref(), Some("const Skew: double = 1.5"));

    // A page for a member the signatures lack: kept, flagged.
    let vanished = one("Gizmo", "Vanished");
    assert!(vanished.help_only);
    assert_eq!(vanished.signature, None);
    assert_eq!(vanished.description.as_deref(), Some("Gone from the gizmo."));
    let appear = &index.member("Phantom", "Appear", None).unwrap()[0];
    assert!(appear.help_only);
    assert_eq!(appear.library, "GizmoLib");
    // The unmapped label stays the library name.
    let thing = &index.member("Thing", "Do", None).unwrap()[0];
    assert_eq!(thing.library, "Nowhere");

    assert!(index.member("Gizmo", "NoSuchMember", None).unwrap().is_empty());
    let long = "x".repeat(300);
    assert!(matches!(
        index.member(&long, "Turn", None),
        Err(DbError::InputTooLong { length: 300, limit: 256, .. })
    ));
}

// ---------------------------------------------------------------------------------------------
// Enums

#[test]
fn enums_and_values() {
    let index = full_index("enums");
    let turn = &index.enum_by_name("turndirection", None).unwrap()[0];
    assert_eq!(turn.description.as_deref(), Some("Ways to turn."));
    let values: Vec<(&str, Option<i64>, Option<&str>)> =
        turn.values.iter().map(|v| (v.name.as_str(), v.value, v.description.as_deref())).collect();
    assert_eq!(
        values,
        [
            // No help string: the enum page's text.
            ("turnLeft", Some(1), Some("Turn to the port side")),
            // A blank help string counts as none.
            ("turnRight", Some(2), Some("Turn to the starboard side")),
            // The signature's own help string wins.
            ("turnNone", Some(0), Some("Stay put")),
        ]
    );
    let spin = &index.enum_by_name("SpinDirection", Some("FixtureLib")).unwrap()[0];
    let values: Vec<(&str, Option<i64>, Option<&str>)> =
        spin.values.iter().map(|v| (v.name.as_str(), v.value, v.description.as_deref())).collect();
    assert_eq!(
        values,
        [
            ("spinLeft", Some(1), Some("Turn to the left")),
            ("spinRight", Some(16), None),
            ("spinNone", Some(-1), None),
            ("spinNext", Some(0), None),
            ("spinHigh", Some(-2), None),
            ("spinAlias", Some(16), Some("Same as right")),
        ]
    );
    let hue = &index.enum_by_name("Hue", None).unwrap()[0];
    assert!(hue.help_only);
    let values: Vec<(&str, Option<i64>)> =
        hue.values.iter().map(|v| (v.name.as_str(), v.value)).collect();
    assert_eq!(values, [("hueWarm", Some(16)), ("hueOdd", None)]);
    assert!(index.enum_by_name("Gizmo", None).unwrap().is_empty());

    let by_number: Vec<(String, String)> = index
        .enum_value_lookup("0x10", 10)
        .unwrap()
        .into_iter()
        .map(|v| (v.enum_name, v.name))
        .collect();
    assert_eq!(
        by_number,
        [
            ("SpinDirection".to_owned(), "spinRight".to_owned()),
            ("SpinDirection".to_owned(), "spinAlias".to_owned()),
        ]
    );
    assert_eq!(index.enum_value_lookup("16", 1).unwrap().len(), 1);
    let by_name = index.enum_value_lookup("TURNNONE", 10).unwrap();
    assert_eq!(by_name.len(), 1);
    assert_eq!((by_name[0].value, by_name[0].library.as_str()), (0, "GizmoLib"));
    assert_eq!(index.enum_value_lookup("-2", 10).unwrap()[0].name, "spinHigh");
    assert!(index.enum_value_lookup("no such value", 10).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Topics, contents and samples

#[test]
fn topics_contents_and_samples() {
    let index = full_index("topics");
    let topic = index.topic("getting started's guide").unwrap().unwrap();
    assert_eq!(topic.id, "Getting Started's Guide");
    assert_eq!(topic.title, "Getting Started's Guide");
    assert_eq!(topic.path, ["Guide"]);
    assert!(topic.text.starts_with("Welcome to the gizmo guide."));
    assert_eq!(names(&topic.see_also, |l| &l.text), ["Next Steps"]);
    assert_eq!(
        index.topic("Getting Started's Guide.html").unwrap().map(|t| t.id),
        Some(topic.id.clone())
    );
    assert_eq!(index.topic("no such topic").unwrap(), None);

    let top = index.list_topics(None).unwrap().unwrap();
    let top: Vec<(u64, &str, bool)> =
        top.iter().map(|t| (t.index, t.title.as_str(), t.has_children)).collect();
    assert_eq!(top, [(0, "Welcome", false), (1, "Guide", true), (5, "Reference", false)]);
    let guide = index.list_topics(Some("guide")).unwrap().unwrap();
    let guide: Vec<(&str, Option<&str>, bool)> =
        guide.iter().map(|t| (t.title.as_str(), t.topic_id.as_deref(), t.has_children)).collect();
    assert_eq!(
        guide,
        [
            ("Getting Started's Guide", Some("Getting Started's Guide"), true),
            ("Widget Object", None, false),
        ]
    );
    // By topic id too.
    let deep = index.list_topics(Some("Getting Started's Guide")).unwrap().unwrap();
    assert_eq!(names(&deep, |t| &t.title), ["Deep & Narrow"]);
    assert_eq!(index.list_topics(Some("nope")).unwrap(), None);

    let samples = index.list_samples(None).unwrap();
    let listed: Vec<(&str, SampleLanguage, &str)> =
        samples.iter().map(|s| (s.id.as_str(), s.language, s.project.as_str())).collect();
    assert_eq!(
        listed,
        [
            (
                "cs/Fixture.Spinner/Fixture.Spinner/Program.cs",
                SampleLanguage::CSharp,
                "Fixture.Spinner"
            ),
            (
                "vb/Fixture.Spinner/Fixture.Spinner/Module1.vb",
                SampleLanguage::VisualBasic,
                "Fixture.Spinner"
            ),
        ]
    );
    let source = fs::read_to_string(
        fixtures().join("help/samples/cs/Fixture.Spinner/Fixture.Spinner/Program.cs"),
    )
    .unwrap();
    let sample = index.sample("CS/fixture.spinner/Fixture.Spinner/Program.cs").unwrap().unwrap();
    assert_eq!(sample.source, source);
    // Twelve lines, the last one ended by a line break.
    assert_eq!(samples[0].lines, 12);
    assert_eq!(index.list_samples(Some("fixture.spinner")).unwrap().len(), 2);
    assert!(index.list_samples(Some("other")).unwrap().is_empty());
    assert_eq!(index.sample("cs/none.cs").unwrap(), None);
}

#[test]
fn stats_report_provenance_and_help() {
    let index = full_index("stats");
    let stats = index.stats().unwrap();
    assert_eq!(stats.schema_version, SCHEMA_VERSION);
    assert!(stats.has_help);
    assert!(stats.missing.is_empty(), "{:?}", stats.missing);
    assert_eq!((stats.matched_help_pages, stats.unmatched_help_pages), (11, 10));
    assert!(stats.meta.contains(&("built_at".to_owned(), "2030-01-02T03:04:05Z".to_owned())));
    assert!(stats.meta.contains(&("source_kind".to_owned(), "idl".to_owned())));
    assert!(stats.rows.contains(&("libraries", 3)));
}

// ---------------------------------------------------------------------------------------------
// Signatures only

#[test]
fn signatures_only_index_answers_every_query() {
    let index = signatures_only("signatures-only");
    let stats = index.stats().unwrap();
    assert!(!stats.has_help);
    assert_eq!(stats.missing, ["help pages", "guide topics", "table of contents", "samples"]);
    assert_eq!((stats.matched_help_pages, stats.unmatched_help_pages), (0, 0));

    let r = index.search("turn", &SearchFilters::default(), 10, 0).unwrap();
    assert_eq!(r.hits[0].qualified_name, "Gizmo.Turn");
    assert_eq!(r.hits[0].summary.as_deref(), Some("Turns the gizmo"));

    let gizmo = &index.type_by_name("Gizmo", None).unwrap()[0];
    assert!(!gizmo.has_help);
    assert_eq!(gizmo.description.as_deref(), Some("A gizmo that turns"));
    assert_eq!(gizmo.remarks, None);
    assert_eq!(gizmo.properties.len(), 5);
    assert_eq!(names(&gizmo.events, |m| &m.name), ["Wobbled"]);

    let turn = &index.member("Gizmo", "Turn", None).unwrap()[0];
    assert_eq!(turn.description.as_deref(), Some("Turns the gizmo"));
    assert!(turn.params.iter().all(|p| p.description.is_none()));
    assert!(turn.syntax.is_empty() && turn.examples.is_empty() && turn.see_also.is_empty());
    assert_eq!(
        (turn.remarks.as_ref(), turn.returns.as_ref(), turn.help_page.as_ref()),
        (None, None, None)
    );

    let turn_direction = &index.enum_by_name("TurnDirection", None).unwrap()[0];
    let descriptions: Vec<Option<&str>> =
        turn_direction.values.iter().map(|v| v.description.as_deref()).collect();
    assert_eq!(descriptions, [None, None, Some("Stay put")]);
    assert_eq!(turn_direction.description, None);

    assert_eq!(index.enum_value_lookup("2", 10).unwrap()[0].name, "turnRight");
    assert_eq!(index.topic("anything").unwrap(), None);
    assert_eq!(index.list_topics(None).unwrap(), Some(Vec::new()));
    assert!(index.list_samples(None).unwrap().is_empty());
    assert!(index.type_by_name("Phantom", None).unwrap().is_empty());
}

#[test]
fn sample_programs_are_stored_next_to_the_api_samples() {
    use se_index::help::{ProgramFile, ProgramLanguage};
    let dir = scratch("sample-programs");
    let path = dir.join("index.sqlite");
    let mut builder = IndexBuilder::create(&path).unwrap();
    for library in &libraries() {
        builder.add_library(library).unwrap();
    }
    for sample in read_samples(&fixtures().join("help").join("samples")).unwrap().files {
        builder.add_sample(&sample).unwrap();
    }
    let program = |language, project: &str, path: &str, source: &str| ProgramFile {
        language,
        project: project.to_owned(),
        relative_path: path.to_owned(),
        source: source.to_owned(),
    };
    // The same project name as an API sample: kept apart by the id.
    builder
        .add_sample_program(&program(
            ProgramLanguage::CSharp,
            "Fixture.Spinner",
            "Main.cs",
            "class Main {}\n",
        ))
        .unwrap();
    builder
        .add_sample_program(&program(ProgramLanguage::Cpp, "Gamma", "src/main.cpp", "int x;\n"))
        .unwrap();
    builder
        .add_sample_program(&program(
            ProgramLanguage::VisualBasic6,
            "Beta",
            "Folding.bas",
            "Sub Fold()\nEnd Sub\n",
        ))
        .unwrap();
    builder.finish().unwrap();
    let index = Index::open(&path).unwrap();

    let listed: Vec<(String, SampleLanguage)> =
        index.list_samples(None).unwrap().into_iter().map(|s| (s.id, s.language)).collect();
    assert_eq!(
        listed,
        [
            ("cs/Fixture.Spinner/Fixture.Spinner/Program.cs".to_owned(), SampleLanguage::CSharp),
            ("programs/Beta/Folding.bas".to_owned(), SampleLanguage::VisualBasic6),
            ("programs/Fixture.Spinner/Main.cs".to_owned(), SampleLanguage::CSharp),
            ("programs/Gamma/src/main.cpp".to_owned(), SampleLanguage::Cpp),
            (
                "vb/Fixture.Spinner/Fixture.Spinner/Module1.vb".to_owned(),
                SampleLanguage::VisualBasic
            ),
        ]
    );
    assert_eq!(index.list_samples(Some("fixture.spinner")).unwrap().len(), 3);
    let gamma = index.sample("PROGRAMS/gamma/src/main.cpp").unwrap().unwrap();
    assert_eq!(gamma.language, SampleLanguage::Cpp);
    assert_eq!((gamma.project.as_str(), gamma.path.as_str()), ("Gamma", "src/main.cpp"));

    // Searchable as samples, labelled as sample programs.
    let filters = SearchFilters { library: None, kinds: vec![HitKind::Sample] };
    let hits = index.search("Folding", &filters, 10, 0).unwrap();
    let first = &hits.hits[0];
    assert_eq!(first.qualified_name, "programs/Beta/Folding.bas");
    assert_eq!(first.summary.as_deref(), Some("Visual Basic 6 sample program, project Beta"));
    let hits = index.search("Spinner", &filters, 10, 0).unwrap();
    let summaries: Vec<&str> = hits.hits.iter().filter_map(|h| h.summary.as_deref()).collect();
    assert!(summaries.contains(&"C# sample, project Fixture.Spinner"), "{summaries:?}");
    assert!(summaries.contains(&"C# sample program, project Fixture.Spinner"), "{summaries:?}");
}

#[test]
fn language_tags_round_trip() {
    for language in [
        SampleLanguage::CSharp,
        SampleLanguage::VisualBasic,
        SampleLanguage::Cpp,
        SampleLanguage::VisualBasic6,
    ] {
        assert_eq!(SampleLanguage::from_tag(language.tag()), Some(language));
    }
    let tags: Vec<&str> = [
        SampleLanguage::CSharp,
        SampleLanguage::VisualBasic,
        SampleLanguage::Cpp,
        SampleLanguage::VisualBasic6,
    ]
    .iter()
    .map(|l| l.tag())
    .collect();
    assert_eq!(tags, ["cs", "vb", "cpp", "vb6"]);
    assert_eq!(SampleLanguage::from_tag("java"), None);
    assert_eq!(SCHEMA_VERSION, 2);
}

#[test]
fn every_stored_sample_id_can_be_opened() {
    use se_index::db::MAX_SAMPLE_ID_BYTES;
    use se_index::help::{ProgramFile, ProgramLanguage};
    let dir = scratch("sample-id-limit");
    let path = dir.join("index.sqlite");
    let mut builder = IndexBuilder::create(&path).unwrap();
    for library in &libraries() {
        builder.add_library(library).unwrap();
    }
    // "programs/" (9) + "P/" (2) + the path: 256 bytes exactly fits, 257 does not.
    let fits = format!("{}.cs", "a".repeat(256 - 9 - 2 - 3));
    let over = format!("{}.cs", "b".repeat(256 - 9 - 2 - 3 + 1));
    let program = |path: &str| ProgramFile {
        language: ProgramLanguage::CSharp,
        project: "P".to_owned(),
        relative_path: path.to_owned(),
        source: "class A {}\n".to_owned(),
    };
    assert_eq!(MAX_SAMPLE_ID_BYTES, 256);
    assert!(builder.add_sample_program(&program(&fits)).unwrap());
    assert!(!builder.add_sample_program(&program(&over)).unwrap());
    // The same rule for API samples: "cs/" (3) + "P/" (2) + the path.
    let api = |path: &str| se_index::help::SampleFile {
        language: SampleLanguage::CSharp,
        project: "P".to_owned(),
        relative_path: path.to_owned(),
        source: "class B {}\n".to_owned(),
    };
    assert!(!builder.add_sample(&api(&format!("{}.cs", "c".repeat(256 - 3 - 2 - 3 + 1)))).unwrap());
    builder.finish().unwrap();
    let index = Index::open(&path).unwrap();
    let listed = index.list_samples(None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id.len(), 256);
    assert!(index.sample(&listed[0].id).unwrap().is_some());
}

#[test]
fn sample_line_counts() {
    use se_index::help::{ProgramFile, ProgramLanguage};
    let dir = scratch("sample-lines");
    let path = dir.join("index.sqlite");
    let mut builder = IndexBuilder::create(&path).unwrap();
    for library in &libraries() {
        builder.add_library(library).unwrap();
    }
    for (name, source) in [
        ("a-empty.cs", ""),
        ("b-one-unterminated.cs", "x"),
        ("c-one-terminated.cs", "x\n"),
        ("d-two-unterminated.cs", "x\ny"),
        ("e-two-terminated.cs", "x\r\ny\r\n"),
        ("f-blank-line.cs", "\n"),
    ] {
        let file = ProgramFile {
            language: ProgramLanguage::CSharp,
            project: "P".to_owned(),
            relative_path: name.to_owned(),
            source: source.to_owned(),
        };
        assert!(builder.add_sample_program(&file).unwrap());
    }
    builder.finish().unwrap();
    let index = Index::open(&path).unwrap();
    let counts: Vec<u64> = index.list_samples(None).unwrap().iter().map(|s| s.lines).collect();
    assert_eq!(counts, [0, 1, 1, 2, 2, 1]);
}
