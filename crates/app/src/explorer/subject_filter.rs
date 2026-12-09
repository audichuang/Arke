//! Fork: the search panel's "Search email subjects" switch, under "Search in file contents". It
//! writes a `subject:` term (`arke_core::mail_subject`) as that one writes `content:`; the two
//! take turns, since a search has one content term.

use arke_core::index_query as iq;
use arke_core::mail_subject::{has_subject_term, set_subject_search};
use gpui::{AnyElement, ClickEvent, Context, Window, div, prelude::*};
use rust_i18n::t;

use super::Explorer;
use super::scope::PanelItem;
use crate::a11y::A11yExt as _;
use crate::theme;

impl Explorer {
    /// The contents switch is on: a `content:` term, not a `subject:` one.
    pub(crate) fn contents_on(&self) -> bool {
        iq::has_content_term(&self.query) && !has_subject_term(&self.query)
    }

    /// The subjects switch can be used now (it can always be turned off).
    pub(crate) fn subjects_usable(&self) -> bool {
        self.contents_unavailable().is_none() || has_subject_term(&self.query)
    }

    pub(crate) fn toggle_subjects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !has_subject_term(&self.query);
        let text = set_subject_search(&self.query, on);
        // Empty `subject:""`: put the caret between the quotes, ready to type.
        let empty = on && text.ends_with("\"\"");
        let caret = empty.then(|| text.len() - 1);
        self.panel.menu = None;
        self.write_query(text, caret, empty, window, cx);
    }

    /// "Search email subjects" switch, drawn as the contents one.
    pub(super) fn subjects_row(&self, at: bool, cx: &mut Context<Self>) -> AnyElement {
        let on = has_subject_term(&self.query);
        let usable = self.subjects_usable();
        let label = t!("filter.subjects_tip").into_owned();
        let detail = self
            .contents_unavailable()
            .unwrap_or_else(|| t!("filter.subjects_desc"))
            .into_owned();
        div()
            .id("filter-subjects")
            .a11y(gpui::Role::Switch, label.clone())
            .aria_toggled(crate::a11y::toggled(on))
            .aria_description(detail.clone())
            .a11y_disabled(!usable)
            .when(at, gpui::StatefulInteractiveElement::aria_active_descendant)
            .min_h(theme::h_ctl())
            .mx(-theme::s_8())
            .px(theme::s_8())
            .py(theme::s_4())
            .flex()
            .items_center()
            .gap(theme::s_12())
            .rounded(theme::r_8())
            .when(at, |d| d.shadow(theme::focus_ring()))
            .when(usable, |d| {
                d.cursor_pointer().hover(|s| s.bg(theme::wash()))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(theme::fs_13())
                            .text_color(if usable {
                                theme::text()
                            } else {
                                theme::text_muted()
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_subtle())
                            .child(detail),
                    ),
            )
            .child(crate::components::Switch::look(on, usable))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.subjects_usable() {
                    this.panel.cursor = PanelItem::Subjects;
                    this.toggle_subjects(window, cx);
                }
            }))
            .into_any_element()
    }
}
