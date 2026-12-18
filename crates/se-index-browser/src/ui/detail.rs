// SPDX-License-Identifier: MIT OR Apache-2.0
//! The panel under the member table: the chosen member's whole signature, where it is declared
//! and its parameters, one per line.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, SharedString, Stateful, div, px};

use crate::catalog::{MemberRow, ParamRow};

const PANEL_HEIGHT: f32 = 190.0;
const PARAM_NAME_WIDTH: f32 = 220.0;
const PARAM_TYPE_WIDTH: f32 = 300.0;
const PARAM_DIRECTION_WIDTH: f32 = 70.0;
const PARAM_OPTIONAL_WIDTH: f32 = 80.0;

/// `declared in X`, the dispatch id and the accessors, as one line.
fn facts(member: &MemberRow) -> String {
    let mut parts = vec![format!("declared in {}", member.declared_in)];
    if let Some(dispid) = member.dispid {
        parts.push(format!("dispid {dispid}"));
    }
    if !member.accessors.is_empty() {
        parts.push(format!("accessors: {}", member.accessors));
    }
    parts.join("  ·  ")
}

fn param_line(param: &ParamRow) -> Div {
    let default = if param.default_value.is_empty() {
        String::new()
    } else {
        format!("= {}", param.default_value)
    };
    h_flex()
        .gap_3()
        .child(div().w(px(PARAM_NAME_WIDTH)).truncate().child(SharedString::from(&param.name)))
        .child(div().w(px(PARAM_TYPE_WIDTH)).truncate().child(SharedString::from(&param.type_text)))
        .child(div().w(px(PARAM_DIRECTION_WIDTH)).child(param.direction))
        .child(div().w(px(PARAM_OPTIONAL_WIDTH)).child(param.optional))
        .child(SharedString::from(default))
}

/// The detail panel for `member`, or a hint when no member is chosen.
pub fn member_detail(member: Option<&MemberRow>, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let panel = v_flex()
        .id("member-detail")
        .h(px(PANEL_HEIGHT))
        .flex_shrink_0()
        .overflow_y_scroll()
        .pt_2()
        .gap_1()
        .border_t_1()
        .border_color(theme.border)
        .text_sm();
    let Some(member) = member else {
        return panel.text_color(muted).child("Choose a member to see its parameters.");
    };
    let panel = panel
        .child(
            div()
                .font_family(theme.mono_font_family.clone())
                .child(SharedString::from(&member.signature)),
        )
        .child(div().text_color(muted).child(SharedString::from(facts(member))));
    if member.params.is_empty() {
        return panel.child(div().text_color(muted).child("No parameters."));
    }
    panel.children(member.params.iter().map(param_line))
}
