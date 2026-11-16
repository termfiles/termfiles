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
    use gpui::{Action, EntityId, actions};

    actions!(workspace, [NewTerminal, NewFiles]);

    // The title-bar buttons name the pane they were pressed on. That is
    // nothing a key can say, so these are not built from a keymap (`no_json`).

    /// Close one pane.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct ClosePanel(pub EntityId);

    /// Pop one pane out of the dock so it floats over the others.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct FloatPanel(pub EntityId);

    /// Open another terminal as a tab in the group of the pane that asked.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewTerminalTab(pub EntityId);

    /// Open another file pane as a tab in the group of the pane that asked.
    #[derive(Clone, PartialEq, Action)]
    #[action(namespace = workspace, no_json)]
    pub struct NewFilesTab(pub EntityId);
}

/// Actions on the focused terminal, bound in the `Terminal` context.
pub mod terminal {
    use gpui::actions;

    actions!(terminal, [Copy, Paste, SelectAll]);
}

/// Actions on the focused file pane, bound in the `Files` context.
pub mod files {
    use gpui::actions;

    actions!(
        files,
        [
            /// Move the selection up one entry.
            SelectPrevious,
            /// Move the selection down one entry.
            SelectNext,
            /// Enter the selected directory, or open the selected file.
            Open,
            /// Go to the parent directory.
            GoToParent,
            /// Go to the home directory.
            GoHome,
        ]
    );
}

/// The key contexts the panes declare, which a binding's context names.
pub mod context {
    pub const WORKSPACE: &str = "Workspace";
    pub const TERMINAL: &str = "Terminal";
    pub const FILES: &str = "Files";
}
