// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window of a document the modeling tools created: after each change it shows the whole
//! model in the isometric view, and `se_view` shows it from a named view and saves a picture.
//!
//! Members used, checked in the API index: `Document.Windows` (property), `Windows.Item(index)`
//! (method, 1-based), `Window.View` (read-only property), `View.ApplyNamedView(name)`,
//! `View.Fit()` and `View.SaveAsImage(path, width, height)` (methods). They change what the
//! window shows, never the model. `SaveAsImage` writes a PNG file when the path ends in `.png`
//! (measured on Solid Edge 2026); the file is a [`TempImage`], deleted before the call returns.

use std::path::PathBuf;

use se_com::automation::{Handle, Value};

use super::modeling::Registry;
use super::properties::item;
use super::{Act, Automation, BackendError, Object, Reader};
use crate::backend::modeling::Needs;
use crate::backend::view::{
    IMAGE_HEIGHT, IMAGE_WIDTH, MAX_IMAGE_BYTES, NamedView, TempImage, ViewImage, ViewSpec,
    picture_folder,
};

/// The isometric view's name in `NamedViews`.
const ISO_VIEW: &str = "iso";

/// Show the whole model of `doc` in the isometric view. Whether it could: a view Solid Edge
/// refuses to set does not undo or fail the change it follows.
pub(super) fn frame<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<bool, BackendError> {
    let Some(view) = view_of(reader, doc)? else {
        return Ok(false);
    };
    let name = [Value::Str(ISO_VIEW.to_owned())];
    let mut framed = true;
    for (member, args, what) in
        [("ApplyNamedView", name.as_slice(), "View.ApplyNamedView"), ("Fit", &[], "View.Fit")]
    {
        match reader.act(Act::Call, view.into(), member, args, what) {
            Ok(_) => {}
            Err(BackendError::Failed { .. }) => framed = false,
            Err(e) => return Err(e),
        }
    }
    reader.release(view);
    Ok(framed)
}

/// Show the registered document of `spec` from its named view, fit it, and save the window as
/// a PNG picture. Unlike [`frame`], a view or fit Solid Edge refuses fails the call.
pub(super) fn show<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    spec: &ViewSpec,
) -> Result<ViewImage, BackendError> {
    let doc = registry.doc(spec.document, Needs::Model)?;
    let Some(view) = view_of(reader, doc)? else {
        return Err(BackendError::Unsupported {
            what: format!("a window showing {} (it has none that answers)", spec.document),
        });
    };
    let image = picture(reader, view, spec.view, picture_folder());
    reader.release(view);
    image
}

/// Apply `named` to `view`, fit it and save it through a new file in `folder`.
fn picture<A: Automation>(
    reader: &mut Reader<'_, A>,
    view: Handle,
    named: NamedView,
    folder: PathBuf,
) -> Result<ViewImage, BackendError> {
    let name = [Value::Str(named.name().to_owned())];
    reader.act(Act::Call, view.into(), "ApplyNamedView", &name, "View.ApplyNamedView")?;
    reader.act(Act::Call, view.into(), "Fit", &[], "View.Fit")?;
    // Dropped on every path below, deleting the file and its folder.
    let file = TempImage::in_folder(folder)?;
    let Some(path) = file.path().to_str().map(str::to_owned) else {
        return Err(BackendError::Failed {
            cause: "the temporary folder's path is not valid Unicode".to_owned(),
        });
    };
    let args = [
        Value::Str(path.clone()),
        Value::Int(i64::from(IMAGE_WIDTH)),
        Value::Int(i64::from(IMAGE_HEIGHT)),
    ];
    reader
        .act(Act::Call, view.into(), "SaveAsImage", &args, "View.SaveAsImage")
        .map_err(|e| hide(e, &path))?;
    let png = file.read_png(MAX_IMAGE_BYTES)?;
    Ok(ViewImage { png, width: IMAGE_WIDTH, height: IMAGE_HEIGHT })
}

/// `error` with every mention of the temporary `path` (Solid Edge may quote it) replaced.
pub(super) fn hide(error: BackendError, path: &str) -> BackendError {
    let clean = |text: String| text.replace(path, "(a temporary file)");
    match error {
        BackendError::NotRunning { detail } => BackendError::NotRunning { detail: clean(detail) },
        BackendError::Busy { detail } => BackendError::Busy { detail: clean(detail) },
        BackendError::Timeout { what, waited } => {
            BackendError::Timeout { what: clean(what), waited }
        }
        BackendError::Disconnected { detail } => {
            BackendError::Disconnected { detail: clean(detail) }
        }
        BackendError::NotFound { what } => BackendError::NotFound { what: clean(what) },
        BackendError::Unsupported { what } => BackendError::Unsupported { what: clean(what) },
        BackendError::Failed { cause } => BackendError::Failed { cause: clean(cause) },
    }
}

/// The view of the document's first window, when it has one.
fn view_of<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<Option<Handle>, BackendError> {
    let Object::Some(windows) = reader.object(doc.into(), "Windows", "Document.Windows")? else {
        return Ok(None);
    };
    let window = item(reader, windows, 0, "Windows.Item")?;
    reader.release(windows);
    let Some(window) = window else { return Ok(None) };
    let view = reader.object(window.into(), "View", "Window.View")?;
    reader.release(window);
    Ok(match view {
        Object::Some(view) => Some(view),
        Object::Nothing | Object::Unknown => None,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use se_com::automation::{Access, AutomationError, Target};

    use super::*;
    use crate::backend::DialogInfo;
    use crate::backend::view::PNG_SIGNATURE;
    use crate::scratch::Scratch;

    /// A window's view that logs its calls and, on `SaveAsImage`, writes `writes` to the path.
    #[derive(Default)]
    struct FakeView {
        log: Mutex<Vec<String>>,
        writes: Option<Vec<u8>>,
        /// The member that raises an exception quoting its first argument.
        refuses: Option<&'static str>,
        saved_to: Mutex<Option<PathBuf>>,
    }

    impl Automation for FakeView {
        fn get(&self, _: Target, name: &str, _: &[Value]) -> Result<Value, AutomationError> {
            Err(AutomationError::MemberNotFound {
                member: name.to_owned(),
                access: Access::Get,
                hresult: 0x8002_0003_u32 as i32,
            })
        }

        fn call(&self, _: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
            let text = match args.first() {
                Some(Value::Str(s)) => format!("{name} {s}"),
                _ => name.to_owned(),
            };
            self.log.lock().unwrap().push(text);
            if self.refuses == Some(name) {
                let quoted = match args.first() {
                    Some(Value::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                return Err(AutomationError::Exception {
                    member: name.to_owned(),
                    source: None,
                    description: Some(format!("cannot use {quoted}")),
                    code: 0,
                    scode: 0x8002_0009_u32 as i32,
                });
            }
            if name == "SaveAsImage" {
                let [Value::Str(path), Value::Int(1280), Value::Int(960)] = args else {
                    panic!("unexpected arguments {args:?}")
                };
                *self.saved_to.lock().unwrap() = Some(PathBuf::from(path));
                if let Some(bytes) = &self.writes {
                    std::fs::write(path, bytes).unwrap();
                }
            }
            Ok(Value::Empty)
        }

        fn release(&self, _: Handle) -> Result<(), AutomationError> {
            Ok(())
        }

        fn dialog(&self) -> DialogInfo {
            DialogInfo::None
        }
    }

    /// A fresh folder of one test (not created yet), inside a scratch folder whose guard
    /// removes whatever a failed test leaves.
    fn folder(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(&format!("com-view-test-{name}"));
        let dir = scratch.path().join("pictures");
        (scratch, dir)
    }

    fn run(fake: &FakeView, named: NamedView, dir: &Path) -> Result<ViewImage, BackendError> {
        let mut leftover = Vec::new();
        let mut item = None;
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        let view: Handle = "obj-1-1-1-1".parse().unwrap();
        picture(&mut reader, view, named, dir.to_path_buf())
    }

    fn png() -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(b"rest of an invented picture");
        bytes
    }

    #[test]
    fn the_view_is_set_fitted_saved_read_back_and_the_file_deleted() {
        let (_scratch, dir) = folder("ok");
        let fake = FakeView { writes: Some(png()), ..FakeView::default() };
        let image = run(&fake, NamedView::Trimetric, &dir).unwrap();
        assert_eq!(image, ViewImage { png: png(), width: 1280, height: 960 });
        let log = fake.log.lock().unwrap().clone();
        assert_eq!(log.len(), 3, "{log:?}");
        assert_eq!(log[0], "ApplyNamedView trimetric");
        assert_eq!(log[1], "Fit");
        assert!(log[2].starts_with("SaveAsImage "), "{log:?}");
        let saved = fake.saved_to.lock().unwrap().clone().unwrap();
        assert_eq!(saved.parent(), Some(dir.as_path()));
        assert_eq!(saved.extension().and_then(|e| e.to_str()), Some("png"));
        assert!(!saved.exists());
        assert!(!dir.exists());
    }

    #[test]
    fn a_refused_view_fails_before_anything_is_saved() {
        let (_scratch, dir) = folder("refused-view");
        let fake = FakeView { refuses: Some("ApplyNamedView"), ..FakeView::default() };
        let e = run(&fake, NamedView::Top, &dir).unwrap_err().to_string();
        assert!(e.contains("View.ApplyNamedView failed"), "{e}");
        assert_eq!(fake.log.lock().unwrap().len(), 1);
        assert!(!dir.exists());
    }

    #[test]
    fn a_refused_save_hides_the_path_and_deletes_the_folder() {
        let (_scratch, dir) = folder("refused-save");
        let fake = FakeView { refuses: Some("SaveAsImage"), ..FakeView::default() };
        let e = run(&fake, NamedView::Iso, &dir).unwrap_err().to_string();
        assert!(e.contains("View.SaveAsImage failed"), "{e}");
        assert!(e.contains("cannot use (a temporary file)"), "{e}");
        assert!(!e.contains("solidedge-mcp-com-view-test"), "{e}");
        assert!(!dir.exists());
    }

    #[test]
    fn a_save_that_writes_nothing_or_no_png_fails_and_deletes_the_folder() {
        for (writes, expected) in
            [(None, "saved no picture file"), (Some(b"GIF89a".to_vec()), "not a PNG file")]
        {
            let (_scratch, dir) = folder("bad-file");
            let fake = FakeView { writes, ..FakeView::default() };
            let e = run(&fake, NamedView::Front, &dir).unwrap_err().to_string();
            assert!(e.contains(expected), "{e}");
            assert!(!e.contains("solidedge-mcp-com-view-test"), "{e}");
            assert!(!dir.exists());
        }
    }
}
