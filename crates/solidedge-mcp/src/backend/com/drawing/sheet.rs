// SPDX-License-Identifier: MIT OR Apache-2.0
//! The new draft's sheet: its size (`SheetSetup.SheetSizeOption`, read back) and its border
//! and title block, a background sheet chosen by name. The size alone does not change the
//! background (measured), so it is set too; when no background sheet's name holds the text
//! for the size, or Solid Edge refuses it, the template's stays and the text says so.

use se_com::automation::{Handle, Value};

use super::obj;
use crate::backend::BackendError;
use crate::backend::com::properties::{count, item};
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::drawing::{Background, SheetSize};

/// The most sheets searched for the background.
const MAX_SHEETS: usize = 64;

/// Set the sheet's size and background; the size read back, when answered.
pub(super) fn set_up<A: Automation>(
    reader: &mut Reader<'_, A>,
    (draft, sheet): (Handle, Handle),
    size: SheetSize,
) -> Result<(Option<(f64, f64)>, Background), BackendError> {
    let what = "Sheet.SheetSetup";
    let setup = obj(reader.act(Act::Get, sheet.into(), "SheetSetup", &[], what)?, what)?;
    let option = [Value::Int(size.option())];
    let what = "SheetSetup.SheetSizeOption (put)";
    reader.act(Act::Put, setup.into(), "SheetSizeOption", &option, what)?;
    let width = reader.float(setup.into(), "SheetWidth", "SheetSetup.SheetWidth")?;
    let height = reader.float(setup.into(), "SheetHeight", "SheetSetup.SheetHeight")?;
    reader.release(setup);
    let background = background(reader, (draft, sheet), size)?;
    let size = width.zip(height).filter(|(w, h)| w.is_finite() && h.is_finite());
    Ok((size, background))
}

/// Put the background sheet for `size` on `sheet`, when there is one.
fn background<A: Automation>(
    reader: &mut Reader<'_, A>,
    (draft, sheet): (Handle, Handle),
    size: SheetSize,
) -> Result<Background, BackendError> {
    let wanted = size.background();
    let Some((found, name)) = find(reader, draft, &wanted)? else {
        return Ok(Background::Missing(wanted));
    };
    let args = [Value::Object(found)];
    let put = reader.act(Act::Put, sheet.into(), "Background", &args, "Sheet.Background (put)");
    reader.release(found);
    match put {
        Ok(_) => Ok(Background::Set(name)),
        Err(BackendError::Failed { cause }) => Ok(Background::Refused { name, cause }),
        Err(e) => Err(e),
    }
}

/// The first sheet of the draft whose name holds `wanted`, with its name.
fn find<A: Automation>(
    reader: &mut Reader<'_, A>,
    draft: Handle,
    wanted: &str,
) -> Result<Option<(Handle, String)>, BackendError> {
    let what = "DraftDocument.Sheets";
    let sheets = obj(reader.act(Act::Get, draft.into(), "Sheets", &[], what)?, what)?;
    let total = count(reader, sheets, "Sheets.Count")?.unwrap_or(0).min(MAX_SHEETS);
    let mut found = None;
    for position in 0..total {
        let Some(candidate) = item(reader, sheets, position, "Sheets.Item")? else { continue };
        match reader.string(candidate.into(), "Name", "Sheet.Name")? {
            Some(name) if name.contains(wanted) => {
                found = Some((candidate, name));
                break;
            }
            _ => reader.release(candidate),
        }
    }
    reader.release(sheets);
    Ok(found)
}
