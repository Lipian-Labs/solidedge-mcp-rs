// SPDX-License-Identifier: MIT OR Apache-2.0
//! The table of the chosen type's members: name, kind, access, return type and signature. The
//! signature is last because it is the long one: the columns before it stay in view.

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};

use crate::catalog::MemberRow;

const NAME_WIDTH: f32 = 220.0;
const KIND_WIDTH: f32 = 85.0;
const ACCESS_WIDTH: f32 = 100.0;
const SIGNATURE_WIDTH: f32 = 900.0;
const RETURNS_WIDTH: f32 = 200.0;

/// The rows of the member table.
#[derive(Default)]
pub struct MembersTable {
    /// The members listed, in the order shown.
    pub rows: Vec<MemberRow>,
}

impl MembersTable {
    fn text(&self, row: usize, col: usize) -> Option<SharedString> {
        let member = self.rows.get(row)?;
        Some(match col {
            0 => member.name.clone().into(),
            1 => member.kind.into(),
            2 => member.access.into(),
            3 => member.returns.clone().into(),
            _ => member.signature.clone().into(),
        })
    }
}

impl TableDelegate for MembersTable {
    fn columns_count(&self, _: &App) -> usize {
        5
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col: usize, _: &App) -> Column {
        match col {
            0 => Column::new("name", "Name").width(px(NAME_WIDTH)),
            1 => Column::new("kind", "Kind").width(px(KIND_WIDTH)),
            2 => Column::new("access", "Access").width(px(ACCESS_WIDTH)),
            3 => Column::new("returns", "Returns").width(px(RETURNS_WIDTH)),
            _ => Column::new("signature", "Signature").width(px(SIGNATURE_WIDTH)),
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
            .child("No members to show.")
    }
}
