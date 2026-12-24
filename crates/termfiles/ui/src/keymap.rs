//! Which keys do what: the built-in keymap, the config file's laid over it, and
//! the layout's over both.
//!
//! Every binding is a row of plain strings — keys, action name, context —
//! and is built through the action registry. The built-in rows are built the
//! same way as the `[[keymap]]` rows of the config file, so they are not
//! special: a user row can rebind anything a built-in one does.
//!
//! A binding only fires where its context is on the focus path. That is what
//! lets one key mean different things in different panes: Ctrl+C belongs to
//! the program in a terminal, and can mean something else in a file pane.

use std::borrow::Cow;

use std::collections::HashMap;

use gpui::{
    Action, App, DummyKeyboardMapper, KeyBinding, KeyBindingContextPredicate, SharedString,
};

use crate::actions::context;
use crate::actions::workspace::{
    AttachTo, ChangeBarIcon, ClosePanel, DuplicateCombinedTab, FeedCursor, FeedDirectory,
    FloatPanel, GroupTarget, HeightenGroup, HideGroup, LinkWith, MergeSelectedGroups, MovePaneDown,
    MovePaneLeft, MovePaneRight, MovePaneUp, NarrowGroup, NewFilesIn, NewFilesTab, NewTerminalIn,
    NewTerminalTab, OpenLinkedFiles, OpenLinkedTerminal, OpenPlaces, PaneTarget, RemoveFromBar,
    RenameGroup, RunSteps, SeparateCombinedTab, ShortenGroup, ShowAttachments, ShowFeeds,
    SplitPane, SplitPaneInTab, Step, SwapGroupDown, SwapGroupLeft, SwapGroupRight, SwapGroupUp,
    ToggleGroup, ToggleGroupSelection, ToggleImmutableGroup, ToggleZoomGroup, Unlink, WidenGroup,
};

pub use termfiles_protocol::keymap::Binding;
#[cfg(feature = "testing")]
pub use termfiles_protocol::keymap::StepRow;

const fn bind(keys: &'static str, action: &'static str, context: &'static str) -> Binding {
    Binding {
        keys: Cow::Borrowed(keys),
        action: Cow::Borrowed(action),
        context: Cow::Borrowed(context),
        args: None,
        steps: Vec::new(),
    }
}

/// The text field of a file pane's search bar: gpui-component's `Input`,
/// inside the bar's own context.
const SEARCH_FIELD: &str = "FilesSearch > Input";

/// The text field of a terminal's search bar.
const TERMINAL_SEARCH_FIELD: &str = "TerminalSearch > Input";

/// A file pane's listing while vim's keys move about it.
const VIM_LIST: &str = "Files && vim";

/// A file pane's listing while it is a grid, where keys go sideways too.
const GRID: &str = "Files && grid";

/// A file pane's listing while it is columns, where the keys that go sideways
/// go up and into a directory.
const COLUMNS: &str = "Files && columns";

/// The keymap the app starts with.
pub const DEFAULT: &[Binding] = &[
    // Anywhere in the window.
    bind("ctrl-shift-t", "workspace::NewTerminal", context::WORKSPACE),
    bind("ctrl-shift-f", "workspace::NewFiles", context::WORKSPACE),
    bind(
        "ctrl-shift-p",
        "workspace::OpenCommandPalette",
        context::WORKSPACE,
    ),
    bind(
        "ctrl-shift-e",
        "workspace::ToggleEditMode",
        context::WORKSPACE,
    ),
    // While choosing files (`termfiles pick`).
    bind("ctrl-enter", "picker::Choose", context::PICKING),
    bind("shift-enter", "picker::Add", context::PICKING),
    // In a terminal, every unbound key goes to the program, and plain
    // Ctrl+C, Ctrl+V and Ctrl+A are keystrokes of its own there (interrupt,
    // readline's quoted insert, start of line) — so the terminal's own
    // commands take the shifted chords, the usual convention.
    bind("ctrl-shift-c", "terminal::Copy", context::TERMINAL),
    bind("ctrl-shift-v", "terminal::Paste", context::TERMINAL),
    bind("ctrl-shift-a", "terminal::SelectAll", context::TERMINAL),
    bind(
        "ctrl-shift-up",
        "terminal::ScrollToPreviousPrompt",
        context::TERMINAL,
    ),
    bind(
        "ctrl-shift-down",
        "terminal::ScrollToNextPrompt",
        context::TERMINAL,
    ),
    // As a shell searches its history with Ctrl+R: back from the end.
    bind("ctrl-shift-r", "terminal::Search", context::TERMINAL),
    bind("enter", "terminal::PreviousMatch", TERMINAL_SEARCH_FIELD),
    bind("shift-enter", "terminal::NextMatch", TERMINAL_SEARCH_FIELD),
    bind("up", "terminal::PreviousMatch", TERMINAL_SEARCH_FIELD),
    bind("down", "terminal::NextMatch", TERMINAL_SEARCH_FIELD),
    bind("alt-c", "terminal::ToggleSearchCase", TERMINAL_SEARCH_FIELD),
    bind(
        "alt-r",
        "terminal::ToggleSearchRegex",
        TERMINAL_SEARCH_FIELD,
    ),
    bind("escape", "terminal::CloseSearch", TERMINAL_SEARCH_FIELD),
    // In a file pane.
    bind("up", "files::SelectPrevious", context::FILES),
    bind("down", "files::SelectNext", context::FILES),
    bind("shift-up", "files::ExtendSelectionUp", context::FILES),
    bind("shift-down", "files::ExtendSelectionDown", context::FILES),
    bind("ctrl-a", "files::SelectAll", context::FILES),
    bind("escape", "files::ClearSelection", context::FILES),
    bind("enter", "files::Open", context::FILES),
    bind("backspace", "files::GoToParent", context::FILES),
    bind("home", "files::GoHome", context::FILES),
    bind("ctrl-f", "files::Search", context::FILES),
    bind("ctrl-c", "files::Copy", context::FILES),
    bind("ctrl-x", "files::Cut", context::FILES),
    bind("ctrl-v", "files::Paste", context::FILES),
    bind("delete", "files::Trash", context::FILES),
    bind("shift-delete", "files::DeletePermanently", context::FILES),
    bind("f2", "files::Rename", context::FILES),
    bind("ctrl-l", "files::EditPath", context::FILES),
    bind("ctrl-n", "files::Create", context::FILES),
    bind("ctrl-z", "workspace::UndoFileOperation", context::FILES),
    bind(
        "ctrl-shift-z",
        "workspace::RedoFileOperation",
        context::FILES,
    ),
    bind("ctrl-h", "files::ToggleHidden", context::FILES),
    bind("ctrl-g", "files::ToggleGrid", context::FILES),
    bind("ctrl-shift-g", "files::ToggleColumns", context::FILES),
    bind("pageup", "files::PageUp", context::FILES),
    bind("pagedown", "files::PageDown", context::FILES),
    bind("ctrl-home", "files::GoToTop", context::FILES),
    bind("ctrl-end", "files::GoToBottom", context::FILES),
    bind("left", "files::SelectLeft", GRID),
    bind("right", "files::SelectRight", GRID),
    bind("shift-left", "files::ExtendSelectionLeft", GRID),
    bind("shift-right", "files::ExtendSelectionRight", GRID),
    bind("left", "files::GoToParent", COLUMNS),
    bind("right", "files::EnterDirectory", COLUMNS),
    // In a places pane.
    bind("up", "places::SelectPrevious", context::PLACES),
    bind("down", "places::SelectNext", context::PLACES),
    bind("home", "places::GoToTop", context::PLACES),
    bind("end", "places::GoToBottom", context::PLACES),
    bind("enter", "places::Open", context::PLACES),
    bind("alt-up", "places::MoveUp", context::PLACES),
    bind("alt-down", "places::MoveDown", context::PLACES),
    bind("f2", "places::Rename", context::PLACES),
    bind("delete", "places::Remove", context::PLACES),
    // A sound or a video in a preview.
    bind("space", "preview::TogglePlay", context::PREVIEW),
    bind("left", "preview::SeekBack", context::PREVIEW),
    bind("right", "preview::SeekForward", context::PREVIEW),
    bind("m", "preview::ToggleMute", context::PREVIEW),
    // vim's keys, as yazi has them, while `[files] vim-keys` is on (see
    // `crate::actions::context::VIM`). Listed after the plain ones, so on
    // the same keys (Ctrl+F) these win.
    bind("j", "files::SelectNext", VIM_LIST),
    bind("k", "files::SelectPrevious", VIM_LIST),
    bind("shift-j", "files::ExtendSelectionDown", VIM_LIST),
    bind("shift-k", "files::ExtendSelectionUp", VIM_LIST),
    bind("h", "files::GoToParent", VIM_LIST),
    bind("l", "files::EnterDirectory", VIM_LIST),
    bind("o", "files::Open", VIM_LIST),
    bind("shift-o", "files::OpenWith", VIM_LIST),
    bind("g g", "files::GoToTop", VIM_LIST),
    bind("shift-g", "files::GoToBottom", VIM_LIST),
    bind("g h", "files::GoHome", VIM_LIST),
    bind("ctrl-d", "files::HalfPageDown", VIM_LIST),
    bind("ctrl-u", "files::HalfPageUp", VIM_LIST),
    bind("ctrl-f", "files::PageDown", VIM_LIST),
    bind("ctrl-b", "files::PageUp", VIM_LIST),
    bind("space", "files::ToggleSelected", VIM_LIST),
    bind("y", "files::Copy", VIM_LIST),
    bind("x", "files::Cut", VIM_LIST),
    bind("p", "files::Paste", VIM_LIST),
    bind("d", "files::Trash", VIM_LIST),
    bind("shift-d", "files::DeletePermanently", VIM_LIST),
    bind("r", "files::Rename", VIM_LIST),
    bind("a", "files::Create", VIM_LIST),
    bind("u", "workspace::UndoFileOperation", VIM_LIST),
    bind("ctrl-r", "workspace::RedoFileOperation", VIM_LIST),
    bind(".", "files::ToggleHidden", VIM_LIST),
    bind(", n", "files::SortByName", VIM_LIST),
    bind(", s", "files::SortBySize", VIM_LIST),
    bind(", m", "files::SortByModified", VIM_LIST),
    bind("/", "files::Search", VIM_LIST),
    // yazi's filter key.
    bind("f", "files::Search", VIM_LIST),
    // In the search bar's field, the keys that move about the listing go on
    // doing so, ahead of the field's own (which would move its caret).
    bind("up", "files::SelectPrevious", SEARCH_FIELD),
    bind("down", "files::SelectNext", SEARCH_FIELD),
    bind("shift-up", "files::ExtendSelectionUp", SEARCH_FIELD),
    bind("shift-down", "files::ExtendSelectionDown", SEARCH_FIELD),
    bind("enter", "files::Open", SEARCH_FIELD),
    bind("escape", "files::CloseSearch", SEARCH_FIELD),
    // With vim's keys, Enter in the field goes back to the listing with the
    // rows found, for its keys (`O`, `Space`) to act on, rather than opening.
    bind("enter", "files::FocusList", "vim > Input"),
    // In the name being typed in a row, Enter sets it and Escape leaves it
    // as it was, ahead of the listing's Enter (open) and Escape.
    bind("enter", "files::ConfirmRename", "FilesRename > Input"),
    bind("escape", "files::CancelRename", "FilesRename > Input"),
    bind("enter", "places::ConfirmRename", "PlacesRename > Input"),
    bind("escape", "places::CancelRename", "PlacesRename > Input"),
    // The same of the path being typed in the address bar.
    bind("enter", "files::GoToPath", "FilesPath > Input"),
    bind("escape", "files::CancelEditPath", "FilesPath > Input"),
];

/// A row that could not be turned into a binding.
#[derive(Debug, PartialEq)]
pub struct KeymapError {
    pub binding: Binding,
    pub reason: String,
}

/// What builds an action by its name, with no args: the running app, or
/// [`RegisteredActions`] when there is no app, to check a file before
/// termfiles starts (`termfiles config check`).
pub trait ActionNames {
    fn build_named(&self, name: &str) -> Result<Box<dyn Action>, String>;
}

impl ActionNames for App {
    fn build_named(&self, name: &str) -> Result<Box<dyn Action>, String> {
        self.build_action(name, None).map_err(|err| err.to_string())
    }
}

/// What builds an action from its JSON args, as gpui registers it.
type BuildAction = fn(serde_json::Value) -> anyhow::Result<Box<dyn Action>>;

/// Every action gpui knows of, by name, gathered as the app gathers them
/// (gpui's own registry is not public).
pub struct RegisteredActions(HashMap<&'static str, BuildAction>);

impl RegisteredActions {
    pub fn gather() -> Self {
        let mut by_name = HashMap::new();
        for data in gpui::generate_list_of_all_registered_actions() {
            by_name.insert(data.name, data.build);
            for alias in data.deprecated_aliases {
                by_name.insert(*alias, data.build);
            }
        }
        Self(by_name)
    }
}

impl ActionNames for RegisteredActions {
    fn build_named(&self, name: &str) -> Result<Box<dyn Action>, String> {
        let build = self
            .0
            .get(name)
            .ok_or_else(|| format!("didn't find an action named \"{name}\""))?;
        build(serde_json::json!({})).map_err(|err| format!("{name}: {err}"))
    }
}

/// Build the bindings for `rows`.
///
/// A row naming an action that does not exist, or keys or a context that do
/// not parse, is reported and skipped: one bad row in a keymap should cost
/// that binding, not every other one.
pub fn load(rows: &[Binding], cx: &impl ActionNames) -> (Vec<KeyBinding>, Vec<KeymapError>) {
    let mut bindings = Vec::with_capacity(rows.len());
    let mut errors = Vec::new();
    for row in rows {
        match build(row, cx) {
            Ok(binding) => bindings.push(binding),
            Err(reason) => errors.push(KeymapError {
                binding: row.clone(),
                reason,
            }),
        }
    }
    (bindings, errors)
}

/// The action `name` with `args`, for a keymap row, the palette or a
/// message. Most are built by name, through the registry; the ones that take
/// a tab group or a pane are built here from the args, since gpui builds an
/// action with arguments only from JSON it can describe, which these do not.
///
/// One that acts on a pane takes no args for the focused pane,
/// `pane = "shell"` for the pane a layout named so, or
/// `pane = { shown-in = "side" }` for the tab the group named so shows. One
/// that acts on a whole group takes no args for the group with
/// focus, or `group = "side"`.
pub fn build_action(
    name: &str,
    args: Option<&toml::Table>,
    cx: &impl ActionNames,
) -> Result<Box<dyn Action>, String> {
    let group = || -> Result<SharedString, String> {
        let args = args.ok_or_else(|| format!("`{name}` needs `args = {{ group = \"...\" }}`"))?;
        if let Some(other) = args.keys().find(|key| *key != "group") {
            return Err(format!("unknown arg `{other}`: it takes only `group`"));
        }
        args.get("group")
            .and_then(|group| group.as_str())
            .filter(|group| !group.trim().is_empty())
            .map(|group| SharedString::from(group.to_string()))
            .ok_or_else(|| "`args.group` has to be a tab group's name".to_string())
    };
    let pane = || pane_target(name, args);
    let whole_group = || -> Result<GroupTarget, String> {
        match args {
            None => Ok(GroupTarget::Focused),
            Some(_) => group().map(GroupTarget::Named),
        }
    };
    match name {
        "workspace::ClosePanel" => Ok(Box::new(ClosePanel(pane()?))),
        "workspace::FloatPanel" => Ok(Box::new(FloatPanel(pane()?))),
        "workspace::NewTerminalTab" => Ok(Box::new(NewTerminalTab(pane()?))),
        "workspace::NewFilesTab" => Ok(Box::new(NewFilesTab(pane()?))),
        "workspace::OpenLinkedFiles" => Ok(Box::new(OpenLinkedFiles(pane()?))),
        "workspace::OpenPlaces" => Ok(Box::new(OpenPlaces(pane()?))),
        "workspace::OpenLinkedTerminal" => Ok(Box::new(OpenLinkedTerminal(pane()?))),
        "workspace::LinkWith" => Ok(Box::new(LinkWith(pane()?))),
        "workspace::Unlink" => Ok(Box::new(Unlink(pane()?))),
        "workspace::AttachTo" => Ok(Box::new(AttachTo(pane()?))),
        "workspace::FeedDirectory" => Ok(Box::new(FeedDirectory(pane()?))),
        "workspace::FeedCursor" => Ok(Box::new(FeedCursor(pane()?))),
        "workspace::ShowAttachments" => Ok(Box::new(ShowAttachments(pane()?))),
        "workspace::ShowFeeds" => Ok(Box::new(ShowFeeds(pane()?))),
        "workspace::SplitPane" => Ok(Box::new(SplitPane(pane()?))),
        "workspace::SplitPaneInTab" => Ok(Box::new(SplitPaneInTab(pane()?))),
        "workspace::ChangeBarIcon" => Ok(Box::new(ChangeBarIcon(whole_group()?))),
        "workspace::RemoveFromBar" => Ok(Box::new(RemoveFromBar(whole_group()?))),
        "workspace::ToggleImmutableGroup" => Ok(Box::new(ToggleImmutableGroup(whole_group()?))),
        "workspace::ToggleZoomGroup" => Ok(Box::new(ToggleZoomGroup(whole_group()?))),
        "workspace::RenameGroup" => Ok(Box::new(RenameGroup(whole_group()?))),
        "workspace::HideGroup" => Ok(Box::new(HideGroup(whole_group()?))),
        "workspace::SwapGroupLeft" => Ok(Box::new(SwapGroupLeft(whole_group()?))),
        "workspace::SwapGroupRight" => Ok(Box::new(SwapGroupRight(whole_group()?))),
        "workspace::SwapGroupUp" => Ok(Box::new(SwapGroupUp(whole_group()?))),
        "workspace::SwapGroupDown" => Ok(Box::new(SwapGroupDown(whole_group()?))),
        "workspace::WidenGroup" => Ok(Box::new(WidenGroup(whole_group()?))),
        "workspace::NarrowGroup" => Ok(Box::new(NarrowGroup(whole_group()?))),
        "workspace::HeightenGroup" => Ok(Box::new(HeightenGroup(whole_group()?))),
        "workspace::ShortenGroup" => Ok(Box::new(ShortenGroup(whole_group()?))),
        "workspace::MovePaneLeft" => Ok(Box::new(MovePaneLeft(pane()?))),
        "workspace::MovePaneRight" => Ok(Box::new(MovePaneRight(pane()?))),
        "workspace::MovePaneUp" => Ok(Box::new(MovePaneUp(pane()?))),
        "workspace::MovePaneDown" => Ok(Box::new(MovePaneDown(pane()?))),
        "workspace::ToggleGroupSelection" => Ok(Box::new(ToggleGroupSelection(whole_group()?))),
        "workspace::MergeSelectedGroups" => Ok(Box::new(MergeSelectedGroups(whole_group()?))),
        "workspace::DuplicateCombinedTab" => Ok(Box::new(DuplicateCombinedTab(whole_group()?))),
        "workspace::SeparateCombinedTab" => Ok(Box::new(SeparateCombinedTab(whole_group()?))),
        "workspace::NewTerminalIn" => Ok(Box::new(NewTerminalIn { group: group()? })),
        "workspace::NewFilesIn" => Ok(Box::new(NewFilesIn { group: group()? })),
        "workspace::ToggleGroup" => Ok(Box::new(ToggleGroup { group: group()? })),
        name => {
            if args.is_some() {
                return Err(format!("`{name}` takes no args"));
            }
            cx.build_named(name)
                .map_err(|err| format!("unknown action: {err}"))
        }
    }
}

/// The pane `args` name for the action `name`: see [`build_action`].
fn pane_target(name: &str, args: Option<&toml::Table>) -> Result<PaneTarget, String> {
    let Some(args) = args else {
        return Ok(PaneTarget::Focused);
    };
    if let Some(other) = args.keys().find(|key| *key != "pane") {
        return Err(format!("unknown arg `{other}`: `{name}` takes only `pane`"));
    }
    let named = |value: &toml::Value| {
        value
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .map(|name| SharedString::from(name.to_string()))
    };
    let bad = || {
        "`args.pane` has to be a pane's name, or `{ shown-in = \"...\" }` with a tab group's name"
            .to_string()
    };
    match args.get("pane") {
        Some(toml::Value::Table(within)) => {
            if let Some(other) = within.keys().find(|key| *key != "shown-in") {
                return Err(format!(
                    "unknown arg `pane.{other}`: it takes only `shown-in`"
                ));
            }
            within
                .get("shown-in")
                .and_then(named)
                .map(PaneTarget::ShownIn)
                .ok_or_else(bad)
        }
        Some(value) => named(value).map(PaneTarget::Named).ok_or_else(bad),
        None => Err(bad()),
    }
}

/// A condition as a row writes it, for gpui. A condition names a group's
/// state `side.empty`; gpui takes no `.` in a name, so it is given
/// `side-empty`, which the window's context holds (see
/// `Workspace::key_context`). A group's name has no `-`, so nothing written
/// can be read two ways.
pub fn condition(written: &str) -> Result<KeyBindingContextPredicate, String> {
    KeyBindingContextPredicate::parse(&written.replace('.', "-"))
        .map_err(|err| format!("bad context `{written}`: {err}"))
}

/// What a row runs: its action, or for a row of steps, one action running
/// them in order (see [`RunSteps`]).
fn row_action(row: &Binding, cx: &impl ActionNames) -> Result<Box<dyn Action>, String> {
    if row.steps.is_empty() {
        return build_action(&row.action, row.args.as_ref(), cx);
    }
    let steps = row
        .steps
        .iter()
        .enumerate()
        .map(|(ix, step)| {
            let fail = |err: String| format!("step {}: {err}", ix + 1);
            Ok(Step {
                action: build_action(&step.action, step.args.as_ref(), cx).map_err(fail)?,
                context: step
                    .context
                    .as_deref()
                    .map(condition)
                    .transpose()
                    .map_err(fail)?,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Box::new(RunSteps(steps)))
}

fn build(row: &Binding, cx: &impl ActionNames) -> Result<KeyBinding, String> {
    let action = row_action(row, cx)?;
    let context = condition(&row.context)?;
    KeyBinding::load(
        &row.keys,
        action,
        Some(context.into()),
        false,
        None,
        &DummyKeyboardMapper,
    )
    .map_err(|err| format!("bad keys: {err}"))
}

/// Install the built-in keymap, then the config file's `[[keymap]]` rows,
/// then the layout's: bound later, a row wins on the same keys in the same
/// context. A config row that fails is logged and skipped, as a config
/// mistake is (see [`load`]). The layout's rows are handed back when any
/// fails, and none of them bound: a layout is checked strictly.
pub fn install(layout: &[Binding], cx: &mut App) -> Result<(), Vec<KeymapError>> {
    let rows: Vec<Binding> = DEFAULT
        .iter()
        .chain(&crate::settings::get(cx).keymap)
        .cloned()
        .collect();
    let (bindings, errors) = load(&rows, &*cx);
    for error in errors {
        log::error!(
            "keymap: `{}` → `{}` in {}: {}",
            error.binding.keys,
            error.binding.runs(),
            error.binding.context,
            error.reason
        );
    }
    let (layout_bindings, layout_errors) = load(layout, cx);
    cx.bind_keys(bindings);
    if !layout_errors.is_empty() {
        return Err(layout_errors);
    }
    cx.bind_keys(layout_bindings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Binding, DEFAULT, bind, load};
    use gpui::TestAppContext;
    use std::collections::HashSet;

    /// Every built-in row names a real action, in keys and a context that
    /// parse. A typo in an action name would otherwise only show up as a key
    /// that silently does nothing.
    #[gpui::test]
    fn the_default_keymap_loads_cleanly(cx: &mut TestAppContext) {
        let (bindings, errors) = cx.update(|cx| load(DEFAULT, cx));
        assert_eq!(errors, Vec::new());
        assert_eq!(bindings.len(), DEFAULT.len());
    }

    /// A pane's action is built for the focused pane, the pane
    /// named, or the tab a group shows; a group's for the group with
    /// focus or the one named. Anything else in `args` is refused.
    #[gpui::test]
    fn a_pane_or_group_action_is_built_for_its_target(cx: &mut TestAppContext) {
        use crate::actions::workspace::{ClosePanel, GroupTarget, PaneTarget, RemoveFromBar};

        let built = |action: &str, args: Option<&str>, cx: &mut TestAppContext| {
            let args: Option<toml::Table> = args.map(|args| toml::from_str(args).expect("a table"));
            cx.update(|cx| super::build_action(action, args.as_ref(), cx))
        };
        let pane = |args: Option<&str>, cx: &mut TestAppContext| {
            let action = built("workspace::ClosePanel", args, cx).expect("built");
            action
                .as_any()
                .downcast_ref::<ClosePanel>()
                .expect("ClosePanel")
                .0
                .clone()
        };
        assert_eq!(pane(None, cx), PaneTarget::Focused);
        assert_eq!(
            pane(Some("pane = \"shell\""), cx),
            PaneTarget::Named("shell".into())
        );
        assert_eq!(
            pane(Some("pane = { shown-in = \"side\" }"), cx),
            PaneTarget::ShownIn("side".into())
        );
        for bad in [
            "group = \"side\"",
            "pane = 3",
            "pane = \"\"",
            "pane = { in = \"side\" }",
            "pane = {}",
        ] {
            assert!(
                built("workspace::ClosePanel", Some(bad), cx).is_err(),
                "{bad} is refused"
            );
        }

        let group = |args: Option<&str>, cx: &mut TestAppContext| {
            let action = built("workspace::RemoveFromBar", args, cx).expect("built");
            action
                .as_any()
                .downcast_ref::<RemoveFromBar>()
                .expect("RemoveFromBar")
                .0
                .clone()
        };
        assert_eq!(group(None, cx), GroupTarget::Focused);
        assert_eq!(
            group(Some("group = \"side\""), cx),
            GroupTarget::Named("side".into())
        );
        assert!(built("workspace::RemoveFromBar", Some("pane = \"shell\""), cx).is_err());
    }

    /// A row's `args` build the actions that take a group, and only those:
    /// one missing them, or given something else, is refused.
    #[gpui::test]
    fn a_group_action_is_built_from_its_args(cx: &mut TestAppContext) {
        let row = |action: &'static str, args: Option<&str>| Binding {
            args: args.map(|args| toml::from_str(args).expect("a table")),
            ..bind("ctrl-alt-t", action, "Workspace")
        };
        let (bindings, errors) = cx.update(|cx| {
            load(
                &[
                    row("workspace::NewTerminalIn", Some("group = \"side\"")),
                    row("workspace::NewFilesIn", Some("group = \"side\"")),
                    row("workspace::NewTerminalIn", None),
                    row(
                        "workspace::NewTerminalIn",
                        Some("group = \"side\"\nfocus = true"),
                    ),
                    row("workspace::NewTerminal", Some("group = \"side\"")),
                ],
                cx,
            )
        });
        assert_eq!(bindings.len(), 2);
        let reasons: Vec<&str> = errors.iter().map(|error| error.reason.as_str()).collect();
        assert!(reasons[0].contains("needs `args"), "{reasons:?}");
        assert!(reasons[1].contains("unknown arg `focus`"), "{reasons:?}");
        assert!(reasons[2].contains("takes no args"), "{reasons:?}");
    }

    /// A row of steps builds each, and names the step that is wrong.
    #[gpui::test]
    fn a_row_of_steps_says_which_step_is_wrong(cx: &mut TestAppContext) {
        let step = |action: &str, context: Option<&str>| termfiles_protocol::keymap::StepRow {
            action: action.into(),
            args: None,
            context: context.map(str::to_owned),
        };
        let row = |steps| Binding {
            steps,
            ..bind("ctrl-alt-t", "", "Workspace")
        };
        let (bindings, errors) = cx.update(|cx| {
            load(
                &[
                    row(vec![
                        step("workspace::NewTerminal", None),
                        step("workspace::NewFiles", Some("Workspace && side.empty")),
                    ]),
                    row(vec![
                        step("workspace::NewTerminal", None),
                        step("workspace::Nope", None),
                    ]),
                    row(vec![step("workspace::NewTerminal", Some("&&"))]),
                ],
                cx,
            )
        });
        assert_eq!(bindings.len(), 1);
        let reasons: Vec<&str> = errors.iter().map(|error| error.reason.as_str()).collect();
        assert!(
            reasons[0].starts_with("step 2: unknown action"),
            "{reasons:?}"
        );
        assert!(reasons[1].starts_with("step 1: bad context"), "{reasons:?}");
    }

    /// No two built-in rows claim the same keys in the same context: the
    /// later would silently win, and the earlier would never fire.
    #[test]
    fn no_two_default_bindings_collide() {
        let mut seen = HashSet::new();
        for row in DEFAULT {
            assert!(
                seen.insert((&row.keys, &row.context)),
                "`{}` is bound twice in {}",
                row.keys,
                row.context
            );
        }
    }

    /// Whatever the keymap binds has a name in the command palette, except
    /// opening the palette itself; and every name there is a real action.
    /// This is what keeps a new action from being left out of the palette.
    #[gpui::test]
    fn every_bound_action_is_a_command(cx: &mut TestAppContext) {
        use crate::actions::COMMANDS;

        for row in DEFAULT {
            if row.action == "workspace::OpenCommandPalette" {
                continue;
            }
            assert!(
                COMMANDS.iter().any(|command| command.action == row.action),
                "`{}` is bound but has no entry in actions::COMMANDS",
                row.action
            );
        }
        for command in COMMANDS {
            assert!(
                cx.update(|cx| super::build_action(command.action, None, cx))
                    .is_ok(),
                "`{}` in actions::COMMANDS is not an action",
                command.action
            );
        }
        let mut seen = HashSet::new();
        for command in COMMANDS {
            assert!(
                seen.insert(command.action),
                "`{}` is listed twice",
                command.action
            );
        }
    }

    /// A bad row costs only itself.
    #[gpui::test]
    fn a_bad_row_is_reported_and_the_rest_still_load(cx: &mut TestAppContext) {
        let rows: &[Binding] = &[
            bind("ctrl-shift-c", "terminal::Copy", "Terminal"),
            bind("ctrl-shift-x", "terminal::NoSuchAction", "Terminal"),
        ];
        let (bindings, errors) = cx.update(|cx| load(rows, cx));
        assert_eq!(bindings.len(), 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].binding.action, "terminal::NoSuchAction");
    }
}
