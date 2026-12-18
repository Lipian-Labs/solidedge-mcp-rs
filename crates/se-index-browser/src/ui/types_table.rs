// SPDX-License-Identifier: MIT OR Apache-2.0
//! The table of types on the left: name, kind and library.

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use se_index::db::TypeEntry;

use crate::catalog::type_kind_label;

const NAME_WIDTH: f32 = 250.0;
const KIND_WIDTH: f32 = 110.0;
const LIBRARY_WIDTH: f32 = 170.0;

/// The rows of the type table: what [`se_index::db::Index::browse_types`] answered with.
#[derive(Default)]
pub struct TypesTable {
    /// The types listed, in the order shown.
    pub rows: Vec<TypeEntry>,
}

impl TypesTable {
    fn text(&self, row: usize, col: usize) -> Option<SharedString> {
        let entry = self.rows.get(row)?;
        Some(match col {
            0 => entry.name.clone().into(),
            1 => type_kind_label(entry.kind).into(),
            _ => entry.library.clone().into(),
        })
    }
}

impl TableDelegate for TypesTable {
    fn columns_count(&self, _: &App) -> usize {
        3
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col: usize, _: &App) -> Column {
        match col {
            0 => Column::new("type", "Type").width(px(NAME_WIDTH)),
            1 => Column::new("kind", "Kind").width(px(KIND_WIDTH)),
            _ => Column::new("library", "Library").width(px(LIBRARY_WIDTH)),
        }
    }

    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        self.text(row, col)
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div().truncate().children(self.text(row, col))
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        h_flex()
            .size_full()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child("No type, member or value has this text in its name.")
    }
}
