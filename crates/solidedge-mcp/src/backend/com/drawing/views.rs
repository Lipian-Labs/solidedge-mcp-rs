// SPDX-License-Identifier: MIT OR Apache-2.0
//! The four views: added at a trial scale, measured by their frames, scaled and moved where
//! [`plan`] puts them, then the model's dimensions retrieved into the three flat views.
//!
//! The top and right views are folds of the front view, so they follow its scale; the
//! isometric view is a part view of its own (a diagonal fold dragged the front view sideways,
//! measured) and gets its own scale. Each view is moved by `SetOrigin` after its scale is set,
//! the front view first.

use se_com::automation::{Handle, Target, Value};

use super::obj;
use crate::backend::BackendError;
use crate::backend::com::properties::count;
use crate::backend::com::{Act, Automation, Object, Reader};
use crate::backend::drawing::{
    Crops, DimensionsDone, DrawingSpec, Extents, Placement, Request, Room, ViewBox, ViewDone,
    ViewKind, plan,
};

/// The scale the views are added and measured at.
const TRIAL_SCALE: f64 = 1.0;
/// Where the front view is added before it is moved, and how far its folds go.
const TRIAL_ORIGIN: (f64, f64) = (0.1, 0.1);
/// See [`TRIAL_ORIGIN`].
const TRIAL_STEP: f64 = 0.1;
/// `ViewOrientationConstants`: front and isometric (top, front, right).
const FRONT_VIEW: i64 = 4;
/// See [`FRONT_VIEW`].
const ISO_VIEW: i64 = 9;
/// `FoldTypeConstants`: up (a top view) and right (a right view).
const FOLD_UP: i64 = 1;
/// See [`FOLD_UP`].
const FOLD_RIGHT: i64 = 3;
/// The view type `AddPartView` gets (a plain view).
const VIEW_TYPE: i64 = 0;

/// What the views need to know.
pub(super) struct Job<'a> {
    /// The part's name for the model link.
    pub(super) model: &'a str,
    /// The request.
    pub(super) spec: &'a DrawingSpec,
    /// The sheet.
    pub(super) room: Room,
}

/// The views as placed.
pub(super) struct Placed {
    pub(super) placement: Placement,
    pub(super) views: Vec<ViewDone>,
    pub(super) dimensions: Option<DimensionsDone>,
}

/// The four view objects.
#[derive(Debug, Clone, Copy)]
struct Four {
    front: Handle,
    top: Handle,
    right: Handle,
    iso: Handle,
}

impl Four {
    fn all(self) -> [(ViewKind, Handle); 4] {
        [
            (ViewKind::Front, self.front),
            (ViewKind::Top, self.top),
            (ViewKind::Right, self.right),
            (ViewKind::Iso, self.iso),
        ]
    }
}

/// Link the part, add the four views, measure them and put them in place.
pub(super) fn place<A: Automation>(
    reader: &mut Reader<'_, A>,
    (draft, sheet): (Handle, Handle),
    job: &Job<'_>,
) -> Result<Placed, BackendError> {
    let what = "DraftDocument.ModelLinks";
    let links = obj(reader.act(Act::Get, draft.into(), "ModelLinks", &[], what)?, what)?;
    let name = [Value::Str(job.model.to_owned())];
    let link = reader.act(Act::Call, links.into(), "Add", &name, "ModelLinks.Add");
    reader.release(links);
    let link = obj(link?, "ModelLinks.Add")?;
    let what = "Sheet.DrawingViews";
    let views = obj(reader.act(Act::Get, sheet.into(), "DrawingViews", &[], what)?, what)?;
    let four = add_views(reader, views, link);
    reader.release(views);
    reader.release(link);
    let four = four?;
    let placed = arrange(reader, sheet, (four, job));
    for (_, view) in four.all() {
        reader.release(view);
    }
    placed
}

/// The front view, its two folds and the isometric view, at the trial scale.
fn add_views<A: Automation>(
    reader: &mut Reader<'_, A>,
    views: Handle,
    link: Handle,
) -> Result<Four, BackendError> {
    let (x, y) = TRIAL_ORIGIN;
    let part_view = |orientation: i64, (x, y): (f64, f64)| {
        [
            Value::Object(link),
            Value::Int(orientation),
            Value::Float(TRIAL_SCALE),
            Value::Float(x),
            Value::Float(y),
            Value::Int(VIEW_TYPE),
        ]
    };
    let what = "DrawingViews.AddPartView";
    let target = Target::from(views);
    let front = part_view(FRONT_VIEW, (x, y));
    let front = obj(reader.act(Act::Call, target, "AddPartView", &front, what)?, what)?;
    let fold = |direction: i64, (x, y): (f64, f64)| {
        [Value::Object(front), Value::Int(direction), Value::Float(x), Value::Float(y)]
    };
    let folded = "DrawingViews.AddByFold";
    let up = fold(FOLD_UP, (x, y + TRIAL_STEP));
    let top = obj(reader.act(Act::Call, target, "AddByFold", &up, folded)?, folded)?;
    let side = fold(FOLD_RIGHT, (x + TRIAL_STEP, y));
    let right = obj(reader.act(Act::Call, target, "AddByFold", &side, folded)?, folded)?;
    let iso = part_view(ISO_VIEW, (x + TRIAL_STEP, y + TRIAL_STEP));
    let iso = obj(reader.act(Act::Call, target, "AddPartView", &iso, what)?, what)?;
    Ok(Four { front, top, right, iso })
}

/// Measure, plan, scale, move, and retrieve the dimensions.
fn arrange<A: Automation>(
    reader: &mut Reader<'_, A>,
    sheet: Handle,
    (four, job): (Four, &Job<'_>),
) -> Result<Placed, BackendError> {
    let mut boxes = [ViewBox::default(); 4];
    for (slot, (_, view)) in boxes.iter_mut().zip(four.all()) {
        *slot = ViewBox::from_crops(crops(reader, view)?, TRIAL_SCALE);
    }
    let [front, top, right, iso] = boxes;
    let extents = Extents { front, top, right, iso };
    let spec = job.spec;
    let request =
        Request { scales: spec.sheet.scales(), scale: spec.scale, dimensions: spec.dimensions };
    let placement = plan(&job.room, &extents, &request);
    let views = move_views(reader, four, (&placement, &extents))?;
    let dimensions = if spec.dimensions { Some(retrieve(reader, sheet, four)?) } else { None };
    Ok(Placed { placement, views, dimensions })
}

/// A view's four crop distances.
fn crops<A: Automation>(reader: &mut Reader<'_, A>, view: Handle) -> Result<Crops, BackendError> {
    let target = Target::from(view);
    let mut read = |member: &str| number(reader, target, member);
    Ok(Crops {
        left: read("CropLeft")?,
        right: read("CropRight")?,
        top: read("CropTop")?,
        bottom: read("CropBottom")?,
    })
}

/// A finite number a view must answer.
fn number<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
    member: &str,
) -> Result<f64, BackendError> {
    let what = format!("DrawingView.{member}");
    let answer = reader.float(target, member, &what)?.filter(|n| n.is_finite());
    answer.ok_or_else(|| BackendError::Unsupported {
        what: format!("{what} (it was not answered as a number)"),
    })
}

/// Set the front and isometric scales, then move every view, the front view first.
fn move_views<A: Automation>(
    reader: &mut Reader<'_, A>,
    four: Four,
    (placement, extents): (&Placement, &Extents),
) -> Result<Vec<ViewDone>, BackendError> {
    let what = "DrawingView.ScaleFactor (put)";
    for (view, scale) in [(four.front, placement.scale), (four.iso, placement.iso_scale)] {
        reader.act(Act::Put, view.into(), "ScaleFactor", &[Value::Float(scale)], what)?;
    }
    let mut done = Vec::with_capacity(4);
    for (kind, view) in four.all() {
        let ((x, y), scale, geometry) = match kind {
            ViewKind::Front => (placement.front, placement.scale, extents.front),
            ViewKind::Top => (placement.top, placement.scale, extents.top),
            ViewKind::Right => (placement.right, placement.scale, extents.right),
            ViewKind::Iso => (placement.iso, placement.iso_scale, extents.iso),
        };
        let at = [Value::Float(x), Value::Float(y)];
        reader.act(Act::Call, view.into(), "SetOrigin", &at, "DrawingView.SetOrigin")?;
        let has_geometry = geometry.has_geometry();
        done.push(ViewDone { kind, x, y, scale, has_geometry });
    }
    Ok(done)
}

/// Retrieve the model's dimensions into the front, top and right views; how many the sheet
/// gained, and the views Solid Edge refused.
fn retrieve<A: Automation>(
    reader: &mut Reader<'_, A>,
    sheet: Handle,
    four: Four,
) -> Result<DimensionsDone, BackendError> {
    let dimensions = match reader.object(sheet.into(), "Dimensions", "Sheet.Dimensions")? {
        Object::Some(handle) => Some(handle),
        Object::Nothing | Object::Unknown => None,
    };
    let before = tally(reader, dimensions)?;
    let mut refused = Vec::new();
    for (kind, view) in four.all().into_iter().filter(|(k, _)| *k != ViewKind::Iso) {
        let what = "DrawingView.RetrieveDimensions";
        match reader.act(Act::Call, view.into(), "RetrieveDimensions", &[], what) {
            Ok(Value::Object(answer)) => reader.release(answer),
            Ok(_) => {}
            Err(BackendError::Failed { cause }) => refused.push((kind, cause)),
            Err(e) => return Err(e),
        }
    }
    let after = tally(reader, dimensions)?;
    if let Some(d) = dimensions {
        reader.release(d);
    }
    let added = before.zip(after).map(|(b, a)| a.saturating_sub(b));
    Ok(DimensionsDone { added, refused })
}

/// How many dimensions the sheet holds, `None` when not answered.
fn tally<A: Automation>(
    reader: &mut Reader<'_, A>,
    dimensions: Option<Handle>,
) -> Result<Option<usize>, BackendError> {
    match dimensions {
        Some(d) => count(reader, d, "Dimensions.Count"),
        None => Ok(None),
    }
}
