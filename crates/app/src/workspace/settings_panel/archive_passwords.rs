//! Settings › File operations › Archives (fork): opens the archive password rules
//! (`crate::archive_rules`). The password dialog has the same button, but it only shows once a
//! protected archive turns up; this one lets rules be written before that.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{AnyElement, Context};
use rust_i18n::t;

use super::rows::{card, text_button};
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
