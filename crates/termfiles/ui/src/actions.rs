//! The actions a key, a menu or a button can ask for, by where they act.
//!
//! Each module is an action namespace and the name of the key context its
//! actions are bound in, so an action's full name says where it works:
//! `terminal::Copy` copies a terminal's selection, `files::Open` opens the
//! selected entry. Those names are what a keymap refers to — the built-in
//! one in [`crate::keymap`], and a user's later — so they are part of the
//! app's interface: renaming one breaks every keymap that binds it.

/// Actions on the whole window, bound in the `Workspace` context.
pub mod workspace {
    use gpui::{Action, EntityId, KeyBindingContextPredicate, SharedString, actions};
    use gpui_kit::component::dock::NodeId;

    actions!(
        workspace,
        [
            NewTerminal,
            NewFiles,
            /// List the commands that work where focus is, and run one.
            OpenCommandPalette,
            /// Write the arrangement on screen over the layout it started from.
            SaveLayout,
            /// Write the arrangement on screen as a layout of a name to be asked.
            SaveLayoutAs,
            /// Make the group of the focused pane immutable, or mutable
            /// again (`panels::immutable`): [`ToggleImmutableGroup`] with no
            /// `args`, under the name the palette has always had for it.
            ToggleImmutable,
            /// Fill the dock with the group of the focused pane, or put it back:
            /// [`ToggleZoomGroup`] with no `args`.
            ToggleZoom,
            /// List what has been done to files since termfiles started.
            ShowFileLog,
            /// Open a pane showing the file log, kept up to date
            /// (`panels::file_log::pane`).
            NewFileLog,
            /// Open a preview pane, showing what a file holds once one is
            /// dropped on it or a pane feeds it one (`panels::preview`).
            NewPreview,
            /// Open a places pane, listing folders to go to, which it feeds
            /// as one is clicked (`panels::places`).
            NewPlaces,
            /// Undo the newest file operation that can be undone and has not
            /// been (`panels::undo`).
            UndoFileOperation,
            /// Redo the newest undo of a file operation not redone yet
            /// (`panels::undo`).
            RedoFileOperation,
            /// Draw each group's controls over it, to move, resize, split, close,
            /// float, name and give an icon to its groups and panes, or stop
            /// (`panels::editing`).
            ToggleEditMode,
            /// Deselect every group chosen while editing (`panels::selection`).
            ClearGroupSelection,
            /// Give the groups chosen the same share each of every split they
            /// are side by side in.
            EqualizeSelectedGroups,
            /// Trade the places of the two groups chosen, wherever they are.
            SwapSelectedGroups,
            /// Put the groups chosen together into one tab, arranged as they are
            /// (`panels::dock::combining`).
            CombineSelectedGroups,
            /// Hide the groups chosen, those that can be shown again.
            HideSelectedGroups,
            /// Make the groups chosen immutable, or all mutable again once they
            /// all are.
            ToggleSelectedImmutable,
            /// Close every pane in the groups chosen, asked first.
            CloseSelectedGroups,
        ]
    );

    // These act on one pane, or one group: the one a title-bar button or a
    // right-click menu was used on, or, from a key, the palette or a
    // message, the one with focus or the one a keymap row's `args`
    // names (see [`PaneTarget`], [`GroupTarget`]). gpui cannot build them
    // from JSON (`no_json`); `crate::keymap::build_action` builds them.

    /// The pane an action acts on.
    #[derive(Clone, Debug, PartialEq)]
    pub enum PaneTarget {
        /// The one with focus: a key's, the palette's, a message's.
        Focused,
        /// The one a button or a menu was used on.
        Panel(EntityId),
        /// The one a layout gave this `name` (`args = { pane = "shell" }`).
        Named(SharedString),
        /// The tab the group a layout named so shows
        /// (`args = { pane = { shown-in = "side" } }`).
        ShownIn(SharedString),
    }

    impl From<EntityId> for PaneTarget {
        fn from(panel: EntityId) -> Self {
            Self::Panel(panel)
        }
    }

    /// The tab group an action acts on, as a whole.
    #[derive(Clone, Debug, PartialEq)]
    pub enum GroupTarget {
        /// The group of the focused pane.
        Focused,
        /// The one a button or a menu was used on.
        Node(NodeId),
        /// The one a layout named so (`args = { group = "side" }`).
        Named(SharedString),
    }

    impl From<NodeId> for GroupTarget {
        fn from(node: NodeId) -> Self {
            Self::Node(node)
        }
    }

    /// Close the pane.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ClosePanel(pub PaneTarget);

    /// Pop the pane out of the dock so it floats over the others.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct FloatPanel(pub PaneTarget);

    /// Open another terminal as a tab beside the pane, in its group.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewTerminalTab(pub PaneTarget);

    /// Open another file pane as a tab beside the pane, in its group.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewFilesTab(pub PaneTarget);

    /// Open a file pane linked with the pane, beside it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct OpenLinkedFiles(pub PaneTarget);

    /// Choose another icon for the group's button in the bar
    /// (`panels::bar`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ChangeBarIcon(pub GroupTarget);

    /// Make the group immutable, or mutable again.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ToggleImmutableGroup(pub GroupTarget);

    /// Fill the dock with the group, or put it back among the others.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ToggleZoomGroup(pub GroupTarget);

    /// Take the group's button out of the bar.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct RemoveFromBar(pub GroupTarget);

    /// Ask a new name for the group, which a key binding and a condition
    /// find it by (`panels::editing`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct RenameGroup(pub GroupTarget);

    /// Hide the group: one with a button in the bar, or a name a key can
    /// show it by (`panels::editing`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct HideGroup(pub GroupTarget);

    /// Trade places with the group left of it, tabs, name and all.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SwapGroupLeft(pub GroupTarget);

    /// Trade places with the group right of it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SwapGroupRight(pub GroupTarget);

    /// Trade places with the group above it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SwapGroupUp(pub GroupTarget);

    /// Trade places with the group below it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SwapGroupDown(pub GroupTarget);

    /// Make the group wider, taking from the one beside it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct WidenGroup(pub GroupTarget);

    /// Make the group narrower, giving to the one beside it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NarrowGroup(pub GroupTarget);

    /// Make the group taller, taking from the one above or below it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct HeightenGroup(pub GroupTarget);

    /// Make the group shorter, giving to the one above or below it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ShortenGroup(pub GroupTarget);

    /// Move the pane into the group left of its own, as a tab.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct MovePaneLeft(pub PaneTarget);

    /// Move the pane into the group right of its own.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct MovePaneRight(pub PaneTarget);

    /// Move the pane into the group above its own.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct MovePaneUp(pub PaneTarget);

    /// Move the pane into the group below its own.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct MovePaneDown(pub PaneTarget);

    /// Choose the group while editing, to act on with others, or deselect
    /// it (`panels::selection`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ToggleGroupSelection(pub GroupTarget);

    /// Move every tab of the groups chosen into the group, which their
    /// places go to the groups beside them.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct MergeSelectedGroups(pub GroupTarget);

    /// Open a copy of the combined tab the group is in, as the tab after it
    /// (`panels::dock::copying`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct DuplicateCombinedTab(pub GroupTarget);

    /// Take the combined tab the group is in apart into groups again
    /// (`panels::dock::combining`).
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SeparateCombinedTab(pub GroupTarget);

    /// Open a terminal linked with the pane, beside it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct OpenLinkedTerminal(pub PaneTarget);

    /// Choose the panes linked with the pane, among those open: one chosen joins
    /// its link and goes where it is, or leaves the link if it is in it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct LinkWith(pub PaneTarget);

    /// Take the pane out of its link: it stays open, and follows no more.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct Unlink(pub PaneTarget);

    /// Open a places pane at the left of the pane, which goes to the folder
    /// clicked in it, or focus the one there is.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct OpenPlaces(pub PaneTarget);

    /// Choose the panes the pane closes with: it is attached to
    /// each, and closes as soon as that one does, or once all of several
    /// have.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct AttachTo(pub PaneTarget);

    /// Choose the panes the pane feeds its directory (`panels::feeds`),
    /// and for each, whether always or only when it is the one focused
    /// last.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct FeedDirectory(pub PaneTarget);

    /// Choose the panes a file pane feeds the entry under its cursor (those
    /// that take it: `panels::feeds`), and for each, whether always or only
    /// when it is the one focused last.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct FeedCursor(pub PaneTarget);

    /// Show over the panes which of them the pane feeds and which feed it
    /// (`panels::pane_cards`), or stop showing it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ShowFeeds(pub PaneTarget);

    /// Show over the panes which of them close when the pane does, and which
    /// close it with them (`panels::pane_cards`), or stop showing it.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ShowAttachments(pub PaneTarget);

    /// Open another pane like the pane, beside it, in its place in
    /// the feeds: each feed reaching it reaches both, the one focused
    /// last, and the new pane feeds what the first does.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SplitPane(pub PaneTarget);

    /// Open another pane like the pane, as `SplitPane` does, but as a tab
    /// next to it in its group.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct SplitPaneInTab(pub PaneTarget);

    /// Open a terminal as a tab in the tab group a layout named `group`, even
    /// one it keeps with no tabs left. Bound from a keymap row's
    /// `args = { group = "..." }`, which the keymap builds it from (see
    /// `crate::keymap`), since an action name alone cannot carry the group.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewTerminalIn {
        pub group: SharedString,
    }

    /// Hide the tab group a layout named `group`, or show it if it is
    /// hidden; built from a keymap row's `args`, as [`NewTerminalIn`] is.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ToggleGroup {
        pub group: SharedString,
    }

    /// Run several actions one after another, each only if its condition
    /// holds just before it runs: what a keymap row with `actions = [...]`
    /// binds its key to (see `crate::keymap`). Run by the workspace; see
    /// `Workspace::run_steps`.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct RunSteps(pub Vec<Step>);

    /// One step of [`RunSteps`]: an action, and the condition it runs on, if
    /// it has one.
    pub struct Step {
        pub action: Box<dyn Action>,
        pub context: Option<KeyBindingContextPredicate>,
    }

    impl Clone for Step {
        fn clone(&self) -> Self {
            Self {
                action: self.action.boxed_clone(),
                context: self.context.clone(),
            }
        }
    }

    impl PartialEq for Step {
        fn eq(&self, other: &Self) -> bool {
            self.action.partial_eq(other.action.as_ref()) && self.context == other.context
        }
    }

    /// Open a file pane as a tab in the group named `group`; see
    /// [`NewTerminalIn`].
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewFilesIn {
        pub group: SharedString,
    }
}

/// Actions of the window as a file chooser (`termfiles pick`), bound in the
/// `Picking` context, which it has only then.
pub mod picker {
    use gpui::actions;

    actions!(
        picker,
        [
            /// Choose what the file pane has, as `pick` asks (`panels::picker`).
            Choose,
            /// Close, choosing nothing.
            Cancel,
            /// With `--multiple`, add what the file pane has to what is
            /// chosen, to go on choosing in another folder.
            Add,
            /// With `--multiple`, take back everything added.
            ClearAdded,
            /// Open a pane listing what was added (`panels::picker::chosen`).
            OpenChosen,
        ]
    );
}

/// Actions on the focused terminal, bound in the `Terminal` context.
pub mod terminal {
    use gpui::{Action, SharedString, actions};

    actions!(
        terminal,
        [
            Copy,
            Paste,
            SelectAll,
            CopyLastOutput,
            SaveLastOutput,
            StopSavingOutput,
            /// Open the search bar, or go back to it, to type in.
            Search,
            /// Search only what the last command printed: the one running, or
            /// else the one before the prompt.
            SearchLastOutput,
            /// Search the whole terminal again, after one output alone.
            WidenSearch,
            /// Tell upper from lower case in a search, or take them as alike.
            ToggleSearchCase,
            /// Search for a regular expression, or for text as it is typed.
            ToggleSearchRegex,
            /// Close the search bar.
            CloseSearch,
            /// Go to the match before the one gone to last, further up.
            PreviousMatch,
            /// Go to the match after it, further down.
            NextMatch,
            FoldLastOutput,
            UnfoldAll,
            ScrollToPreviousPrompt,
            ScrollToNextPrompt
        ]
    );

    /// Open the address of the link right-clicked.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct OpenLink(pub SharedString);

    /// Copy the output of the command at this row of the terminal.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct CopyOutput(pub u16);

    /// Save the output of the command at this row of the terminal as a file.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct SaveOutput(pub u16);

    /// Search only the output of the command at this row of the terminal.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct SearchOutput(pub u16);

    /// Fold the output of the command at this row of the terminal, or
    /// unfold the fold shown there.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct ToggleFold(pub u16);

    /// Show all of the command's output at this row of the terminal, or only
    /// as many rows as `[terminal] output-rows` allows again.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct ToggleOutputHeight(pub u16);

    /// Copy the address of the link right-clicked.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = terminal, no_json)]
    pub struct CopyLink(pub SharedString);
}

/// Actions on the focused file pane, bound in the `Files` context.
pub mod files {
    use gpui::actions;

    actions!(
        files,
        [
            /// Move the cursor up one entry (a line, in a grid), selecting
            /// that entry alone.
            SelectPrevious,
            /// Move the cursor down one entry (a line, in a grid), selecting
            /// that entry alone.
            SelectNext,
            /// Move the cursor to the entry before, in a grid, selecting that
            /// entry alone.
            SelectLeft,
            /// Move the cursor to the entry after, in a grid, selecting that
            /// entry alone.
            SelectRight,
            /// Move the cursor up one entry, selecting from where the
            /// selection started to it.
            ExtendSelectionUp,
            /// Move the cursor down one entry, selecting from where the
            /// selection started to it.
            ExtendSelectionDown,
            /// Move the cursor to the entry before, in a grid, selecting from
            /// where the selection started to it.
            ExtendSelectionLeft,
            /// Move the cursor to the entry after, in a grid, selecting from
            /// where the selection started to it.
            ExtendSelectionRight,
            /// Put the cursor on the first entry.
            GoToTop,
            /// Put the cursor on the last entry.
            GoToBottom,
            /// Move the cursor up a page of entries.
            PageUp,
            /// Move the cursor down a page of entries.
            PageDown,
            /// Move the cursor up half a page of entries.
            HalfPageUp,
            /// Move the cursor down half a page of entries.
            HalfPageDown,
            /// Add the entry under the cursor to the selection, or take it
            /// out, and move down to the next.
            ToggleSelected,
            /// Select every entry.
            SelectAll,
            /// Show the entries whose names start with `.`, or hide them.
            ToggleHidden,
            /// Show the entries as a grid of tiles, or as a list again.
            ToggleGrid,
            /// Show the entries in columns, the folders they are in beside
            /// them, or as a list again.
            ToggleColumns,
            /// Preview the file under the cursor after the last column, or do
            /// not.
            TogglePreviewColumn,
            /// Sort the entries by name; again, the other way round.
            SortByName,
            /// Sort the entries by size; again, the other way round.
            SortBySize,
            /// Sort the entries by when they were last written to; again,
            /// the other way round.
            SortByModified,
            /// Show the size column in this pane, or leave it out.
            ToggleSizeColumn,
            /// Show the modified column in this pane, or leave it out.
            ToggleModifiedColumn,
            /// Close the search bar if it is open; else select the entry under
            /// the cursor alone.
            ClearSelection,
            /// Open the search bar, or go back to it, to type in.
            Search,
            /// Close the search bar, showing every entry again.
            CloseSearch,
            /// Give focus from the search bar's field back to the
            /// listing, the bar staying open and the rows narrowed.
            FocusList,
            /// Enter the selected directory, or open the selected file.
            Open,
            /// Go into the directory under the cursor; on a file, nothing.
            EnterDirectory,
            /// Choose the application to open the entry under the cursor
            /// with.
            OpenWith,
            /// Open a preview pane beside this one, showing the entry under
            /// the cursor.
            OpenInPreview,
            /// Go into the file under the cursor as an archive, whatever its
            /// name: a `.docx`, an `.epub` or a `.jar` is a zip.
            OpenAsFolder,
            /// Make an archive of the selected entries (the one under the
            /// cursor, if none is), choosing its format and name.
            Compress,
            /// Extract the selected archives (the one under the cursor, if none
            /// is) beside them, smartly: see `panels::extract`.
            Extract,
            /// Go to the parent directory.
            GoToParent,
            /// Copy the selected entries (the one under the cursor, if none
            /// is), to paste in a pane.
            Copy,
            /// Cut the selected entries, to move them by pasting.
            Cut,
            /// Paste what was copied or cut into the directory shown.
            Paste,
            /// Move the selected entries to the trash.
            Trash,
            /// Delete the selected entries permanently, once asked.
            DeletePermanently,
            /// Give the entry under the cursor a new name, typed in its row.
            Rename,
            /// Set the name being typed in a row.
            ConfirmRename,
            /// Leave the name being typed in a row as it was.
            CancelRename,
            /// Type the path of the directory to show, in place of the one the
            /// address bar shows.
            EditPath,
            /// Go to the path being typed in the address bar.
            GoToPath,
            /// Leave the path being typed in the address bar, going nowhere.
            CancelEditPath,
            /// Make a file, or a folder with a name ending in `/`.
            Create,
            /// Go to the home directory.
            GoHome,
        ]
    );
}

/// Actions on the sound or video in the focused preview, bound in the `Preview`
/// context.
pub mod preview {
    use gpui::actions;

    actions!(
        preview,
        [
            /// Play it, or pause it.
            TogglePlay,
            /// Go back five seconds.
            SeekBack,
            /// Go on five seconds.
            SeekForward,
            /// Silence it, or let it be heard again.
            ToggleMute,
        ]
    );
}

/// Actions on the focused places pane, bound in the `Places` context.
pub mod places {
    use gpui::actions;

    actions!(
        places,
        [
            /// Move the cursor up one place.
            SelectPrevious,
            /// Move the cursor down one place.
            SelectNext,
            /// Put the cursor on the first place.
            GoToTop,
            /// Put the cursor on the last place.
            GoToBottom,
            /// Feed the place under the cursor, as a click on it does.
            Open,
            /// Move the place under the cursor up the list.
            MoveUp,
            /// Move the place under the cursor down the list.
            MoveDown,
            /// Give the place under the cursor a name to be shown by, typed in
            /// its row.
            Rename,
            /// Set the name being typed in a row.
            ConfirmRename,
            /// Leave the name being typed in a row as it was.
            CancelRename,
            /// Choose another icon for the place under the cursor.
            ChangeIcon,
            /// Take the place under the cursor off the list.
            Remove,
            /// Eject the drive under the cursor, so that it can be unplugged.
            Eject,
            /// List what the config file says again.
            Reset,
        ]
    );
}

/// The key contexts the panels declare, which a binding's context names.
pub mod context {
    pub const WORKSPACE: &str = "Workspace";
    pub const TERMINAL: &str = "Terminal";
    /// A terminal's search bar, inside `Terminal`.
    pub const TERMINAL_SEARCH: &str = "TerminalSearch";
    /// The window while its panes and groups are being edited
    /// (`workspace::ToggleEditMode`), inside `Workspace`.
    pub const EDITING: &str = "Editing";
    pub const FILES: &str = "Files";
    pub const PLACES: &str = "Places";
    pub const PREVIEW: &str = "Preview";
    /// The name being typed in a places pane's row, where `Places` does not
    /// hold.
    pub const PLACES_RENAME: &str = "PlacesRename";
    /// The window while it is a file chooser (`termfiles pick`), inside
    /// `Workspace`.
    pub const PICKING: &str = "Picking";
    /// A file pane's search bar, inside `Files`.
    pub const FILES_SEARCH: &str = "FilesSearch";
    /// The name being typed in a file pane's row, inside `Files`.
    pub const FILES_RENAME: &str = "FilesRename";
    /// The path being typed in a file pane's address bar, where `Files` does
    /// not hold.
    pub const FILES_PATH: &str = "FilesPath";
    /// While vim's keys move about a file pane (`[files] vim-keys`): on its
    /// search bar's `FilesSearch`, and on its `Files` while the bar's field
    /// does not have focus, since the keys bound there are plain
    /// characters, which the field would want.
    pub const VIM: &str = "vim";
    /// While a file pane shows a grid, beside its `Files`: the keys that go
    /// sideways mean something only there.
    pub const GRID: &str = "grid";
    /// While a file pane shows columns, beside its `Files`: the keys that go
    /// from one column to the next.
    pub const COLUMNS: &str = "columns";
}

/// An action as the command palette shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// The action's full name, as a keymap spells it.
    pub action: &'static str,
    /// What the palette lists and searches: where it acts, then what it does.
    pub title: &'static str,
}

const fn command(action: &'static str, title: &'static str) -> Command {
    Command { action, title }
}

/// Every action a user can ask for by name, in the order the palette lists
/// them. An action a keymap can bind belongs here too — a test holds the two
/// together — so whatever has a key also has a name in the palette, and
/// whatever is added later is not forgotten in it. The palette shows only the
/// ones that work where focus is.
pub const COMMANDS: &[Command] = &[
    command("workspace::NewTerminal", "Workspace: New Terminal"),
    command("workspace::NewFiles", "Workspace: New File Pane"),
    command("workspace::SaveLayout", "Workspace: Save Layout"),
    command("workspace::SaveLayoutAs", "Workspace: Save Layout As…"),
    command("workspace::ShowFileLog", "Workspace: Show File Log"),
    command("workspace::NewFileLog", "Workspace: Open File Log Pane"),
    command("workspace::NewPreview", "Workspace: New Preview Pane"),
    command("workspace::NewPlaces", "Workspace: New Places Pane"),
    command(
        "workspace::UndoFileOperation",
        "Workspace: Undo Last File Operation",
    ),
    command(
        "workspace::RedoFileOperation",
        "Workspace: Redo Last File Operation",
    ),
    command(
        "workspace::ToggleImmutable",
        "Workspace: Toggle Immutable Group",
    ),
    command("workspace::ToggleZoom", "Workspace: Toggle Zoom"),
    command("workspace::ClosePanel", "Workspace: Close Pane"),
    command("workspace::FloatPanel", "Workspace: Float Pane"),
    command("workspace::NewTerminalTab", "Workspace: New Terminal Tab"),
    command("workspace::NewFilesTab", "Workspace: New File Pane Tab"),
    command(
        "workspace::OpenLinkedTerminal",
        "Workspace: Open Linked Terminal",
    ),
    command(
        "workspace::OpenLinkedFiles",
        "Workspace: Open Linked File Pane",
    ),
    command("workspace::LinkWith", "Workspace: Link With…"),
    command("workspace::Unlink", "Workspace: Unlink Pane"),
    command("workspace::OpenPlaces", "Workspace: Open Places Pane"),
    command("workspace::SplitPane", "Workspace: Split Pane"),
    command(
        "workspace::SplitPaneInTab",
        "Workspace: Split Pane in New Tab",
    ),
    command("workspace::AttachTo", "Workspace: Attach To…"),
    command("workspace::FeedDirectory", "Workspace: Feed Directory To…"),
    command(
        "workspace::FeedCursor",
        "Workspace: Feed Entry Under Cursor To…",
    ),
    command("workspace::ShowAttachments", "Workspace: Show Attachments"),
    command("workspace::ShowFeeds", "Workspace: Show Feeds"),
    command("workspace::ChangeBarIcon", "Workspace: Change Bar Icon…"),
    command(
        "workspace::RemoveFromBar",
        "Workspace: Remove Group from Bar",
    ),
    command(
        "workspace::ToggleEditMode",
        "Workspace: Edit Panes and Groups",
    ),
    command("workspace::RenameGroup", "Workspace: Rename Group…"),
    command("workspace::HideGroup", "Workspace: Hide Group"),
    command("workspace::SwapGroupLeft", "Workspace: Swap Group Left"),
    command("workspace::SwapGroupRight", "Workspace: Swap Group Right"),
    command("workspace::SwapGroupUp", "Workspace: Swap Group Up"),
    command("workspace::SwapGroupDown", "Workspace: Swap Group Down"),
    command("workspace::WidenGroup", "Workspace: Widen Group"),
    command("workspace::NarrowGroup", "Workspace: Narrow Group"),
    command("workspace::HeightenGroup", "Workspace: Heighten Group"),
    command("workspace::ShortenGroup", "Workspace: Shorten Group"),
    command("workspace::MovePaneLeft", "Workspace: Move Pane Left"),
    command("workspace::MovePaneRight", "Workspace: Move Pane Right"),
    command("workspace::MovePaneUp", "Workspace: Move Pane Up"),
    command("workspace::MovePaneDown", "Workspace: Move Pane Down"),
    command(
        "workspace::ToggleGroupSelection",
        "Workspace: Choose or Deselect Group",
    ),
    command(
        "workspace::ClearGroupSelection",
        "Workspace: Deselect Chosen Groups",
    ),
    command(
        "workspace::EqualizeSelectedGroups",
        "Workspace: Equalize Chosen Groups",
    ),
    command(
        "workspace::SwapSelectedGroups",
        "Workspace: Swap Chosen Groups",
    ),
    command(
        "workspace::MergeSelectedGroups",
        "Workspace: Merge Chosen Groups into Group",
    ),
    command(
        "workspace::CombineSelectedGroups",
        "Workspace: Combine Chosen Groups into Tab",
    ),
    command(
        "workspace::DuplicateCombinedTab",
        "Workspace: Duplicate Combined Tab",
    ),
    command(
        "workspace::SeparateCombinedTab",
        "Workspace: Separate Combined Tab",
    ),
    command(
        "workspace::HideSelectedGroups",
        "Workspace: Hide Chosen Groups",
    ),
    command(
        "workspace::ToggleSelectedImmutable",
        "Workspace: Toggle Chosen Groups Immutable",
    ),
    command(
        "workspace::CloseSelectedGroups",
        "Workspace: Close Chosen Groups…",
    ),
    command("picker::Choose", "Picker: Choose"),
    command("picker::Cancel", "Picker: Cancel"),
    command("picker::Add", "Picker: Add to Chosen"),
    command("picker::ClearAdded", "Picker: Clear Added"),
    command("picker::OpenChosen", "Picker: Open Chosen Pane"),
    command("terminal::Copy", "Terminal: Copy"),
    command("terminal::Paste", "Terminal: Paste"),
    command("terminal::SelectAll", "Terminal: Select All"),
    command("terminal::CopyLastOutput", "Terminal: Copy Last Output"),
    command("terminal::SaveLastOutput", "Terminal: Save Last Output As…"),
    command("terminal::StopSavingOutput", "Terminal: Stop Saving Output"),
    command("terminal::Search", "Terminal: Search"),
    command("terminal::SearchLastOutput", "Terminal: Search Last Output"),
    command(
        "terminal::WidenSearch",
        "Terminal: Search the Whole Terminal",
    ),
    command(
        "terminal::ToggleSearchCase",
        "Terminal: Toggle Match Case in Search",
    ),
    command(
        "terminal::ToggleSearchRegex",
        "Terminal: Toggle Regular Expression in Search",
    ),
    command("terminal::CloseSearch", "Terminal: Close Search"),
    command("terminal::PreviousMatch", "Terminal: Go to Previous Match"),
    command("terminal::NextMatch", "Terminal: Go to Next Match"),
    command("terminal::FoldLastOutput", "Terminal: Fold Last Output"),
    command("terminal::UnfoldAll", "Terminal: Unfold All Output"),
    command(
        "terminal::ScrollToPreviousPrompt",
        "Terminal: Scroll to Previous Prompt",
    ),
    command(
        "terminal::ScrollToNextPrompt",
        "Terminal: Scroll to Next Prompt",
    ),
    command("files::SelectPrevious", "Files: Select Previous"),
    command("files::SelectNext", "Files: Select Next"),
    command("files::SelectLeft", "Files: Select Left"),
    command("files::SelectRight", "Files: Select Right"),
    command("files::ExtendSelectionUp", "Files: Extend Selection Up"),
    command("files::ExtendSelectionDown", "Files: Extend Selection Down"),
    command("files::ExtendSelectionLeft", "Files: Extend Selection Left"),
    command(
        "files::ExtendSelectionRight",
        "Files: Extend Selection Right",
    ),
    command("files::GoToTop", "Files: Go to Top"),
    command("files::GoToBottom", "Files: Go to Bottom"),
    command("files::PageUp", "Files: Page Up"),
    command("files::PageDown", "Files: Page Down"),
    command("files::HalfPageUp", "Files: Half Page Up"),
    command("files::HalfPageDown", "Files: Half Page Down"),
    command("files::ToggleSelected", "Files: Toggle Selected"),
    command("files::SelectAll", "Files: Select All"),
    command("files::ToggleHidden", "Files: Show or Hide Hidden Files"),
    command("files::ToggleGrid", "Files: Show as Grid or List"),
    command("files::ToggleColumns", "Files: Show as Columns or List"),
    command(
        "files::TogglePreviewColumn",
        "Files: Show or Hide the Preview Column",
    ),
    command("files::SortByName", "Files: Sort by Name"),
    command("files::SortBySize", "Files: Sort by Size"),
    command("files::SortByModified", "Files: Sort by Modified"),
    command(
        "files::ToggleSizeColumn",
        "Files: Show or Hide the Size Column",
    ),
    command(
        "files::ToggleModifiedColumn",
        "Files: Show or Hide the Modified Column",
    ),
    command("files::ClearSelection", "Files: Clear Selection"),
    command("files::Search", "Files: Search"),
    command("files::CloseSearch", "Files: Close Search"),
    command("files::FocusList", "Files: Focus List"),
    command("files::Open", "Files: Open"),
    command("files::OpenWith", "Files: Open With…"),
    command("files::OpenInPreview", "Files: Open in Preview"),
    command("files::OpenAsFolder", "Files: Open as Folder"),
    command("files::Compress", "Files: Compress…"),
    command("files::Extract", "Files: Extract Here"),
    command("files::EnterDirectory", "Files: Enter Directory"),
    command("files::Copy", "Files: Copy"),
    command("files::Cut", "Files: Cut"),
    command("files::Paste", "Files: Paste"),
    command("files::Trash", "Files: Move to Trash"),
    command("files::DeletePermanently", "Files: Delete Permanently"),
    command("files::Rename", "Files: Rename"),
    command("files::ConfirmRename", "Files: Confirm Rename"),
    command("files::CancelRename", "Files: Cancel Rename"),
    command("files::EditPath", "Files: Edit Path"),
    command("files::GoToPath", "Files: Go to Typed Path"),
    command("files::CancelEditPath", "Files: Cancel Editing Path"),
    command("files::Create", "Files: New File or Folder"),
    command("files::GoToParent", "Files: Go to Parent Directory"),
    command("files::GoHome", "Files: Go to Home Directory"),
    command("preview::TogglePlay", "Preview: Play or Pause"),
    command("preview::SeekBack", "Preview: Back 5 Seconds"),
    command("preview::SeekForward", "Preview: Forward 5 Seconds"),
    command("preview::ToggleMute", "Preview: Mute or Unmute"),
    command("places::SelectPrevious", "Places: Select Previous"),
    command("places::SelectNext", "Places: Select Next"),
    command("places::GoToTop", "Places: Go to Top"),
    command("places::GoToBottom", "Places: Go to Bottom"),
    command("places::Open", "Places: Open"),
    command("places::MoveUp", "Places: Move Up"),
    command("places::MoveDown", "Places: Move Down"),
    command("places::Rename", "Places: Rename"),
    command("places::ConfirmRename", "Places: Confirm Rename"),
    command("places::CancelRename", "Places: Cancel Rename"),
    command("places::ChangeIcon", "Places: Change Icon…"),
    command("places::Remove", "Places: Remove from Places"),
    command("places::Eject", "Places: Eject Drive"),
    command("places::Reset", "Places: Reset"),
];
