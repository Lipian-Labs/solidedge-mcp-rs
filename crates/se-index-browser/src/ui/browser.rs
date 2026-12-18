// SPDX-License-Identifier: MIT OR Apache-2.0
//! The browser view: it owns the open index, asks it for rows as the search text and the
//! selection change, and lays out the search box, the two tables and the detail panel.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Subscription, Window, div, px};
use se_index::db::{Index, TypeEntry, TypeKind};

use super::detail::member_detail;
use super::members_table::MembersTable;
use super::types_table::TypesTable;
use crate::catalog::{self, MemberRow, type_kind_label};

const SEARCH_WIDTH: f32 = 420.0;
const TYPES_WIDTH: f32 = 560.0;

/// The window's content while an index is open.
pub struct Browser {
    index: Index,
    search: Entity<InputState>,
    types: Entity<TableState<TypesTable>>,
    members: Entity<TableState<MembersTable>>,
    /// The type whose members are listed.
    shown: Option<TypeEntry>,
    /// The member whose parameters are listed.
    member: Option<MemberRow>,
    /// The last failure reading the index, shown in place of the counts.
    problem: Option<SharedString>,
    _subscriptions: [Subscription; 3],
}

impl Browser {
    /// The view over `index`, listing every type, with the search box focused.
    pub fn new(index: Index, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder("Search types, members and values"));
        let types = cx.new(|cx| TableState::new(TypesTable::default(), window, cx));
        let members = cx.new(|cx| TableState::new(MembersTable::default(), window, cx));
        let search_events = cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.list_types(cx);
            }
        });
        let type_events = cx.subscribe(&types, |this: &mut Self, _, event: &TableEvent, cx| {
            if let TableEvent::SelectRow(row) = event {
                this.show_type(Some(*row), cx);
            }
        });
        let member_events =
            cx.subscribe(&members, |this: &mut Self, _, event: &TableEvent, cx| match event {
                TableEvent::SelectRow(row) => this.show_member(Some(*row), cx),
                TableEvent::ClearSelection => this.show_member(None, cx),
                _ => {}
            });
        search.update(cx, |input, cx| input.focus(window, cx));
        let mut this = Self {
            index,
            search,
            types,
            members,
            shown: None,
            member: None,
            problem: None,
            _subscriptions: [search_events, type_events, member_events],
        };
        this.list_types(cx);
        this
    }

    fn search_text(&self, cx: &App) -> String {
        self.search.read(cx).value().to_string()
    }

    /// Fill the type table for the search text and choose its first row, which lists that
    /// type's members through the table's selection event.
    fn list_types(&mut self, cx: &mut Context<Self>) {
        let rows = match self.index.browse_types(&self.search_text(cx)) {
            Ok(rows) => {
                self.problem = None;
                rows
            }
            Err(error) => {
                self.problem = Some(error.to_string().into());
                Vec::new()
            }
        };
        let is_empty = rows.is_empty();
        self.types.update(cx, |table, cx| {
            table.delegate_mut().rows = rows;
            if is_empty {
                table.clear_selection(cx);
            } else {
                table.set_selected_row(0, cx);
                table.scroll_to_row(0, cx);
            }
            cx.notify();
        });
        if is_empty {
            self.show_type(None, cx);
        }
        cx.notify();
    }

    /// List the members of the type in `row` of the type table, or none.
    fn show_type(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        let entry = row.and_then(|row| self.types.read(cx).delegate().rows.get(row).cloned());
        let rows = match &entry {
            Some(entry) => match catalog::member_rows(&self.index, entry, &self.search_text(cx)) {
                Ok(rows) => rows,
                Err(error) => {
                    self.problem = Some(error.to_string().into());
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        self.shown = entry;
        self.member = None;
        self.members.update(cx, |table, cx| {
            let has_rows = !rows.is_empty();
            table.delegate_mut().rows = rows;
            table.clear_selection(cx);
            if has_rows {
                table.scroll_to_row(0, cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Show the parameters of the member in `row` of the member table, or none.
    fn show_member(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        self.member = row.and_then(|row| self.members.read(cx).delegate().rows.get(row).cloned());
        cx.notify();
    }

    /// The line above the member table: the type shown and how many rows it has.
    fn heading(&self, cx: &App) -> SharedString {
        let Some(entry) = &self.shown else {
            return "No type chosen".into();
        };
        let count = self.members.read(cx).delegate().rows.len();
        let noun = match (entry.kind == TypeKind::Enum, count == 1) {
            (true, true) => "value",
            (true, false) => "values",
            (false, true) => "member",
            (false, false) => "members",
        };
        let matching = if entry.name_matched { "" } else { " matching" };
        format!(
            "{}.{}  ·  {}  ·  {count}{matching} {noun}",
            entry.library,
            entry.name,
            type_kind_label(entry.kind)
        )
        .into()
    }

    /// The line beside the search box: how many types are listed, or what went wrong.
    fn status(&self, cx: &App) -> SharedString {
        if let Some(problem) = &self.problem {
            return problem.clone();
        }
        let count = self.types.read(cx).delegate().rows.len();
        format!("{count} types  ·  {}", self.index.path().display()).into()
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let status_color =
            if self.problem.is_some() { theme.danger } else { theme.muted_foreground };
        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(SEARCH_WIDTH))
                            .flex_shrink_0()
                            .child(Input::new(&self.search).cleanable(true).aria_label("Search")),
                    )
                    .child(
                        div().truncate().text_sm().text_color(status_color).child(self.status(cx)),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .w(px(TYPES_WIDTH))
                            .h_full()
                            .flex_shrink_0()
                            .child(DataTable::new(&self.types).stripe(true)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_2()
                            .child(div().truncate().child(self.heading(cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .child(DataTable::new(&self.members).stripe(true)),
                            )
                            .child(member_detail(self.member.as_ref(), cx)),
                    ),
            )
    }
}
