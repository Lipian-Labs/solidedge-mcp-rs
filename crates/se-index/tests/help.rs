// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for `se_index::help` against the hand-written synthetic fixtures in
//! `tests/fixtures/help/`. Every expected value below is written by hand from the fixture text.

use std::fs;
use std::path::{Path, PathBuf};

use se_index::help::{
    ApiKind, CodeBlock, Diagnostic, EnumConstant, HelpError, HelpPage, Language, Link, ListEntry,
    MAX_PAGE_BYTES, MAX_SAMPLE_BYTES, MAX_TOC_BYTES, PageKind, PageName, PageOutcome, Parameter,
    PropertyAccess, SampleLanguage, SampleSkipReason, SkipReason, SkippedSample, StructField,
    TocEntry, classify_file_name, list_pages, parse_page, parse_page_str, parse_toc_str, read_page,
    read_samples, read_toc,
};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    pub(crate) fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("help")
    }

    pub(crate) fn page(name: &str) -> HelpPage {
        match read_page(&fixtures().join(name)).unwrap() {
            PageOutcome::Parsed(page) => *page,
            PageOutcome::Skipped { reason, .. } => panic!("{name} skipped: {reason:?}"),
        }
    }

    /// A fresh, empty scratch folder under the target directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn link(text: &str, href: &str, target: Option<&str>) -> Link {
        Link { text: text.into(), href: href.into(), target: target.map(Into::into) }
    }

    pub(crate) fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }
}

use support::{copy_tree, fixtures, link, page, scratch};

// ---------------------------------------------------------------------------------------------
// File-name classifier

#[test]
fn classifies_api_file_names() {
    assert_eq!(
        classify_file_name("FixtureLib~Widget.html"),
        Some(PageName::Type { library: "FixtureLib".into(), type_name: "Widget".into() })
    );
    assert_eq!(
        classify_file_name("FixtureLib~Widget_members.html"),
        Some(PageName::Members { library: "FixtureLib".into(), type_name: "Widget".into() })
    );
    assert_eq!(
        classify_file_name("FixtureLib~Widget~Spin.html"),
        Some(PageName::Member {
            library: "FixtureLib".into(),
            type_name: "Widget".into(),
            member: "Spin".into(),
        })
    );
    // Event pages carry an `_EV` suffix that is not part of the member name.
    assert_eq!(
        classify_file_name("FixtureLib~Widget~Wobbled_EV.html"),
        Some(PageName::Member {
            library: "FixtureLib".into(),
            type_name: "Widget".into(),
            member: "Wobbled".into(),
        })
    );
    // Underscores elsewhere stay: a member called `_NewItem`, a type ending `_Auto`.
    assert_eq!(
        classify_file_name("FixtureLib~Widgets~_NewItem.html").unwrap().member(),
        Some("_NewItem")
    );
    assert_eq!(
        classify_file_name("FixtureLib~Shape_Auto.html").unwrap().type_name(),
        Some("Shape_Auto")
    );
    assert_eq!(
        classify_file_name("FixtureLib_P.html"),
        Some(PageName::Library { library: "FixtureLib".into() })
    );
    assert_eq!(
        classify_file_name("Other_Lib_references.HTM"),
        Some(PageName::Library { library: "Other_Lib".into() })
    );
}

#[test]
fn classifies_topic_and_odd_file_names() {
    let topic = |stem: &str| Some(PageName::Topic { stem: stem.into() });
    assert_eq!(
        classify_file_name("Getting Started's Guide.html"),
        topic("Getting Started's Guide")
    );
    assert_eq!(
        classify_file_name("Fixture 2030 - What's New.html"),
        topic("Fixture 2030 - What's New")
    );
    assert_eq!(classify_file_name("Welcome.htm"), topic("Welcome"));
    // Malformed API names are topics, not guesses.
    assert_eq!(classify_file_name("~Widget.html"), topic("~Widget"));
    assert_eq!(classify_file_name("Lib~~Spin.html"), topic("Lib~~Spin"));
    assert_eq!(classify_file_name("A~B~C~D.html"), topic("A~B~C~D"));
    assert_eq!(classify_file_name("_P.html"), topic("_P"));
    // Only the last path component counts, with either separator.
    assert_eq!(
        classify_file_name("some/dir\\FixtureLib~Widget~Spin.html").unwrap().kind(),
        PageKind::Member
    );
    // Not a page.
    assert_eq!(classify_file_name("sesdk.hhc"), None);
    assert_eq!(classify_file_name(".html"), None);
    assert_eq!(classify_file_name("FixtureLib~Widget.html.bak"), None);
}

#[test]
fn page_name_accessors() {
    let name = classify_file_name("FixtureLib~Widget~Spin.html").unwrap();
    assert_eq!(name.library(), Some("FixtureLib"));
    assert_eq!(name.type_name(), Some("Widget"));
    assert_eq!(name.member(), Some("Spin"));
    let topic = classify_file_name("Welcome.html").unwrap();
    assert_eq!((topic.library(), topic.type_name(), topic.member()), (None, None, None));
    assert_eq!(topic.kind(), PageKind::Topic);
}

// ---------------------------------------------------------------------------------------------
// API pages

#[test]
fn method_page() {
    let page = page("FixtureLib~Widget~Spin.html");
    assert_eq!(page.title, "Spin Method");
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    let api = page.api().unwrap();
    assert_eq!(api.kind, ApiKind::Method);
    assert_eq!(api.kind_line, None);
    assert_eq!(api.access, None);
    assert_eq!(api.description, "Turns the widget around its hub & reports the \"new\" angle.");
    assert_eq!(
        api.syntax,
        [CodeBlock {
            language: Language::VisualBasic,
            code:
                "Public Function Spin( _\n   ByVal Turns As Double, _\n   Optional ByVal Direction \
                   As SpinDirection _\n) As Double"
                    .into(),
        }]
    );
    assert_eq!(
        api.parameters,
        [
            Parameter { name: "Turns".into(), description: "How many full turns to make.".into() },
            Parameter {
                name: "Direction".into(),
                description:
                    "Value | Description\nspinLeft | Turn to the left\nspinRight | Turn to \
                              the right"
                        .into(),
            },
        ]
    );
    assert_eq!(api.returns.as_deref(), Some("The angle in degrees."));
    assert_eq!(
        api.remarks.as_deref(),
        Some("Spinning a locked widget has no effect.\nCall Unlock first.")
    );
    assert_eq!(api.example_text, None);
    assert_eq!(
        api.examples,
        [
            CodeBlock {
                language: Language::VisualBasicNet,
                code: "Module Demo\n    <STAThread()> _\n    Sub Main()\n        ' spin twice\n        \
                       Dim angle = widget.Spin(2.0)\n\n        Console.WriteLine(\"done\")\n    End \
                       Sub\nEnd Module"
                    .into(),
            },
            CodeBlock {
                language: Language::CSharp,
                code: "class Demo\n{\n\tstatic void Main()\n\t{\n\t\tvar angle = \
                       widget.Spin(2.0);\n\t\tif (angle > 90 && angle < 180) { }\n\t}\n}"
                    .into(),
            },
        ]
    );
    assert_eq!(
        page.see_also,
        [
            link("Widget Object", "FixtureLib~Widget.html", Some("FixtureLib~Widget.html")),
            link(
                "Widget Members",
                "FixtureLib~Widget_members.html#top",
                Some("FixtureLib~Widget_members.html")
            ),
            link("Spinning online", "https://example.invalid/spin.html", None),
        ]
    );
    assert!(api.entries.is_empty() && api.constants.is_empty() && api.fields.is_empty());
}

#[test]
fn property_page() {
    let page = page("FixtureLib~Widget~Colour.html");
    let api = page.api().unwrap();
    assert_eq!(page.title, "Colour Property");
    assert_eq!(api.kind, ApiKind::Property);
    assert_eq!(api.kind_line.as_deref(), Some("Read-write property"));
    assert_eq!(api.access, Some(PropertyAccess::ReadWrite));
    assert_eq!(api.description, "The paint on the widget.");
    assert_eq!(api.syntax[0].code, "Public Property Colour As Long");
    assert!(api.parameters.is_empty() && api.examples.is_empty());
    assert_eq!(api.remarks, None);
    assert_eq!(api.returns, None);
}

#[test]
fn event_page_with_empty_texts() {
    let page = page("FixtureLib~Widget~Wobbled_EV.html");
    let api = page.api().unwrap();
    assert_eq!(page.name.member(), Some("Wobbled"));
    assert_eq!(api.kind, ApiKind::Event);
    assert_eq!(api.description, "");
    assert_eq!(api.parameters, [Parameter { name: "Amount".into(), description: String::new() }]);
    assert_eq!(api.syntax[0].code, "Public Event Wobbled( _\n   ByVal Amount As Double _\n)");
    assert!(page.see_also.is_empty());
}

#[test]
fn type_overview_page() {
    let page = page("FixtureLib~Widget.html");
    let api = page.api().unwrap();
    assert_eq!(page.name.kind(), PageKind::Type);
    assert_eq!(page.title, "Widget Object");
    assert_eq!(api.kind, ApiKind::Object);
    assert_eq!(api.description, "A widget that can spin.");
    assert_eq!(api.remarks.as_deref(), Some("Widgets live in a Gadget."));
    // The object-model image map is a known section with nothing to extract.
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    assert_eq!(
        page.see_also,
        [
            link(
                "Widget Members",
                "FixtureLib~Widget_members.html",
                Some("FixtureLib~Widget_members.html")
            ),
            link("Fixture Gadget Library", "FixtureLib_P.html", Some("FixtureLib_P.html")),
        ]
    );
}

#[test]
fn members_list_page() {
    let page = page("FixtureLib~Widget_members.html");
    let api = page.api().unwrap();
    assert_eq!(api.kind, ApiKind::MembersList);
    let entry = |group: &str, name: &str, target: &str, description: &str| ListEntry {
        group: group.into(),
        name: name.into(),
        target: Some(target.into()),
        description: description.into(),
    };
    assert_eq!(
        api.entries,
        [
            entry("Public Methods", "Spin", "FixtureLib~Widget~Spin.html", "Turns the widget."),
            entry("Public Methods", "Stop", "FixtureLib~Widget~Stop.html", ""),
            entry(
                "Public Properties",
                "Colour",
                "FixtureLib~Widget~Colour.html",
                "The paint on the widget."
            ),
            entry(
                "Events",
                "Wobbled",
                "FixtureLib~Widget~Wobbled_EV.html",
                "Raised after a wobble."
            ),
        ]
    );
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
}

#[test]
fn library_page() {
    let page = page("FixtureLib_P.html");
    let api = page.api().unwrap();
    assert_eq!(page.name, PageName::Library { library: "FixtureLib".into() });
    assert_eq!(api.kind, ApiKind::Library);
    assert_eq!(api.description, "An invented library for parser tests.");
    let names: Vec<(&str, &str, &str)> = api
        .entries
        .iter()
        .map(|e| (e.group.as_str(), e.name.as_str(), e.description.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Classes", "Widget", "A spinning thing."),
            ("Classes", "Gadget", ""),
            ("Public Enumerations", "SpinDirection", "Which way to spin."),
        ]
    );
}

#[test]
fn enum_page() {
    let page = page("FixtureLib~SpinDirection.html");
    let api = page.api().unwrap();
    assert_eq!(api.kind, ApiKind::Enumeration);
    assert_eq!(api.description, "Which way to spin.");
    assert_eq!(
        api.constants,
        [
            EnumConstant {
                name: "spinLeft".into(),
                value: "1".into(),
                description: "Turn to the left".into(),
            },
            EnumConstant {
                name: "spinRight".into(),
                value: "-2".into(),
                description: String::new()
            },
        ]
    );
}

#[test]
fn structure_page() {
    let page = page("FixtureLib~SpinSettings.html");
    let api = page.api().unwrap();
    assert_eq!(api.kind, ApiKind::Structure);
    assert_eq!(
        api.fields,
        [
            StructField {
                name: "speed".into(),
                type_text: "Double".into(),
                description: "Turns per second".into(),
            },
            StructField {
                name: "direction".into(),
                type_text: "SpinDirection".into(),
                description: "Which way".into(),
            },
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Topic pages

#[test]
fn topic_page_keeps_code_and_drops_chrome() {
    let page = page("Getting Started's Guide.html");
    assert_eq!(page.name, PageName::Topic { stem: "Getting Started's Guide".into() });
    assert_eq!(page.title, "Getting Started's Guide");
    let topic = page.topic().unwrap();
    let vb =
        "Module Demo\n    Sub Main()\n        Dim count As Integer = 1\n    End Sub\nEnd Module";
    let cs = "class Demo\n{\n\tstatic void Main() { int count = 1; }\n}";
    assert_eq!(
        topic.code,
        [
            CodeBlock { language: Language::VisualBasic, code: vb.into() },
            CodeBlock { language: Language::CSharp, code: cs.into() },
        ]
    );
    let expected = format!(
        "Welcome to the gizmo guide. This paragraph spans two lines & has a caf\u{e9} and \u{a9} \
         sign.\nRead the Widget page first.\nFirst step\nSecond step\nCode Sample\n\n```vb\n{vb}\n\
         ```\n\n```csharp\n{cs}\n```\n\nThat is all."
    );
    assert_eq!(topic.text, expected);
    assert_eq!(page.see_also, [link("Next Steps", "Next%20Steps.html", Some("Next Steps.html"))]);
}

// ---------------------------------------------------------------------------------------------
// Text normalisation

#[test]
fn template_directives_never_reach_the_text() {
    // In comments (where the generator puts them) and, defensively, in text.
    let html = r#"<html><body><div class="i-page-title-text">Spin $$FixtureHeading$$</div>
        <div id="i-body-content"><!--DXMETADATA format="%%fixturetext%% $$FixtureHeading$$" -->
        <div id="i-description-section-content"><div class="i-description-content">
        Before %%fixturetext%% after.</div></div></div></body></html>"#;
    let PageOutcome::Parsed(page) = parse_page_str("FixtureLib~Widget~Spin.html", html) else {
        panic!("skipped")
    };
    assert_eq!(page.title, "Spin");
    assert_eq!(page.api().unwrap().description, "Before after.");
}

#[test]
fn entities_are_decoded() {
    let html = r#"<div id="i-body-content"><p>a &lt;b&gt; &amp; &quot;c&quot; &#39;d&#39;
        &#x41; caf&eacute; non&nbsp;breaking &unknown; &copy</p></div>"#;
    let PageOutcome::Parsed(page) = parse_page_str("Entities.html", html) else { panic!() };
    // A no-break space is whitespace in prose; an unknown entity stays as written; `&copy`
    // without a semicolon is decoded, as browsers do.
    assert_eq!(
        page.topic().unwrap().text,
        "a <b> & \"c\" 'd' A caf\u{e9} non breaking &unknown; \u{a9}"
    );
}

#[test]
fn code_whitespace_is_preserved() {
    let html = "<div id=\"i-body-content\"><pre>\r\n\r\nfirst\r\n\tindented\u{a0}line  \r\n\r\n    \
                <b>four</b>&nbsp;spaces<br>after break\r\n\r\n</pre></div>";
    let PageOutcome::Parsed(page) = parse_page_str("Code.html", html) else { panic!() };
    assert_eq!(
        page.topic().unwrap().code,
        [CodeBlock {
            language: Language::Unspecified,
            code: "first\n\tindented line\n\n    four spaces\nafter break".into(),
        }]
    );
}

#[test]
fn bom_and_utf16_input() {
    let html = "<div class=\"i-page-title-text\">Caf\u{e9}</div><div id=\"i-body-content\">x</div>";
    let mut utf8 = vec![0xEF, 0xBB, 0xBF];
    utf8.extend_from_slice(html.as_bytes());
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(html.encode_utf16().flat_map(u16::to_le_bytes));
    for bytes in [utf8, utf16] {
        let PageOutcome::Parsed(page) = parse_page("Welcome.html", &bytes) else { panic!() };
        assert_eq!(page.title, "Caf\u{e9}");
        assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    }
    let PageOutcome::Parsed(page) = parse_page("Welcome.html", b"<p>bad \xFF byte</p>") else {
        panic!()
    };
    assert!(page.diagnostics.contains(&Diagnostic::InvalidEncoding));
    assert_eq!(page.topic().unwrap().text, "bad \u{FFFD} byte");
}

// ---------------------------------------------------------------------------------------------
// Bad input

#[test]
fn malformed_page_returns_what_it_can() {
    let page = page("FixtureLib~Widget~Odd.html");
    assert_eq!(page.title, "Odd Method");
    let api = page.api().unwrap();
    assert_eq!(api.kind, ApiKind::Method);
    assert_eq!(api.description, "Starts fine\nthen\nbreaks &bogus; &");
    assert_eq!(
        api.parameters,
        [
            Parameter { name: "first".into(), description: "one".into() },
            Parameter { name: "second".into(), description: "two".into() },
        ]
    );
    assert_eq!(page.diagnostics, [Diagnostic::UnknownSection("mystery".into())]);
}

#[test]
fn page_without_title_or_body_content() {
    let PageOutcome::Parsed(page) = parse_page_str("Lib~Thing~Bare.html", "<p>just text</p>")
    else {
        panic!()
    };
    assert_eq!(page.title, "");
    assert_eq!(page.diagnostics, [Diagnostic::NoTitle, Diagnostic::NoBodyContent]);
    assert_eq!(page.api().unwrap().description, "");
}

#[test]
fn skipped_pages() {
    assert_eq!(
        parse_page("notes.txt", b"<p>x</p>"),
        PageOutcome::Skipped { file_name: "notes.txt".into(), reason: SkipReason::NotHtml }
    );
    assert_eq!(
        parse_page("Empty.html", b" \r\n\t"),
        PageOutcome::Skipped { file_name: "Empty.html".into(), reason: SkipReason::Empty }
    );
    let big = vec![b' '; usize::try_from(MAX_PAGE_BYTES).unwrap() + 1];
    assert_eq!(
        parse_page("Big.html", &big),
        PageOutcome::Skipped {
            file_name: "Big.html".into(),
            reason: SkipReason::TooLarge { size: MAX_PAGE_BYTES + 1, limit: MAX_PAGE_BYTES },
        }
    );
}

#[test]
fn deeply_nested_input_does_not_overflow() {
    let html = format!(
        "<div id=\"i-body-content\">{}deep{}</div>",
        "<div><b>".repeat(50_000),
        "</b></div>".repeat(50_000)
    );
    let PageOutcome::Parsed(page) = parse_page_str("Deep.html", &html) else { panic!() };
    assert!(page.diagnostics.contains(&Diagnostic::TooDeep));
    assert_eq!(page.topic().unwrap().text, "deep");
}

#[test]
fn size_caps_are_enforced_before_reading() {
    let dir = scratch("help-size-caps");
    let path = dir.join("Huge.html");
    // A sparse file: the size is checked from the metadata, nothing is read.
    let file = fs::File::create(&path).unwrap();
    file.set_len(MAX_PAGE_BYTES + 1).unwrap();
    drop(file);
    match read_page(&path) {
        Err(HelpError::TooLarge { size, limit, .. }) => {
            assert_eq!((size, limit), (MAX_PAGE_BYTES + 1, MAX_PAGE_BYTES));
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }
    let toc = dir.join("big.hhc");
    fs::File::create(&toc).unwrap().set_len(MAX_TOC_BYTES + 1).unwrap();
    assert!(matches!(read_toc(&toc), Err(HelpError::TooLarge { .. })));
    assert!(matches!(read_page(&dir.join("missing.html")), Err(HelpError::Io { .. })));
}

#[test]
fn lists_only_page_files() {
    let pages = list_pages(&fixtures()).unwrap();
    let names: Vec<String> =
        pages.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(
        names,
        [
            "FixtureLib_P.html",
            "FixtureLib~SpinDirection.html",
            "FixtureLib~SpinSettings.html",
            "FixtureLib~Widget.html",
            "FixtureLib~Widget_members.html",
            "FixtureLib~Widget~Colour.html",
            "FixtureLib~Widget~Odd.html",
            "FixtureLib~Widget~Spin.html",
            "FixtureLib~Widget~Wobbled_EV.html",
            "Getting Started's Guide.html",
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Table of contents

#[test]
fn table_of_contents() {
    let toc = read_toc(&fixtures().join("toc.hhc")).unwrap();
    let entry = |title: &str, local: Option<&str>, depth: usize, parent: Option<usize>| TocEntry {
        title: title.into(),
        local: local.map(Into::into),
        depth,
        parent,
    };
    assert_eq!(
        toc.entries,
        [
            entry("Welcome", Some("Welcome.html"), 0, None),
            entry("Guide", None, 0, None),
            entry("Getting Started's Guide", Some("Getting Started's Guide.html"), 1, Some(1)),
            entry("Deep & Narrow", Some("Deep.html"), 2, Some(2)),
            entry("Widget Object", Some("FixtureLib~Widget.html"), 1, Some(1)),
            entry("Reference", Some("FixtureLib_P.html"), 0, None),
        ]
    );
    assert_eq!(toc.children(1), [2, 4]);
    assert_eq!(toc.index_by_local().get("FixtureLib~Widget.html"), Some(&4));
}

#[test]
fn table_of_contents_tolerates_unbalanced_lists() {
    let toc = parse_toc_str(
        r#"</UL><UL><UL><UL><LI><OBJECT type="text/sitemap"><param name="Name" value="Deep">
        </OBJECT></UL></UL><LI><OBJECT type="text/sitemap"><param name="Local" value="a.html">
        </OBJECT><OBJECT type="text/sitemap"></OBJECT>"#,
    );
    assert_eq!(
        toc.entries,
        [
            TocEntry { title: "Deep".into(), local: None, depth: 2, parent: None },
            TocEntry { title: String::new(), local: Some("a.html".into()), depth: 0, parent: None },
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Samples

#[test]
fn reads_samples_and_skips_build_output() {
    let root = scratch("help-samples");
    copy_tree(&fixtures().join("samples"), &root);
    // Build output and IDE folders are git-ignored, so they are made here, from a committed
    // fixture file, instead of being committed.
    let project = root.join("cs").join("Fixture.Spinner").join("Fixture.Spinner");
    let program = fs::read(project.join("Program.cs")).unwrap();
    for dir in [
        project.join("bin").join("Debug"),
        project.join("obj"),
        root.join("cs").join("Fixture.Spinner").join(".vs"),
    ] {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Generated.cs"), &program).unwrap();
    }
    fs::File::create(project.join("Big.cs")).unwrap().set_len(MAX_SAMPLE_BYTES + 1).unwrap();

    let set = read_samples(&root).unwrap();
    let files: Vec<(SampleLanguage, &str, &str)> = set
        .files
        .iter()
        .map(|f| (f.language, f.project.as_str(), f.relative_path.as_str()))
        .collect();
    assert_eq!(
        files,
        [
            (SampleLanguage::CSharp, "Fixture.Spinner", "Fixture.Spinner/Program.cs"),
            (SampleLanguage::VisualBasic, "Fixture.Spinner", "Fixture.Spinner/Module1.vb"),
        ]
    );
    let expected_cs = fs::read_to_string(project.join("Program.cs")).unwrap();
    assert_eq!(set.files[0].source, expected_cs);
    // The BOM is gone.
    assert!(set.files[1].source.starts_with("' SPDX-License-Identifier"));
    assert!(set.files[1].source.contains("    Sub Main()\n        Console.WriteLine(\"spin\")\n"));

    let skip = |path: &str, reason: SampleSkipReason| SkippedSample { path: path.into(), reason };
    assert_eq!(
        set.skipped,
        [
            skip("cs/Fixture.Spinner/.vs", SampleSkipReason::BuildOutput),
            skip(
                "cs/Fixture.Spinner/Fixture.Spinner/Big.cs",
                SampleSkipReason::TooLarge { size: MAX_SAMPLE_BYTES + 1, limit: MAX_SAMPLE_BYTES },
            ),
            skip(
                "cs/Fixture.Spinner/Fixture.Spinner/Forms/MainForm.Designer.cs",
                SampleSkipReason::Generated
            ),
            skip(
                "cs/Fixture.Spinner/Fixture.Spinner/Properties/AssemblyInfo.cs",
                SampleSkipReason::Generated
            ),
            skip("cs/Fixture.Spinner/Fixture.Spinner/bin", SampleSkipReason::BuildOutput),
            skip("cs/Fixture.Spinner/Fixture.Spinner/obj", SampleSkipReason::BuildOutput),
            skip("cs/Loose.cs", SampleSkipReason::OutsideProject),
            skip(
                "vb/Fixture.Spinner/Fixture.Spinner/My Project/AssemblyInfo.vb",
                SampleSkipReason::Generated
            ),
        ]
    );
}

#[test]
fn samples_folder_must_exist() {
    let missing = scratch("help-samples-missing").join("nope");
    assert!(matches!(read_samples(&missing), Err(HelpError::Io { .. })));
}
