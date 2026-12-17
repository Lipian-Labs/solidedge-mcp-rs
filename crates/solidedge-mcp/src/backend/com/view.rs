// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window of a document the modeling tools created: after each change it shows the whole
//! model in the isometric view.
//!
//! Members used, checked in the API index: `Document.Windows` (property), `Windows.Item(index)`
//! (method, 1-based), `Window.View` (read-only property), `View.ApplyNamedView(name)` and
//! `View.Fit()` (methods). They change what the window shows, never the model.

use se_com::automation::{Handle, Value};

use super::properties::item;
use super::{Act, Automation, BackendError, Object, Reader};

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
