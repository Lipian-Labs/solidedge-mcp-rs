// SPDX-License-Identifier: MIT OR Apache-2.0
//! The two planes of a hole between two reference planes (issue 108): fetched once for every
//! hole of the call, through `from_to` as for a from/to extrusion, before anything changes.
//! `Holes.AddFromTo`, or `Holes.AddFromToEx` for a modelled thread, takes them (see `hole`);
//! the site releases a base plane fetched here.

use super::Site;
use crate::backend::BackendError;
use crate::backend::com::modeling::Registry;
use crate::backend::com::modeling::from_to::planes;
use crate::backend::com::{Automation, Reader};
use crate::backend::modeling::hole::HoleExtent;

/// `site` with the two planes of a from/to hole; the site of any other hole as it is. A plane
/// that is not known, or belongs to another document, releases the site and is the error:
/// nothing has changed yet.
pub(super) fn with_planes<'a, A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    site: Site<'a>,
) -> Result<Site<'a>, BackendError> {
    let HoleExtent::FromTo { from, to } = site.spec.shape.extent else {
        return Ok(site);
    };
    match planes(reader, registry, (site.spec.document, from, to)) {
        Ok(fetched) => Ok(Site { between: Some(fetched), ..site }),
        Err(e) => {
            site.release(reader);
            Err(e)
        }
    }
}
