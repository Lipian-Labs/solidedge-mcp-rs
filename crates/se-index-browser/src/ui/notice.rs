// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the window shows when there is no index to browse: the reason and what to do.

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};

const TEXT_WIDTH: f32 = 720.0;

/// A window with one message.
pub struct Notice {
    message: SharedString,
}

impl Notice {
    /// A notice showing `message`; blank lines separate its paragraphs.
    #[must_use]
    pub fn new(message: &str) -> Self {
        Self { message: message.into() }
    }
}

impl Render for Notice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paragraphs = self
            .message
            .split("\n\n")
            .map(|text| div().child(SharedString::from(text.to_owned())))
            .collect::<Vec<_>>();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(v_flex().w(px(TEXT_WIDTH)).gap_3().children(paragraphs))
    }
}
