// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bounded walk of a link tree, over a [`LinkSource`] (Design Manager in `com/links.rs`,
//! scripted in the tests).
//!
//! Design Manager gives a file's direct links only, so nested ones are walked: depth first,
//! one link collection open per level. Parts and assemblies link to each other (a part's
//! variables can link to the top assembly), so a file already seen (compared by Windows rules,
//! ignoring case; a family member counts as its file) is marked "shown above" and not walked
//! again. The walk stops after a number of distinct files and after a time, and says so.
//!
//! Each link is also checked on disk: whether its file is there, whether a file of the same name
//! next to its parent would be opened instead (Solid Edge looks there first), and whether the
//! file it opens lies outside the folder asked about. A link to a server other than the root
//! file's own is only marked: looking it up would sign in to a server the file chose.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use super::paths::{Files, dir_of, inside, other_server, plain};
use super::{LinkInfo, STATUS_NOT_FOUND, WalkStop, last_part, split_member};
use crate::backend::BackendError;

/// One link as the source returns it.
#[derive(Debug)]
pub struct RawLink<N> {
    /// The linked document, to walk on; `None` when the source did not return it.
    pub node: Option<N>,
    /// Its `FullName`.
    pub full_name: Option<String>,
    /// Its `Status`.
    pub status: Option<i64>,
}

/// Where the links come from.
pub trait LinkSource {
    /// A document.
    type Node;
    /// A document's link collection.
    type List;

    /// The links of `node` and how many there are; `None` when it has none to give.
    ///
    /// # Errors
    ///
    /// What fails the whole walk (the source went away, timed out).
    fn list(&mut self, node: &Self::Node) -> Result<Option<(Self::List, usize)>, BackendError>;

    /// The link at 1-based `index` of `list`.
    ///
    /// # Errors
    ///
    /// As [`LinkSource::list`].
    fn item(
        &mut self,
        list: &Self::List,
        index: usize,
    ) -> Result<RawLink<Self::Node>, BackendError>;

    /// Give a document back.
    fn release_node(&mut self, node: Self::Node);

    /// Give a collection back.
    fn release_list(&mut self, list: Self::List);
}

/// What one walk is asked to do.
pub struct WalkSetup<'a> {
    /// The root file's full path.
    pub root_file: &'a str,
    /// Links that lead outside this folder are marked.
    pub folder: Option<&'a str>,
    /// How many levels.
    pub depth: usize,
    /// The most distinct files, the root included.
    pub max_files: usize,
    /// The longest the walk may take, by `clock`.
    pub max_time: Duration,
    /// The file system, for the checks on disk.
    pub files: &'a dyn Files,
    /// The time since a fixed start.
    pub clock: &'a dyn Fn() -> Duration,
}

/// What a walk found.
#[derive(Debug, Default)]
pub struct Walked {
    /// The root's direct links, when they were counted.
    pub root_links: Option<usize>,
    /// The links, depth first.
    pub items: Vec<LinkInfo>,
    /// Why it stopped early.
    pub stop: Option<WalkStop>,
    /// Distinct files read, the root included.
    pub files: usize,
}

/// One collection being walked.
struct Frame<L> {
    list: L,
    count: usize,
    next: usize,
    path: Vec<usize>,
    /// The folder of the file the links belong to.
    dir: String,
}

/// `path` as a key that equal file names share: upper case by simple mapping, `/` as `\`.
#[must_use]
pub fn file_key(path: &str) -> String {
    path.chars()
        .map(|c| {
            if c == '/' {
                return '\\';
            }
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// Walk the links below `root` as `setup` says. Every collection the walk opens and every
/// document it is given is released before it returns, on errors too; `root` stays the
/// caller's.
///
/// # Errors
///
/// What the source reports as failing the whole walk.
pub fn walk<S: LinkSource>(
    source: &mut S,
    root: &S::Node,
    setup: &WalkSetup<'_>,
) -> Result<Walked, BackendError> {
    let mut walker = Walker {
        source,
        setup,
        walked: Walked { files: 1, ..Walked::default() },
        seen: HashSet::from([file_key(setup.root_file)]),
        stack: Vec::new(),
        started: (setup.clock)(),
    };
    let result = walker.run(root);
    let Walker { source, walked, stack, .. } = walker;
    for frame in stack {
        source.release_list(frame.list);
    }
    result.map(|()| walked)
}

/// The state of one walk.
struct Walker<'s, 'w, S: LinkSource> {
    source: &'s mut S,
    setup: &'w WalkSetup<'w>,
    walked: Walked,
    seen: HashSet<String>,
    stack: Vec<Frame<S::List>>,
    started: Duration,
}

impl<S: LinkSource> Walker<'_, '_, S> {
    /// Open the root's links, then walk them.
    fn run(&mut self, root: &S::Node) -> Result<(), BackendError> {
        if self.setup.depth == 0 {
            return Ok(());
        }
        match self.source.list(root)? {
            Some((list, count)) => {
                self.walked.root_links = Some(count);
                let dir = dir_of(self.setup.root_file).to_owned();
                self.stack.push(Frame { list, count, next: 1, path: Vec::new(), dir });
            }
            None => self.walked.root_links = Some(0),
        }
        while self.step()? {}
        Ok(())
    }

    /// One link, or the end of one collection; `false` when the walk is over.
    fn step(&mut self) -> Result<bool, BackendError> {
        let Some(frame) = self.stack.last_mut() else {
            return Ok(false);
        };
        if frame.next > frame.count {
            if let Some(done) = self.stack.pop() {
                self.source.release_list(done.list);
            }
            return Ok(true);
        }
        let spent = (self.setup.clock)().saturating_sub(self.started);
        if spent >= self.setup.max_time {
            self.walked.stop = Some(WalkStop::Time(spent));
            return Ok(false);
        }
        if self.walked.files >= self.setup.max_files {
            self.walked.stop = Some(WalkStop::Files(self.walked.files));
            return Ok(false);
        }
        let at = frame.next;
        frame.next = at.saturating_add(1);
        let mut path = frame.path.clone();
        path.push(at);
        let dir = frame.dir.clone();
        let raw = self.source.item(&frame.list, at)?;
        let (info, opened) = decorate((raw.full_name, raw.status), &dir, self.setup);
        let info = LinkInfo { path, ..info };
        self.visit(raw.node, info, opened.as_deref())?;
        Ok(true)
    }

    /// Record one link; for a file not seen before, count its own links and, above the last
    /// level, walk them next. The node is released here.
    fn visit(
        &mut self,
        node: Option<S::Node>,
        mut info: LinkInfo,
        opened: Option<&str>,
    ) -> Result<(), BackendError> {
        match (opened, node) {
            (Some(file), node) if !self.seen.insert(file_key(file)) => {
                info.shown_above = true;
                if let Some(node) = node {
                    self.source.release_node(node);
                }
            }
            (Some(file), Some(node)) => {
                self.walked.files = self.walked.files.saturating_add(1);
                self.descend(node, &mut info, file)?;
            }
            (Some(_), None) => self.walked.files = self.walked.files.saturating_add(1),
            (None, Some(node)) => self.source.release_node(node),
            (None, None) => {}
        }
        self.walked.items.push(info);
        Ok(())
    }

    /// Count the links of a new file and, above the last level, put them on the stack. A file
    /// not found at its link has none to give and is not asked, nor is one on another server.
    fn descend(
        &mut self,
        node: S::Node,
        info: &mut LinkInfo,
        file: &str,
    ) -> Result<(), BackendError> {
        if info.other_server || info.status == Some(STATUS_NOT_FOUND) {
            self.source.release_node(node);
            return Ok(());
        }
        let listed = self.source.list(&node);
        self.source.release_node(node);
        match listed? {
            Some((list, count)) => {
                info.links = Some(count);
                if info.path.len() < self.setup.depth && count > 0 {
                    let (path, dir) = (info.path.clone(), dir_of(file).to_owned());
                    self.stack.push(Frame { list, count, next: 1, path, dir });
                } else {
                    self.source.release_list(list);
                }
            }
            None => info.links = Some(0),
        }
        Ok(())
    }
}

/// A link's fields and the checks on disk; also the file it opens (its own file, or the one of
/// the same name next to its parent), `None` when the link has no name.
fn decorate(
    (full_name, status): (Option<String>, Option<i64>),
    parent_dir: &str,
    setup: &WalkSetup<'_>,
) -> (LinkInfo, Option<String>) {
    let read = full_name.is_some() || status.is_some();
    let mut info = LinkInfo { read, status, ..LinkInfo::default() };
    let Some(full) = full_name else {
        return (info, None);
    };
    let (file, _) = split_member(&full);
    let files = setup.files;
    info.other_server = other_server(setup.root_file, file);
    if !info.other_server {
        info.on_disk = Some(files.is_file(Path::new(file)));
    }
    let beside = format!("{parent_dir}\\{}", last_part(file));
    if !parent_dir.is_empty()
        && !crate::live::same_file_name(dir_of(file), parent_dir)
        && files.is_file(Path::new(&beside))
    {
        info.opens_instead = Some(beside);
    }
    let opened = info.opens_instead.clone().unwrap_or_else(|| file.to_owned());
    if let Some(folder) = setup.folder {
        // The real location when the file is there (`..`, links and junctions resolved).
        let real = if other_server(setup.root_file, &opened) {
            None
        } else {
            files.canonical(Path::new(&opened)).ok().and_then(|p| plain(&p))
        };
        info.outside = !inside(folder, real.as_deref().unwrap_or(&opened));
    }
    info.full_name = Some(full);
    (info, Some(opened))
}

#[cfg(test)]
mod tests;
