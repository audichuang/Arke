//! Drawing the archive viewer: the title bar, the folder shown and the way up, the password bar
//! while one is needed, the list, and the footer with what is happening and the buttons.

use std::ops::Range;

use arke_core::filetype::{FileKind, kind_for_extension};
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Window, WindowControlArea, div, prelude::*, px, svg, uniform_list,
};
use rust_i18n::t;

use super::{
    ArchiveViewer, CONTEXT, Load, Status, Step, ViewerClose, ViewerFirst, ViewerLast, ViewerNext,
    ViewerNextControl, ViewerOpen, ViewerPrev, ViewerPrevControl, ViewerUp, location, window_title,
};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::{Button, ButtonVariant, error_line};
use crate::explorer::{caption_buttons, kind_icon};
use crate::theme::{self, UiFont as _};

const TITLE_H: f32 = 44.;

impl Focusable for ArchiveViewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ArchiveViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::a11y::sync(window);
        crate::redraw::drawing(cx.entity_id());
        if std::mem::take(&mut self.close_requested) {
            cx.defer_in(window, |_, window, _| window.remove_window());
        }
        if std::mem::take(&mut self.focus_password)
            && let Some(ask) = &self.ask
        {
            window.focus(&ask.input.focus_handle(cx), cx);
        }
        if std::mem::take(&mut self.focus_list) {
            window.focus(&self.focus, cx);
        }
        let title = location(&self.archive, &self.folder);
        div()
            .id("archive-viewer")
            .a11y_lazy(gpui::Role::Dialog, || window_title(&self.archive))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &ViewerClose, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &ViewerOpen, window, cx| {
                // Enter on a button presses it (GPUI presses a focused control on the key's
                // release, which a bound action would swallow).
                if !this.focus.is_focused(window) {
                    cx.propagate();
                    return;
                }
                if let Some(ix) = this.cursor {
                    this.open_row(ix, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ViewerUp, _, cx| this.up(cx)))
            .on_action(cx.listener(|this, _: &ViewerPrev, _, cx| this.step(Step::Prev, cx)))
            .on_action(cx.listener(|this, _: &ViewerNext, _, cx| this.step(Step::Next, cx)))
            .on_action(cx.listener(|this, _: &ViewerFirst, _, cx| this.step(Step::First, cx)))
            .on_action(cx.listener(|this, _: &ViewerLast, _, cx| this.step(Step::Last, cx)))
            .on_action(|_: &ViewerNextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &ViewerPrevControl, window, cx| window.focus_prev(cx))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::frame())
            .ui_font()
            .text_size(theme::fs_13())
            .text_color(theme::text())
            .child(title_bar(&window_title(&self.archive), window))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(theme::s_8())
                    .rounded(theme::r_12())
                    .bg(theme::paper())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.path_row(title, cx))
                    .children(self.found_line())
                    .children(self.password_bar(window, cx))
                    .child(self.body(cx)),
            )
            .child(self.footer(cx))
    }
}

fn title_bar(title: &str, window: &Window) -> AnyElement {
    div()
        .flex_none()
        .h(px(f32::from(theme::scaled_px(TITLE_H))))
        .flex()
        .items_center()
        .child(
            div()
                .id("archive-viewer-titlebar")
                .window_control_area(WindowControlArea::Drag)
                .flex_1()
                .h_full()
                .px(theme::s_16())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(
                    svg()
                        .path(Icon::Zip.path())
                        .size(theme::icon())
                        .flex_none()
                        .text_color(theme::text_muted()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::text_muted())
                        .child(title.to_owned()),
                ),
        )
        .child(div().pr(theme::s_8()).child(caption_buttons(window)))
        .into_any_element()
}

impl ArchiveViewer {
    /// The way up and where in the archive this is.
    fn path_row(&self, title: String, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .px(theme::s_12())
            .py(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .child(
                Button::new("archive-viewer-up", t!("archive_viewer.up").into_owned())
                    .icon(Icon::ArrowUp)
                    .variant(ButtonVariant::Subtle)
                    .disabled(self.folder.is_empty())
                    .key_stop()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.up(cx))),
            )
            .child(
                div()
                    .id("archive-viewer-location")
                    .flex_1()
                    .min_w_0()
                    // Deep down, the folder shown is the end of the path: cut the start instead.
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .child(title),
            )
            .into_any_element()
    }

    /// The rule whose password opened the archive, when one did without asking.
    fn found_line(&self) -> Option<AnyElement> {
        let rule = self.rules_found.as_ref()?;
        let line = t!("archive_rules.found", rule = rule).into_owned();
        Some(
            div()
                .id("archive-viewer-found")
                .px(theme::s_16())
                .pb(theme::s_8())
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .a11y_live(gpui::Role::Status, line.clone())
                .child(line)
                .into_any_element(),
        )
    }

    /// The password field, what the rules did, and "wrong password".
    fn password_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let intro = t!("archive_viewer.password_intro").into_owned();
        let field = div()
            .flex()
            .items_center()
            .gap(theme::s_8())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(crate::net_dialog::field(&ask.input, window, cx)),
            )
            .child(
                Button::new(
                    "archive-viewer-password-ok",
                    t!("archive_viewer.password_ok").into_owned(),
                )
                .variant(ButtonVariant::Primary)
                .disabled(ask.checking)
                .key_stop()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit_password(cx))),
            );
        let wrong = ask.wrong.then(|| {
            let wrong = t!("archive_password.wrong").into_owned();
            error_line(wrong.clone())
                .id("archive-viewer-wrong")
                .a11y_live(gpui::Role::Alert, wrong)
        });
        let rules = ask.rules.render(cx.listener(|this, _: &ClickEvent, _, cx| {
            if let Some(ask) = &mut this.ask {
                ask.rules.opened = true;
            }
            crate::archive_rules::edit(std::sync::Arc::clone(&this.services.shell));
            cx.notify();
        }));
        Some(
            div()
                .id("archive-viewer-password")
                .mx(theme::s_12())
                .mb(theme::s_8())
                .p(theme::s_12())
                .rounded(theme::r_8())
                .bg(theme::wash())
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .child(div().text_color(theme::text_muted()).child(intro))
                .child(crate::net_dialog::label(t!("net.password").into_owned()))
                .child(field)
                .children(wrong)
                .child(rules)
                .into_any_element(),
        )
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let message = |text: String| {
            div()
                .id("archive-viewer-message")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(theme::s_16())
                .text_color(theme::text_muted())
                .a11y_live(gpui::Role::Status, text.clone())
                .child(text)
                .into_any_element()
        };
        match &self.load {
            Load::Loading => message(t!("archive_viewer.loading").into_owned()),
            Load::Locked => message(t!("archive_viewer.locked").into_owned()),
            Load::Failed(error) => message(error.clone()),
            Load::Ready(_) if self.rows.is_empty() => {
                message(t!("archive_viewer.empty").into_owned())
            }
            Load::Ready(_) => {
                let count = self.rows.len();
                let label = location(&self.archive, &self.folder);
                let list = uniform_list(
                    "archive-viewer-rows",
                    count,
                    cx.processor(|this, range: Range<usize>, _, cx| this.rows_in(range, cx)),
                )
                .track_scroll(&self.scroll)
                .flex_1();
                div()
                    .id("archive-viewer-list")
                    .a11y_list(move || label, count)
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(crate::scrollbar::scrollbar(
                        self.scroll.0.borrow().base_handle.clone(),
                        std::rc::Rc::clone(&self.scrollbar),
                    ))
                    .into_any_element()
            }
        }
    }

    fn rows_in(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|ix| {
                let child = self.rows.get(ix)?;
                let current = self.cursor == Some(ix);
                let kind = if child.is_dir {
                    FileKind::Folder
                } else {
                    child
                        .name
                        .rsplit_once('.')
                        .map_or(FileKind::Other, |(_, ext)| kind_for_extension(ext))
                };
                let size = if child.is_dir {
                    String::new()
                } else {
                    arke_core::format::format_size(child.size)
                };
                let name = child.name.clone();
                let label = {
                    let (name, size) = (name.clone(), size.clone());
                    move || {
                        if size.is_empty() {
                            name
                        } else {
                            format!("{name}, {size}")
                        }
                    }
                };
                let row = div()
                    .id(("archive-row", ix))
                    .a11y_item(ix, current, current, label)
                    .w_full()
                    .h(theme::h_row())
                    .px(theme::s_12())
                    .gap(theme::s_12())
                    .flex()
                    .items_center()
                    .rounded(theme::r_8())
                    .when(current, |d| d.bg(theme::selection()))
                    .when(!current, |d| d.hover(|s| s.bg(theme::wash())))
                    .child(kind_icon(kind, theme::icon()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme::text_muted())
                            .child(size),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        this.cursor = Some(ix);
                        // Only the even clicks of a quick run: a third click lands on whatever
                        // the second one brought up.
                        if crate::press_guard::is_double_click(event.click_count()) {
                            this.open_row(ix, cx);
                        }
                        cx.notify();
                    }));
                Some(
                    div()
                        .w_full()
                        .px(theme::s_8())
                        .child(row)
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// What is happening (or went wrong), the totals, and the buttons.
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.status.as_ref().map(|status| match status {
            Status::Opening(name) => {
                let text = t!("archive_viewer.opening", name = name).into_owned();
                div()
                    .id("archive-viewer-status")
                    .text_color(theme::text_muted())
                    .a11y_live(gpui::Role::Status, text.clone())
                    .child(text)
                    .into_any_element()
            }
            Status::Error(error) => error_line(error.clone())
                .id("archive-viewer-status")
                .a11y_live(gpui::Role::Alert, error.clone())
                .into_any_element(),
        });
        let totals = match &self.load {
            Load::Ready(contents) => {
                let files = contents.items.iter().filter(|i| !i.is_dir);
                let (count, size) = files.fold((0usize, 0u64), |(n, s), i| {
                    (n + 1, s.saturating_add(i.size))
                });
                tn!(
                    "archive_viewer.totals",
                    count,
                    size = arke_core::format::format_size(size)
                )
                .into_owned()
            }
            _ => String::new(),
        };
        let ready = matches!(self.load, Load::Ready(_)) && self.ask.is_none();
        div()
            .flex_none()
            .px(theme::s_16())
            .py(theme::s_12())
            .flex()
            .flex_col()
            .gap(theme::s_6())
            .children(status)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(totals),
                    )
                    .child(
                        Button::new(
                            "archive-viewer-extract",
                            t!("archive_viewer.extract_all").into_owned(),
                        )
                        .disabled(!ready)
                        .key_stop()
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.extract_all(window, cx);
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            "archive-viewer-close",
                            t!("archive_viewer.close").into_owned(),
                        )
                        .variant(ButtonVariant::Primary)
                        .key_stop()
                        .on_click(|_: &ClickEvent, window, _| window.remove_window()),
                    ),
            )
            .into_any_element()
    }
}
