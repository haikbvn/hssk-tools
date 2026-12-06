# Plan 021: Fix Tool Manager Pin Icon, Overflow Rendering Bug, Action Styling & Directory Rows

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `021`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 97801d2..HEAD -- crates/nexa-gui`
> Execute **after Plan 019** has landed (`019` updates `ToolManagerView` Header Row 1). Compare the "Current state" excerpts below against live disk before editing; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: S
- **Risk**: LOW
- **Depends on**: `plans/019-unified-page-headers-tabs-and-inline-tool-guide.md` (can run in parallel with `plans/020`)
- **Category**: bug / ui / ux
- **Planned at**: commit `97801d2` (+ uncommitted 26-file `nexa-gui` baseline), `2026-12-06`

## Why this matters

Three UI/UX defects remain in the *Manage Tools* (`ToolManagerView`) detail inspector:

1. **"More Options" button clips its icon/caret**: `tool_manager_view.rs:811-819` builds `tool-mgr-more` without a `.label(...)` while passing BOTH `.icon(IconName::SlidersHorizontal)` and `.dropdown_caret(true)`. Inside `gpui-component 0.11.0` (`button.rs:705-712, 800-834`), any button with `label.is_none() && children.is_empty()` is forced into a fixed square `size_6()` (`24×24 px`) container with `overflow_hidden()`, so a `14 px` icon + `4 px` gap + `12 px` caret (`30 px` total) overflows and clips inside the `24 px` box.
2. **"Pin" button lacks a Pin icon + inconsistent action button variants**: `tool-mgr-pin` renders no icon when unpinned and `IconName::Check` when pinned — even though `IconName::Pin` and `IconName::PinOff` exist in `gpui-kit-assets`. Alongside it, `Open` uses default bordered, `Pin` uses `.outline()`, and `More` uses `.secondary()`, creating three visual treatments in one action cluster.
3. **Directory rows truncate the folder name with no Copy or Open button**: `Config directory` and `Output directory` rows (`L1226-1249`) right-truncate paths (`truncate()`), cutting off the tool-specific directory suffix, with no hover tooltip showing the full path, no Copy button, and **no way at all to open `Output directory`** from *Manage Tools*.

## Decisions already made (do not relitigate)

1. **Use `IconName::Ellipsis` without `.dropdown_caret(true)` for `tool-mgr-more`**: Matches `HistoryView` (`history_view.rs:641`) and fits cleanly inside `size_6()` (`24×24 px`) with zero clipping.
2. **Inline `Copy path` + `Open folder` controls + middle-elided path + full-path Tooltip on BOTH directory rows**: Remove the redundant *Open config folder* item from `tool-mgr-more`'s dropdown menu so each directory row owns its direct folder action cleanly (`Config directory` and `Output directory` stay symmetric).
3. **Strict shell isolation**: `tool_manager_view.rs` is under `crates/nexa-gui/src/shell/` — keep any `elide_path_middle` helper local to `tool_manager_view.rs` (or a neutral helper in `shared/`) and never import anything from `tools/hssk/`.

## Current state

- `crates/nexa-gui/src/shell/tool_manager_view.rs`:
  - `L108-110`: `ToolManagerEvent::OpenConfigFolder(PathBuf)`.
  - `L770-882`: Inspector `identity_header` trailing action group (`tool-mgr-open`, `tool-mgr-pin`, `tool-mgr-more`):
    ```rust
    .child(
        Button::new("tool-mgr-pin")
            .outline()
            .compact()
            .small()
            .when(pinned, |b| b.icon(IconName::Check))
            .label(...)
    )
    .child(
        Button::new("tool-mgr-more")
            .secondary()
            .compact()
            .small()
            .icon(IconName::SlidersHorizontal)
            .dropdown_caret(true)
            ...
    )
    ```
  - `L1226-1249`:
    ```rust
    .child(inspector_row(
        tr(lang, TextKey::ToolMgrLblConfigDir),
        true,
        theme.muted_foreground,
        border,
        div()
            .font_family(mono_font.clone())
            .text_xs()
            .text_color(theme.muted_foreground)
            .truncate()
            .child(snap.config_dir.display().to_string()),
    ))
    .child(inspector_row(
        tr(lang, TextKey::ToolMgrLblOutputDir),
        true,
        theme.muted_foreground,
        border,
        div()
            .font_family(mono_font)
            .text_xs()
            .text_color(theme.muted_foreground)
            .truncate()
            .child(snap.output_dir.display().to_string()),
    ))
    ```
- `crates/nexa-gui/src/shell/workspace_shell.rs:617-623`: matches `ToolManagerEvent::OpenConfigFolder(path)` and runs `create_dir_all` + `open::that(&path)`.
- `crates/nexa-gui/src/shared/assets.rs:65-103`: `extended_lucide_icons_and_tool_icons_resolve_via_all_assets` verifies bundled Lucide SVGs. Verified present in `gpui-kit-assets-0.11.0/assets/icons/`: `pin.svg`, `pin-off.svg`, `ellipsis.svg`.
- `crates/nexa-gui/src/i18n/keys.rs:456, 918`: `ToolMgrBtnOpenConfigFolder` exists (keep if used or replace cleanly across `keys.rs`, `en.rs`, `vi.rs` if removed from overflow menu; remember `ALL_TEXT_KEYS` + exhaustive `match` in `en.rs`/`vi.rs`).

## Suggested executor toolkit

Read before editing:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md`
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md`

Verified `IconName` variants: `Pin`, `PinOff`, `Ellipsis`, `ArrowRight`, `BookOpen`, `FolderOpen`, `Trash`, `RotateCcw`, `KeyRound`, `SlidersHorizontal`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint GUI | `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | exit 0, all tests pass |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/shell/tool_manager_view.rs`
- `crates/nexa-gui/src/shell/workspace_shell.rs` (only `ToolManagerEvent::OpenFolder` arm at `L617-623`)
- `crates/nexa-gui/src/shared/assets.rs`
- `crates/nexa-gui/src/i18n/{keys.rs,en.rs,vi.rs}`
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify):
- `crates/nexa-gui/src/tools/*`
- `crates/nexa-gui/src/shell/{history_view,settings_view,guide_view}.rs`
- All non-GUI crates

## Git workflow

- Work on current branch or `advisor/021-tool-manager-icons-overflow-and-directory-rows`.
- Commit only after all verification gates pass, unless instructed otherwise.

## Steps

### Step 1: Add i18n keys & SVG asset assertions

1. In `crates/nexa-gui/src/i18n/{keys.rs,en.rs,vi.rs}`:
   - Add `ToolMgrTipCopyPath` (`"Copy path"` / `"Sao chép đường dẫn"`) and `ToolMgrTipOpenFolder` (`"Open folder"` / `"Mở thư mục"`) to `TextKey` and `ALL_TEXT_KEYS`.
   - Remove `ToolMgrBtnOpenConfigFolder` if no longer used after removing the duplicate item from `tool-mgr-more` (or keep unused only if `#[allow(dead_code)]` avoids it — removing cleanly across `keys.rs`, `ALL_TEXT_KEYS`, `en.rs`, `vi.rs` avoids dead keys; verify `grep -rn "ToolMgrBtnOpenConfigFolder" crates/` returns 0).
2. In `crates/nexa-gui/src/shared/assets.rs`:
   - Add `IconName::Pin`, `IconName::PinOff`, and `IconName::Ellipsis` to `required` inside `extended_lucide_icons_and_tool_icons_resolve_via_all_assets` (`L66-94`).

**Verify**: `cargo test -p nexa-gui --locked -- extended_lucide_icons` → exit 0.

### Step 2: Fix Pin icon, More Options rendering bug, action button consistency, and directory rows

1. In `crates/nexa-gui/src/shell/workspace_shell.rs`:
   - Update `ToolManagerEvent::OpenConfigFolder(path)` (`L617`) to `ToolManagerEvent::OpenFolder(path)`.
2. In `crates/nexa-gui/src/shell/tool_manager_view.rs`:
   - Rename `ToolManagerEvent::OpenConfigFolder(PathBuf)` (`L109`) → `ToolManagerEvent::OpenFolder(PathBuf)`.
   - Add pure helper `pub fn elide_path_middle(text: &str, max_chars: usize) -> String`:
     ```rust
     pub fn elide_path_middle(text: &str, max_chars: usize) -> String {
         let chars: Vec<char> = text.chars().collect();
         if chars.len() <= max_chars || max_chars < 5 {
             return text.to_string();
         }
         let keep = max_chars - 1;
         let head = keep / 2;
         let tail = keep - head;
         let prefix: String = chars[..head].iter().collect();
         let suffix: String = chars[chars.len() - tail..].iter().collect();
         format!("{prefix}…{suffix}")
     }
     ```
   - Update `identity_header` action group (`L770-882`):
     - `tool-mgr-open`: keep default bordered `Button::new("tool-mgr-open").compact().small().icon(IconName::ArrowRight).label(tr(lang, TextKey::ToolMgrBtnOpen)).disabled(!enabled)`.
     - `tool-mgr-pin`: change `.outline()` to `.secondary()` and show `.icon(if pinned { IconName::PinOff } else { IconName::Pin })` unconditionally:
       ```rust
       Button::new("tool-mgr-pin")
           .secondary()
           .compact()
           .small()
           .icon(if pinned { IconName::PinOff } else { IconName::Pin })
           .label(...)
       ```
     - `tool-mgr-more`: change `.secondary()` to `.ghost()`, use `.icon(IconName::Ellipsis)`, and **remove `.dropdown_caret(true)`**:
       ```rust
       Button::new("tool-mgr-more")
           .ghost()
           .compact()
           .small()
           .icon(IconName::Ellipsis)
           .tooltip(tr(lang, TextKey::ToolMgrOverflowTip))
           .accessibility_label(tr(lang, TextKey::ToolMgrOverflowTip))
           .dropdown_menu(move |menu, _, _| { ... })
       ```
     - Inside `tool-mgr-more`'s `dropdown_menu`: keep `Move up in sidebar`, `Move down in sidebar`, separator, and `Open user guide`. Remove `OpenConfigFolder` menu item and clean up unused `config_dir_open` clone.
   - Add clean helper `directory_row(...)` and apply it to both `Config directory` (`snap.config_dir`) and `Output directory` (`snap.output_dir`):
     - Parameters: `(row_key: &'static str, label: &'static str, path: &Path, lang: Language, theme: &Theme, border_bottom: bool, cx: &mut Context<Self>)`.
     - Computes `full_path = path.display().to_string()`, `display_path = elide_path_middle(&full_path, 44)`, `copy_tip = tr(lang, TextKey::ToolMgrTipCopyPath)`, `open_tip = tr(lang, TextKey::ToolMgrTipOpenFolder)`.
     - Renders inside `inspector_row(...)` as `h_flex().w_full().min_w_0().items_center().justify_end().gap_1p5()`:
       1. Path text: `div().id(ElementId::Name(format!("tool-mgr-{row_key}-path").into())).min_w_0().truncate().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.muted_foreground).tooltip(move |window, cx| Tooltip::new(tip_path.clone()).build(window, cx)).child(display_path)`.
       2. Copy button: `Clipboard::new(ElementId::Name(format!("tool-mgr-{row_key}-copy").into())).xsmall().tooltip(copy_tip).accessibility_label(copy_tip).value(full_path.clone())`.
       3. Open folder button: `Button::new(ElementId::Name(format!("tool-mgr-{row_key}-open").into())).ghost().compact().xsmall().icon(IconName::FolderOpen).tooltip(open_tip).accessibility_label(open_tip).on_click(cx.listener(move |_, _, _, cx| cx.emit(ToolManagerEvent::OpenFolder(open_path.clone()))))`.
     - Remember to pass a static/unique `row_key` like `"config-dir"` and `"output-dir"`, AND ensure `ElementId` uniqueness across tools by prefixing or scoping with `tool_id` (`format!("tool-mgr-{tool_id}-{row_key}-path")` — wait: check `Clipboard::new(...)` uses unique ID per tool or `tool_id` is best so switching tools never shares `use_keyed_state`!). Pass `tool_id: &str` into `directory_row` and use `format!("tool-mgr-{tool_id}-{row_key}-...")`!

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → exit 0.

## Test plan

1. Add unit test `elide_path_middle_preserves_short_paths_and_trailing_segment` in `tool_manager_view.rs`:
   - Short path returns unchanged.
   - Long POSIX and Windows paths truncate to `<= max_chars`, contain `'…'`, and preserve the trailing tool directory name (e.g. `.../output/hssk`).
   - Multibyte UTF-8 Vietnamese path elides safely on char boundaries.
2. Confirm `extended_lucide_icons_and_tool_icons_resolve_via_all_assets` passes with `Pin`, `PinOff`, and `Ellipsis`.

## Done criteria

All must hold:
- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0 with 0 warnings
- [ ] `cargo test -p nexa-gui --locked` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] `grep -rn "dropdown_caret" crates/nexa-gui/src/shell/tool_manager_view.rs` only matches `tool-mgr-category-dropdown` (0 matches on `tool-mgr-more`)
- [ ] `plans/README.md` status row for `021` updated to `DONE`

## STOP conditions

Stop and report back if:
- Any "Current state" excerpt differs from disk.
- `Clipboard` + `Button` inside `inspector_row` collides on vertical alignment or width at `960 px` window width.
- Verification fails twice after a reasonable fix attempt.

## Maintenance notes

- Always give `Clipboard::new(...)` a `tool_id`-scoped `ElementId` inside inspector views so GPUI's keyed copied-state timer does not bleed visually when switching tools immediately after copying.
- Keep `OpenFolder` generic so both `config_dir` and `output_dir` (and any future storage root) reuse the same shell event handler.
