// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_view`'s arguments, checks and text (offered only in `full` mode). Everything here runs
//! without Solid Edge: the server checks the arguments with [`prepare_view`], asks the backend
//! for the picture and returns [`view_text`] with the picture as base64 ([`png_base64`]).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::Deserialize;

use super::safe_text;
use crate::backend::modeling::{DocId, Needs, Registered};
use crate::backend::view::{NamedView, ViewImage, ViewSpec};

/// Bytes per kilobyte, for the size shown.
const BYTES_PER_KB: f64 = 1024.0;

/// A named view of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ViewArg {
    /// Isometric (the default).
    Iso,
    /// Dimetric.
    Dimetric,
    /// Trimetric.
    Trimetric,
    /// From the top.
    Top,
    /// From the front.
    Front,
    /// From the right.
    Right,
}

impl ViewArg {
    fn view(self) -> NamedView {
        match self {
            Self::Iso => NamedView::Iso,
            Self::Dimetric => NamedView::Dimetric,
            Self::Trimetric => NamedView::Trimetric,
            Self::Top => NamedView::Top,
            Self::Front => NamedView::Front,
            Self::Right => NamedView::Right,
        }
    }
}

/// Input of `se_view`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ViewArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// "iso" (default), "dimetric", "trimetric", "top", "front" or "right".
    pub view: Option<ViewArg>,
}

/// `se_view`'s checks: a document this session created, and the view.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_view(args: &ViewArgs, registered: &Registered) -> Result<ViewSpec, String> {
    let Some(document) = DocId::parse(&args.document) else {
        return Err(format!(
            "`document` is \"{}\"; give an id se_part_new returned, like doc-1.",
            safe_text(&args.document, 40)
        ));
    };
    if !registered.has_document(document) {
        let known: Vec<String> = registered.documents.iter().map(ToString::to_string).collect();
        let known = if known.is_empty() { "none".to_owned() } else { known.join(", ") };
        return Err(format!(
            "No document {document} was created in this session (known: {known}). se_view shows \
             only documents se_part_new created or se_open opened."
        ));
    }
    registered.check_kind(document, Needs::Model)?;
    let view = args.view.map_or(NamedView::Iso, ViewArg::view);
    Ok(ViewSpec { document, view })
}

/// The text block that goes with the picture.
#[must_use]
pub fn view_text(spec: &ViewSpec, image: &ViewImage) -> String {
    #[allow(clippy::cast_precision_loss)]
    let kb = image.png.len() as f64 / BYTES_PER_KB;
    format!(
        "{} from the {} view, fitted to the window: a {} x {} PNG picture of {kb:.0} KB \
         follows.\nOnly the window changed; the model did not.\n",
        spec.document,
        spec.view.name(),
        image.width,
        image.height
    )
}

/// The picture as standard base64, as an MCP image block carries it.
#[must_use]
pub fn png_base64(png: &[u8]) -> String {
    STANDARD.encode(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::view::PNG_SIGNATURE;

    fn reg() -> Registered {
        Registered { documents: vec![DocId(1), DocId(3)], ..Registered::default() }
    }

    fn args(document: &str, view: Option<ViewArg>) -> ViewArgs {
        ViewArgs { document: document.to_owned(), view }
    }

    #[test]
    fn the_view_defaults_to_iso_and_maps_each_name() {
        let spec = prepare_view(&args("doc-3", None), &reg()).unwrap();
        assert_eq!(spec, ViewSpec { document: DocId(3), view: NamedView::Iso });
        for (arg, name) in [
            (ViewArg::Iso, "iso"),
            (ViewArg::Dimetric, "dimetric"),
            (ViewArg::Trimetric, "trimetric"),
            (ViewArg::Top, "top"),
            (ViewArg::Front, "front"),
            (ViewArg::Right, "right"),
        ] {
            let spec = prepare_view(&args("doc-1", Some(arg)), &reg()).unwrap();
            assert_eq!(spec.view.name(), name);
        }
    }

    #[test]
    fn an_opened_draft_has_no_model_view() {
        let mut registered = reg();
        registered.opened.push((DocId(3), crate::backend::DocumentKind::Draft));
        assert_eq!(
            prepare_view(&args("doc-3", None), &registered).unwrap_err(),
            "doc-3 is an opened draft document; this tool works only on a part, sheet metal or \
             assembly document. Nothing was sent."
        );
        registered.opened.push((DocId(1), crate::backend::DocumentKind::SheetMetal));
        assert!(prepare_view(&args("doc-1", None), &registered).is_ok());
    }

    #[test]
    fn the_view_names_parse_from_lowercase_json() {
        let parsed: ViewArgs =
            serde_json::from_str(r#"{"document": "doc-1", "view": "trimetric"}"#).unwrap();
        assert_eq!(parsed.view, Some(ViewArg::Trimetric));
        let bad = serde_json::from_str::<ViewArgs>(r#"{"document": "doc-1", "view": "back"}"#);
        assert!(bad.is_err());
    }

    #[test]
    fn unknown_and_malformed_documents_are_refused() {
        let e = prepare_view(&args("doc-2", None), &reg()).unwrap_err();
        assert!(e.contains("No document doc-2") && e.contains("known: doc-1, doc-3"), "{e}");
        let e = prepare_view(&args("Part1.par", None), &reg()).unwrap_err();
        assert!(e.contains("give an id se_part_new returned"), "{e}");
        let e = prepare_view(&args("doc-1", None), &Registered::default()).unwrap_err();
        assert!(e.contains("known: none"), "{e}");
    }

    #[test]
    fn the_text_names_document_view_and_size() {
        let spec = ViewSpec { document: DocId(1), view: NamedView::Right };
        let image = ViewImage { png: vec![0; 92_160], width: 1280, height: 960 };
        assert_eq!(
            view_text(&spec, &image),
            "doc-1 from the right view, fitted to the window: a 1280 x 960 PNG picture of 90 KB \
             follows.\nOnly the window changed; the model did not.\n"
        );
    }

    #[test]
    fn the_picture_is_standard_base64() {
        assert_eq!(png_base64(&PNG_SIGNATURE), "iVBORw0KGgo=");
        assert_eq!(png_base64(&[]), "");
    }
}
