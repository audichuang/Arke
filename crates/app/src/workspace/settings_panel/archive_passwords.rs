//! Settings › File operations › Archives (fork): opens the archive password rules
//! (`crate::archive_rules`), and whether opening an archive extracts it. The password dialog has
//! the same rules button, but it only shows once a protected archive turns up; this one lets rules
//! be written before that.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{AnyElement, Context};
use rust_i18n::t;

use super::rows::{card, switch, text_button};
use super::{Page, SettingsPanel};
use crate::assets::Icon;

pub(super) fn password_rules(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    let shell = Arc::clone(&p.panel.shell);
    card(
        Icon::Lock,
        t!("archive_rules.settings_title"),
        Some(Cow::Owned(t!("archive_rules.settings_desc").into_owned())),
        text_button(
            "settings-archive-rules",
            t!("archive_rules.settings_edit"),
            move |_, _, _| crate::archive_rules::edit(Arc::clone(&shell)),
        ),
    )
}

/// A double click (or Enter) on an archive extracts it, so its password rules are tried, instead
/// of opening it with the app Windows has for it (often 7-Zip, which knows nothing of the rules).
pub(super) fn extract_on_open(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Zip,
        t!("archive_rules.extract_on_open"),
        Some(Cow::Owned(
            t!("archive_rules.extract_on_open_desc").into_owned(),
        )),
        switch("settings-extract-on-open", p.s.extract_on_open, |st| {
            st.extract_on_open = !st.extract_on_open;
        }),
    )
}
