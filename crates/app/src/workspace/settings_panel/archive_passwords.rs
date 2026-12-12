//! Settings › File operations › Archives (fork): opens the archive password rules
//! (`crate::archive_rules`), and what opening a zip or 7z does (`crate::archive_viewer`). The password dialog has
//! the same rules button, but it only shows once a protected archive turns up; this one lets rules
//! be written before that.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{AnyElement, Context};
use rust_i18n::t;

use super::rows::{card, choice, text_button};
use super::{Page, SettingsPanel};
use crate::archive_viewer::ArchiveOpen;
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

pub(super) fn archive_open_options() -> [(ArchiveOpen, Cow<'static, str>); 3] {
    [
        (ArchiveOpen::Browse, t!("archive_viewer.setting_browse")),
        (ArchiveOpen::Extract, t!("archive_viewer.setting_extract")),
        (ArchiveOpen::Windows, t!("archive_viewer.setting_windows")),
    ]
}

/// The other choices exist because the app Windows has for an archive (often 7-Zip) knows nothing
/// of the password rules, and some people want the files out at once.
pub(super) fn archive_open(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Zip,
        t!("archive_viewer.setting"),
        Some(Cow::Owned(t!("archive_viewer.setting_desc").into_owned())),
        choice(
            "settings-archive-open",
            &archive_open_options(),
            p.s.archive_open,
            |st, v| st.archive_open = v,
            p.ui,
        ),
    )
}
