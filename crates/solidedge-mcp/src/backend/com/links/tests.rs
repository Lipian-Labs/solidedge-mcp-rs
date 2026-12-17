// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Design Manager side against a scripted [`Automation`] double: a few files on a pretend
//! disk with their links, opened, walked, closed and repointed. Every object is a counted
//! handle that must be given back; `DisplayAlerts` must be back to what it was; a `Replace`
//! changes the pretend file at once, as Design Manager does. Paths are invented.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, AutomationError, Handle, Target, Value};

use super::*;
use crate::backend::DialogInfo;
use crate::backend::links::paths::tests::FakeFiles;
use crate::backend::links::{ChangeRequest, MAX_WALK_TIME};

const TOP: &str = r"C:\Copy\Top.asm";

/// An object of the pretend Design Manager.
#[derive(Clone, Debug)]
enum Obj {
    /// An opened document.
    Doc(String),
    /// The links of a file.
    List(String),
    /// Link `index` (0-based) of a file.
    Link(String, usize),
}

#[derive(Default)]
struct State {
    /// Links by file (upper case).
    disk: HashMap<String, Vec<String>>,
    live: HashMap<Handle, Obj>,
    minted: u32,
    alerts: Option<Value>,
    log: Vec<String>,
    /// Files that open but are no models (upper case): status 6, no links.
    opaque: Vec<String>,
    /// `Replace` answers 0 but changes nothing.
    replace_ignored: bool,
}

#[derive(Default)]
struct Dm(Mutex<State>);

fn missing() -> AutomationError {
    AutomationError::MemberNotFound {
        member: "x".to_owned(),
        access: Access::Get,
        hresult: 0x8002_0003_u32 as i32,
    }
}

fn not_found_file() -> AutomationError {
    AutomationError::Exception {
        member: "Open".to_owned(),
        source: None,
        description: None,
        code: 0,
        scode: 0x8003_0002_u32 as i32,
    }
}

impl State {
    fn mint(&mut self, obj: Obj) -> Value {
        self.minted = self.minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", self.minted).parse().unwrap();
        self.live.insert(handle, obj);
        Value::Object(handle)
    }

    fn status(&self, file: &str) -> i64 {
        if self.disk.contains_key(&file.to_uppercase()) { 0 } else { 6 }
    }

    fn opens(&self, file: &str) -> bool {
        let key = file.to_uppercase();
        self.disk.contains_key(&key) || self.opaque.contains(&key)
    }

    fn link_name(&self, file: &str, index: usize) -> String {
        self.disk[&file.to_uppercase()][index].clone()
    }

    /// What `LinkedDocuments` answers for `file`.
    fn linked(&mut self, file: &str) -> Value {
        if self.disk.contains_key(&file.to_uppercase()) {
            self.mint(Obj::List(file.to_owned()))
        } else {
            Value::Nothing
        }
    }

    fn get(
        &mut self,
        obj: Option<Obj>,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        Ok(match (obj, name, args) {
            (None, "DisplayAlerts", []) => self.alerts.clone().ok_or_else(missing)?,
            (Some(Obj::Doc(f)), "Status", []) => Value::Int(self.status(&f)),
            (Some(Obj::Doc(f)), "FullName", []) => Value::Str(f),
            (Some(Obj::Doc(f)), "LinkedDocuments", []) => self.linked(&f),
            (Some(Obj::List(f)), "Count", []) => {
                Value::Int(self.disk[&f.to_uppercase()].len() as i64)
            }
            (Some(Obj::List(f)), "Item", [Value::Int(i)]) => {
                let at = usize::try_from(*i).unwrap().wrapping_sub(1);
                self.mint(Obj::Link(f, at))
            }
            (Some(Obj::Link(f, i)), "FullName", []) => Value::Str(self.link_name(&f, i)),
            (Some(Obj::Link(f, i)), "Status", []) => {
                let name = self.link_name(&f, i);
                Value::Int(self.status(split_file(&name)))
            }
            (Some(Obj::Link(f, i)), "LinkedDocuments", []) => {
                let name = self.link_name(&f, i);
                self.linked(split_file(&name))
            }
            _ => return Err(missing()),
        })
    }

    fn call(
        &mut self,
        obj: Option<Obj>,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        Ok(match (obj, name, args) {
            (None, "Open", [Value::Str(path)]) => {
                if !self.opens(path) {
                    return Err(not_found_file());
                }
                self.mint(Obj::Doc(path.clone()))
            }
            (Some(Obj::Doc(_)), "Close", []) => Value::Empty,
            (Some(Obj::Doc(_)), "SaveAllLinks", []) => Value::Int(0),
            (Some(Obj::Link(f, i)), "Replace", [Value::Str(to)]) => {
                if !self.replace_ignored {
                    self.disk.get_mut(&f.to_uppercase()).unwrap()[i] = to.clone();
                }
                Value::Int(0)
            }
            _ => return Err(missing()),
        })
    }
}

fn split_file(full: &str) -> &str {
    crate::backend::links::split_member(full).0
}

impl Dm {
    fn with(files: &[(&str, &[&str])]) -> Self {
        let mut state = State { alerts: Some(Value::Bool(true)), ..State::default() };
        for (file, links) in files {
            let links = links.iter().map(|l| (*l).to_owned()).collect();
            state.disk.insert(file.to_uppercase(), links);
        }
        Self(Mutex::new(state))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn object(&self, target: Target) -> Result<Option<Obj>, AutomationError> {
        match target {
            Target::Root => Ok(None),
            Target::Object(h) => match self.state().live.get(&h) {
                Some(obj) => Ok(Some(obj.clone())),
                None => Err(AutomationError::StaleHandle { handle: h }),
            },
        }
    }

    fn calls(&self) -> Vec<String> {
        self.state().log.clone()
    }

    fn links(&self, file: &str) -> Vec<String> {
        self.state().disk[&file.to_uppercase()].clone()
    }
}

impl Automation for Dm {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        let obj = self.object(target)?;
        let mut state = self.state();
        state.log.push(format!("get {name}"));
        state.get(obj, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        let obj = self.object(target)?;
        let mut state = self.state();
        state.log.push(format!("call {name}"));
        state.call(obj, name, args)
    }

    fn put(&self, target: Target, name: &str, value: Value) -> Result<(), AutomationError> {
        assert!(matches!(target, Target::Root) && name == "DisplayAlerts", "{name}");
        let mut state = self.state();
        state.log.push(format!("put {name} {value:?}"));
        state.alerts = Some(value);
        Ok(())
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        match self.state().live.remove(&handle) {
            Some(_) => Ok(()),
            None => Err(AutomationError::StaleHandle { handle }),
        }
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }
}

/// A copy of an assembly whose bracket still links to the original's folder.
fn copied() -> Dm {
    Dm::with(&[
        (TOP, &[r"C:\Orig\Bracket.par", r"C:\Copy\Sub.asm"]),
        (r"C:\Copy\Sub.asm", &[r"C:\Copy\Bolt.par"]),
        (r"C:\Orig\Bracket.par", &[]),
        (r"C:\Copy\Bracket.par", &[]),
        (r"C:\Copy\Bolt.par", &[]),
    ])
}

fn disk() -> FakeFiles {
    FakeFiles::default()
        .file(TOP)
        .file(r"C:\Copy\Sub.asm")
        .file(r"C:\Orig\Bracket.par")
        .file(r"C:\Copy\Bolt.par")
}

fn request(depth: usize) -> LinksRequest {
    LinksRequest {
        file: TOP.to_owned(),
        depth,
        folder: Some(r"C:\Copy".to_owned()),
        max_files: 100,
        max_time: MAX_WALK_TIME,
    }
}

fn read(dm: &Dm, request: &LinksRequest) -> Result<LinkTree, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let mut reader = Reader::new(dm, &mut leftover, &mut item);
    let files = disk();
    let clock = || Duration::from_millis(7);
    links_of(&mut reader, &Job { request, files: &files, clock: &clock })
}

fn spec(changes: &[(&str, &str)], apply: bool) -> RepointSpec {
    RepointSpec {
        file: TOP.to_owned(),
        folder: r"C:\Copy".to_owned(),
        changes: changes
            .iter()
            .map(|(from, to)| ChangeRequest { from: (*from).to_owned(), to: (*to).to_owned() })
            .collect(),
        apply,
    }
}

fn repoint_on(dm: &Dm, spec: &RepointSpec) -> Result<RepointDone, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let mut reader = Reader::new(dm, &mut leftover, &mut item);
    repoint_with(&mut reader, spec)
}

/// Alerts off first, back on last, and nothing left live.
fn assert_clean(dm: &Dm) {
    let calls = dm.calls();
    assert_eq!(calls.first().map(String::as_str), Some("get DisplayAlerts"), "{calls:#?}");
    assert_eq!(calls.get(1).map(String::as_str), Some("put DisplayAlerts Bool(false)"));
    assert_eq!(calls.last().map(String::as_str), Some("put DisplayAlerts Bool(true)"));
    let state = dm.state();
    assert_eq!(state.alerts, Some(Value::Bool(true)));
    assert!(state.live.is_empty(), "{:?}", state.live);
}

#[test]
fn a_tree_is_read_and_everything_is_closed_and_given_back() {
    let dm = copied();
    let tree = read(&dm, &request(2)).unwrap();
    assert_eq!(tree.root_status, Some(0));
    assert_eq!(tree.root_links, Some(2));
    let names: Vec<&str> = tree.items.iter().filter_map(|i| i.full_name.as_deref()).collect();
    assert_eq!(names, [r"C:\Orig\Bracket.par", r"C:\Copy\Sub.asm", r"C:\Copy\Bolt.par"]);
    assert!(tree.items[0].outside);
    assert_eq!(tree.items[2].path, [2, 1]);
    assert_eq!(tree.stats.files, 4);
    assert_eq!(tree.stats.elapsed, Duration::from_millis(7));
    assert!(tree.stats.calls > 10);
    assert!(tree.notes.is_empty(), "{:?}", tree.notes);
    assert!(dm.calls().iter().any(|c| c == "call Close"));
    assert!(!dm.calls().iter().any(|c| c == "call Replace" || c == "call SaveAllLinks"));
    assert_clean(&dm);
}

#[test]
fn a_file_that_is_not_a_model_has_status_6_and_no_links() {
    let dm = Dm::with(&[]);
    dm.state().opaque.push(TOP.to_uppercase());
    let tree = read(&dm, &request(1)).unwrap();
    assert_eq!(tree.root_status, Some(6));
    assert_eq!(tree.root_links, Some(0));
    assert!(tree.items.is_empty());
    assert_clean(&dm);
}

#[test]
fn a_missing_file_fails_with_its_hresult_and_still_restores() {
    let dm = Dm::with(&[]);
    let err = read(&dm, &request(1)).unwrap_err();
    assert!(err.to_string().contains("0x80030002"), "{err}");
    assert_clean(&dm);
}

#[test]
fn alerts_that_cannot_be_read_are_turned_off_and_said() {
    let dm = copied();
    dm.state().alerts = None;
    let tree = read(&dm, &request(1)).unwrap();
    assert!(tree.notes.iter().any(|n| n.contains("left off")), "{:?}", tree.notes);
    assert_eq!(dm.state().alerts, Some(Value::Int(0)));
    assert!(dm.state().live.is_empty());
}

#[test]
fn a_dry_run_plans_and_writes_nothing() {
    let dm = copied();
    let done = repoint_on(&dm, &spec(&[("Bracket.par", r"C:\Copy\Bracket.par")], false)).unwrap();
    let RepointOutcome::DryRun { planned } = &done.outcome else { panic!("{done:?}") };
    assert_eq!(planned[0].old, r"C:\Orig\Bracket.par");
    assert_eq!(dm.links(TOP)[0], r"C:\Orig\Bracket.par");
    assert!(!dm.calls().iter().any(|c| c == "call Replace"));
    assert_clean(&dm);
}

#[test]
fn changes_are_written_re_read_and_reported() {
    let dm = copied();
    let done = repoint_on(&dm, &spec(&[("Bracket.par", r"C:\Copy\Bracket.par")], true)).unwrap();
    let RepointOutcome::Applied { done: made, failed: None, not_sent } = &done.outcome else {
        panic!("{done:?}")
    };
    assert!(not_sent.is_empty());
    assert_eq!(made[0].now.as_deref(), Some(r"C:\Copy\Bracket.par"));
    assert_eq!(dm.links(TOP), [r"C:\Copy\Bracket.par", r"C:\Copy\Sub.asm"]);
    let calls = dm.calls();
    let replace = calls.iter().position(|c| c == "call Replace").unwrap();
    assert_eq!(calls[replace.wrapping_add(1)], "call SaveAllLinks");
    assert!(calls[replace..].iter().filter(|c| *c == "call Open").count() >= 1, "re-read");
    assert_clean(&dm);
}

#[test]
fn changes_that_do_not_fit_are_refused_with_the_links() {
    let dm = copied();
    let done = repoint_on(&dm, &spec(&[("Nut.par", r"C:\Copy\Nut.par")], true)).unwrap();
    let RepointOutcome::Refused { reasons, links } = &done.outcome else { panic!("{done:?}") };
    assert_eq!(reasons.len(), 1);
    assert_eq!(links.len(), 2);
    assert!(!dm.calls().iter().any(|c| c == "call Replace"));
    assert_clean(&dm);
}

#[test]
fn a_change_that_does_not_take_stops_the_rest() {
    let dm = Dm::with(&[(TOP, &[r"C:\Orig\A.par", r"C:\Orig\B.par"]), (r"C:\Copy\A.par", &[])]);
    dm.state().replace_ignored = true;
    let changes = [("A.par", r"C:\Copy\A.par"), ("B.par", r"C:\Copy\B.par")];
    let done = repoint_on(&dm, &spec(&changes, true)).unwrap();
    let RepointOutcome::Applied { done: made, failed: Some((plan, why)), not_sent } = &done.outcome
    else {
        panic!("{done:?}")
    };
    assert!(made.is_empty());
    assert_eq!(plan.old, r"C:\Orig\A.par");
    assert!(why.contains(r"C:\Orig\A.par"), "what is there now is said: {why}");
    assert_eq!(not_sent.len(), 1);
    assert_eq!(dm.calls().iter().filter(|c| *c == "call Replace").count(), 1);
    assert_clean(&dm);
}
