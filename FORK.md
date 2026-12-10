# Maintaining this fork

Personal fork of Arke (`audichuang/Arke`, remote `origin`; upstream `Koimsurai/Arke`, remote `upstream`). It adds a Details-view Subject column for `.msg` and `.eml` files (upstream #495) points the built-in updater at this fork's releases, and tries passwords worked out from an archive's name before asking for one (`%APPDATA%\Arke\archive_passwords.txt`), with an opt-in setting that makes opening an archive extract it. Only Windows x64 is built. Read this before rebasing or releasing.

## Red lines

- Never push or GitHub-"Sync" the fork's `main`. The fork's work lives on `feat/msg-subject`. A push to `main` registers upstream's workflows on the fork and starts them.
- Upstream's `release.yml` is disabled on the fork (`gh workflow disable`) because it also fires on `v*` tags. If a rebase brings a new upstream workflow that triggers on tags or `feat/**`, disable it too. Don't edit upstream workflows: that would conflict.
- Push tags one at a time (`git push origin <tag>`), never `--tags`. SemVer ranks upstream's `v0.12.1` above `v0.12.1-fork.N`, so an upstream tag on the fork makes the updater chase a release that doesn't exist.
- Real mail used for local checks stays out of the repo, out of test names and out of CI logs: the fork is public.

## Keeping rebases small

- The branch is six commits, kept separate: the Subject column, the updater change, the fork CI (`.github/fork/`, `.github/workflows/fork-build.yml`), these notes (`FORK.md`, `AGENTS.md`, `CLAUDE.md`), the `subject:` search term, and the archive password rules. The CI and notes commits add new files only.
- A feature's entry in the list of lines that may conflict goes in that feature's commit, with its code. A fixup to the notes commit conflicts with the later commits that edit the lines around it.
- Fork code goes in new files. Upstream files carry only the lines that wire it in. New rows (enum variants, locale keys, settings) go just before `Dimensions`, where upstream doesn't add.
- Lines that may conflict:
  - `prefs.rs`: the `ALL` and `MOVABLE` array lengths, and the `sort_column` arm with `Subject`.
  - `settings/read.rs`: `show_subject` in the `settings!` list. A field missing there doesn't compile, and only on Windows, so a clean rebase can still break the build.
  - `update.rs`: `Version::channel`'s `fork` arm.
  - `update_sig.rs`: `KEYS`. Keep the fork's key even if upstream rotates its own.
  - The `subject:` wiring: `index_query.rs` (`content_subject` and its `"subject"` arm), `content.rs` (`subject_only` in `ContentMatcher` and `find_in`), `search.rs` and `explorer/filters.rs` (`ContentMatcher::for_query` and `wants` where upstream builds the matcher and calls `worth_reading`). The logic is in `mail_subject.rs`. A `subject:` search rides on the `content:` search, so upstream's changes there carry over. The search panel's subjects switch (`explorer/subject_filter.rs`) is wired in `explorer/filters.rs` (`contents_on` where upstream reads `has_content_term` for its switch, `subjects_row` under `contents_row`), `explorer/scope.rs` (`PanelItem::Subjects`, its row and its Enter arm) and `tests/search.rs` (`panel_name`).
  - The archive password rules: `archive_password.rs` (`hit` in `PasswordAsk`, the dialog's `rules` field, prefill and `rules.render` child, the `EditRules` event), `workspace/dialogs.rs` (`ask_password` passes `hit`; `on_archive_password` handles `EditRules` before taking the slot), `explorer/menu/archive.rs` (`handle_extract_done` calls `ask_archive_password` instead of emitting), `archive.rs` (`mod probe`), `sevenz.rs` (`check_password` is `pub(super)`), and the Settings entry: `settings_panel.rs` (`mod archive_passwords`), `settings_panel/registry.rs` (the `archive_passwords` import, `GroupId::Archives`, its `GROUPS` entry and the `archive-password-rules` and `extract-on-open` rows). Extracting on open: `extract_on_open` in `settings.rs` (field and default) and in `settings/read.rs`'s `settings!` list, and `open_index` in `explorer/selection.rs` (the `extracts_on_open` arm). The logic is in `core/src/archive_rules.rs`, `core/src/archive/probe.rs` and `app/src/archive_rules.rs`. If upstream starts passing a password to RAR, `password_opens` doesn't know it yet: it tries zip and 7z only.
  - `Cargo.lock`: take upstream's side, then `cargo update -p cfb --precise 0.16.0` (which also puts back `regex` under `arke-core`, for the password rules).
- Rebase on its own: `git fetch upstream && git rebase upstream/main`. Check the exit code and `git status`, then push. Other sessions push to this branch too: rebase what `git fetch origin` brought (`origin/feat/msg-subject`), not a local copy, and name that commit in the lease (`git push --force-with-lease=feat/msg-subject:<sha> origin HEAD:feat/msg-subject`). A lease against a stale tracking ref is refused.

## Checking a change

- On macOS only `arke-formats` (and `arke-core`) build and test. `arke-app` needs Windows (gpui's Metal shaders on macOS; ring's MSVC headers when cross-checking). The Windows CI run is the check: clippy, the app tests, and a screenshot of the Subject column on sample mail (`.github/fork/mails`).
- Name work branches `feat/…`: `fork-build.yml` runs only on `feat/**` and fork tags, so a branch named otherwise gets no Windows build and its app code is never compiled.
- Upstream's search and network-folder tests in `arke-core` (`content_search_*`, `network_folders_*`) use `C:\` paths and already fail on macOS. Compare with the unchanged branch before chasing them; the Windows run decides.
- `ui_text_comes_from_locales` (an `arke-app` test, so only the Windows run sees it) counts CJK string literals anywhere in `core`, `formats`, `platform` and `ui` as UI text unless they're test code: a `tests` file or folder, or a `#[cfg(test)]` line directly followed by `mod`. Another attribute between them (`#[expect(...)]`) makes the module's fixtures fail it; put that attribute above `#[cfg(test)]`.
- Upstream's tests flake on CI sometimes (`pipe::quit_only_asks_the_same_exe`, `tab_drag::folders_from_the_temp_folder_are_not_added`). nextest's `ci` profile retries them.

## Releasing

- Tag `v<upstream version>-fork.<n>`, numbered from `fork.1` for each upstream version: `git tag -a v0.12.1-fork.3 -m "Arke fork 0.12.1-fork.3"`, then push that tag. CI builds with the release profile, the stable channel and `ARKE_RELEASES_REPO` set to this repo. It signs and verifies, then publishes "Arke fork <version>" as Latest, with the portable exe, the installer, `.sha256` and `.minisig` files. A release build takes about 25 minutes.
- Other sessions release from this branch too. Before tagging, check the number is free: `git ls-remote --tags origin <tag>` and `gh release list`.
- Pushing the branch and the tag on the same commit starts two `fork-build` runs. Waiting by commit or by workflow can land on the branch run, which publishes nothing: wait on the tag's run (`gh run list --branch <tag>`), then check `gh release view <tag>`.
- Every push signs and runs upstream's `update_sig::tests::live_release_is_signed` against the files. A key mismatch or a misnamed asset fails a branch build, not a release.
- The signing key's secret half is the `MINISIGN_SECRET_KEY` secret, backed up in 1Password (`Agent` vault, "Arke fork update signing key"). If it's lost, installed copies can't update. Make a replacement key with `.github/fork/sign` (`keygen`), not the minisign CLI: minisign 0.12's `-G` writes a key format the app's verifier rejects.
- The installer has upstream's AppId, so it replaces an installed official Arke. The exe isn't code-signed, so SmartScreen warns.
