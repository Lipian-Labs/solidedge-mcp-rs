// SPDX-License-Identifier: MIT OR Apache-2.0
//! The walk against a scripted link model: levels, files seen twice, the folder rule, the file
//! next to the parent, the limits, and that every collection and document is given back, also
//! when the walk fails. Paths are invented.

use std::cell::Cell;
use std::collections::HashMap;
use std::time::Duration;

use super::*;
use crate::backend::links::STATUS_OK;
use crate::backend::links::paths::tests::FakeFiles;

/// Links by file (upper case); a file without an entry answers no collection.
#[derive(Default)]
struct Model {
    links: HashMap<String, Vec<(String, i64)>>,
    lists: usize,
    nodes: usize,
    fail_on: Option<String>,
}

impl Model {
    fn with(mut self, file: &str, links: &[(&str, i64)]) -> Self {
        let links = links.iter().map(|(n, s)| ((*n).to_owned(), *s)).collect();
        self.links.insert(file.to_uppercase(), links);
        self
    }
}

impl LinkSource for Model {
    type Node = String;
    type List = String;

    fn list(&mut self, node: &String) -> Result<Option<(String, usize)>, BackendError> {
        let Some(links) = self.links.get(&node.to_uppercase()) else { return Ok(None) };
        self.lists = self.lists.wrapping_add(1);
        Ok(Some((node.clone(), links.len())))
    }

    fn item(&mut self, list: &String, index: usize) -> Result<RawLink<String>, BackendError> {
        if self.fail_on.as_deref() == Some(list.as_str()) {
            return Err(BackendError::Timeout {
                what: "LinkedDocuments.Item".to_owned(),
                waited: Duration::from_millis(5),
            });
        }
        let (full, status) = self.links[&list.to_uppercase()][index.wrapping_sub(1)].clone();
        self.nodes = self.nodes.wrapping_add(1);
        let file = split_member(&full).0.to_owned();
        Ok(RawLink { node: Some(file), full_name: Some(full), status: Some(status) })
    }

    fn release_node(&mut self, _node: String) {
        self.nodes = self.nodes.wrapping_sub(1);
    }

    fn release_list(&mut self, _list: String) {
        self.lists = self.lists.wrapping_sub(1);
    }
}

const TOP: &str = r"C:\Copy\Top.asm";

fn model() -> Model {
    Model::default()
        .with(
            TOP,
            &[
                (r"C:\Copy\Sub.asm", STATUS_OK),
                (r"C:\Orig\Bracket.par", STATUS_OK),
                (r"C:\Copy\Gone.par", STATUS_NOT_FOUND),
            ],
        )
        .with(r"C:\Copy\Sub.asm", &[(TOP, STATUS_OK), (r"C:\Copy\Bolt.par!M6", STATUS_OK)])
        .with(r"C:\Orig\Bracket.par", &[])
        .with(r"C:\Copy\Bolt.par", &[])
}

fn disk() -> FakeFiles {
    FakeFiles::default()
        .file(TOP)
        .file(r"C:\Copy\Sub.asm")
        .file(r"C:\Orig\Bracket.par")
        .file(r"C:\Copy\Bolt.par")
}

fn zero() -> Duration {
    Duration::ZERO
}

fn setup<'a>(files: &'a FakeFiles, depth: usize, clock: &'a dyn Fn() -> Duration) -> WalkSetup<'a> {
    WalkSetup {
        root_file: TOP,
        folder: Some(r"C:\Copy"),
        depth,
        max_files: 100,
        max_time: Duration::from_secs(60),
        files,
        clock,
    }
}

/// `(path, full name, status, links, flags)` of each item, flags as letters: o outside,
/// a shown above, m not on disk, i opens instead.
fn rows(walked: &Walked) -> Vec<(String, String, Option<i64>, Option<usize>, String)> {
    walked
        .items
        .iter()
        .map(|i| {
            let place: Vec<String> = i.path.iter().map(usize::to_string).collect();
            let mut flags = String::new();
            for (yes, letter) in [
                (i.outside, 'o'),
                (i.shown_above, 'a'),
                (i.on_disk == Some(false), 'm'),
                (i.opens_instead.is_some(), 'i'),
            ] {
                if yes {
                    flags.push(letter);
                }
            }
            (place.join("/"), i.full_name.clone().unwrap(), i.status, i.links, flags)
        })
        .collect()
}

fn row(
    path: &str,
    full: &str,
    status: i64,
    links: Option<usize>,
    flags: &str,
) -> (String, String, Option<i64>, Option<usize>, String) {
    (path.to_owned(), full.to_owned(), Some(status), links, flags.to_owned())
}

#[test]
fn one_level_counts_what_lies_below() {
    let (mut source, files) = (model(), disk());
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 1, &zero)).unwrap();
    assert_eq!(walked.root_links, Some(3));
    assert_eq!(
        rows(&walked),
        [
            row("1", r"C:\Copy\Sub.asm", 0, Some(2), ""),
            row("2", r"C:\Orig\Bracket.par", 0, Some(0), "o"),
            row("3", r"C:\Copy\Gone.par", 6, None, "m"),
        ]
    );
    assert_eq!(walked.files, 4);
    assert_eq!(walked.stop, None);
    assert_eq!((source.lists, source.nodes), (0, 0), "everything is given back");
}

#[test]
fn deeper_levels_stop_at_files_already_seen() {
    let (mut source, files) = (model(), disk());
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 2, &zero)).unwrap();
    assert_eq!(
        rows(&walked),
        [
            row("1", r"C:\Copy\Sub.asm", 0, Some(2), ""),
            row("1/1", TOP, 0, None, "a"),
            row("1/2", r"C:\Copy\Bolt.par!M6", 0, Some(0), ""),
            row("2", r"C:\Orig\Bracket.par", 0, Some(0), "o"),
            row("3", r"C:\Copy\Gone.par", 6, None, "m"),
        ]
    );
    assert_eq!((source.lists, source.nodes), (0, 0));
}

#[test]
fn members_of_one_family_count_as_one_file() {
    let mut source = Model::default()
        .with(TOP, &[(r"C:\Copy\Bolt.par!M6", 0), (r"c:\copy\bolt.par!M8", 0)])
        .with(r"C:\Copy\Bolt.par", &[]);
    let files = disk();
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 3, &zero)).unwrap();
    let flags: Vec<String> = rows(&walked).into_iter().map(|r| r.4).collect();
    assert_eq!(flags, ["", "a"]);
    assert_eq!(walked.files, 2);
}

#[test]
fn a_file_of_the_same_name_next_to_the_parent_is_opened_instead() {
    let mut source = Model::default().with(TOP, &[(r"C:\Orig\Bracket.par", 0)]);
    let files = disk().file(r"C:\Copy\Bracket.par");
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 1, &zero)).unwrap();
    let item = &walked.items[0];
    assert_eq!(item.opens_instead.as_deref(), Some(r"C:\Copy\Bracket.par"));
    assert!(!item.outside, "the file it opens is inside the folder");
}

#[test]
fn a_link_to_another_server_is_marked_and_never_looked_up() {
    let far = r"\\elsewhere\share\Far.asm";
    let mut source = Model::default()
        .with(TOP, &[(far, STATUS_OK)])
        .with(far, &[(r"\\elsewhere\share\Deep.par", STATUS_OK)]);
    // The file is there, so a lookup would show as `on_disk`.
    let files = disk().file(far);
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 5, &zero)).unwrap();
    assert_eq!(walked.items.len(), 1, "its own links are not read");
    let item = &walked.items[0];
    assert!(item.other_server && item.outside);
    assert_eq!((item.on_disk, item.links), (None, None));
    assert_eq!((source.lists, source.nodes), (0, 0));
}

#[test]
fn without_a_folder_nothing_is_outside() {
    let (mut source, files) = (model(), disk());
    let mut setup = setup(&files, 1, &zero);
    setup.folder = None;
    let walked = walk(&mut source, &TOP.to_owned(), &setup).unwrap();
    assert!(walked.items.iter().all(|i| !i.outside));
}

#[test]
fn the_walk_stops_at_its_file_limit() {
    let (mut source, files) = (model(), disk());
    let mut setup = setup(&files, 2, &zero);
    setup.max_files = 2;
    let walked = walk(&mut source, &TOP.to_owned(), &setup).unwrap();
    assert_eq!(walked.items.len(), 1);
    assert_eq!(walked.stop, Some(WalkStop::Files(2)));
    assert_eq!((source.lists, source.nodes), (0, 0), "the open collections are given back");
}

#[test]
fn the_walk_stops_at_its_time_limit() {
    let (mut source, files) = (model(), disk());
    let ticks = Cell::new(0u64);
    let clock = || {
        ticks.set(ticks.get().wrapping_add(1));
        Duration::from_secs(ticks.get())
    };
    let mut setup = setup(&files, 2, &clock);
    setup.max_time = Duration::from_secs(3);
    let walked = walk(&mut source, &TOP.to_owned(), &setup).unwrap();
    assert!(matches!(walked.stop, Some(WalkStop::Time(t)) if t >= Duration::from_secs(3)));
    assert_eq!(walked.items.len(), 2);
    assert_eq!((source.lists, source.nodes), (0, 0));
}

#[test]
fn a_failed_read_gives_everything_back() {
    let mut source = model();
    source.fail_on = Some(r"C:\Copy\Sub.asm".to_owned());
    let files = disk();
    let err = walk(&mut source, &TOP.to_owned(), &setup(&files, 2, &zero)).unwrap_err();
    assert!(matches!(err, BackendError::Timeout { .. }), "{err:?}");
    assert_eq!((source.lists, source.nodes), (0, 0));
}

#[test]
fn depth_zero_reads_nothing_and_a_file_without_links_has_none() {
    let (mut source, files) = (model(), disk());
    let walked = walk(&mut source, &TOP.to_owned(), &setup(&files, 0, &zero)).unwrap();
    assert!(walked.items.is_empty() && walked.root_links.is_none());
    let mut lone = Model::default();
    let walked = walk(&mut lone, &TOP.to_owned(), &setup(&files, 1, &zero)).unwrap();
    assert_eq!(walked.root_links, Some(0));
    assert_eq!(file_key(r"c:/x/ä.par"), r"C:\X\Ä.PAR");
}
