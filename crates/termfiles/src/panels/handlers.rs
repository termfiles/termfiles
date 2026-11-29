//! The actions the workspace handles, each wired to what does it: a key's,
//! a menu's, a button's, the palette's or a message's (see
//! [`crate::actions::workspace`]). A target an action names (a pane, a
//! group) is found here, before what it does is asked (see
//! [`super::targets`]).

use gpui::{Context, Div, InteractiveElement};

use crate::actions::workspace::{
    AttachTo, ChangeBarIcon, ClosePanel, FloatPanel, GroupTarget, NewFileLog, NewFiles, NewFilesIn,
    NewFilesTab, NewTerminal, NewTerminalIn, NewTerminalTab, OpenCommandPalette, OpenLinkedFiles,
    OpenLinkedTerminal, RedoFileOperation, RemoveFromBar, RunSteps, SaveLayout, SaveLayoutAs,
    SendMovesTo, ShowFileLog, SplitPane, ToggleGroup, ToggleImmutable, ToggleImmutableGroup,
    UndoFileOperation,
};

use super::panel::PanelKind;
use super::prompts::PickFor;
use super::workspace::Workspace;

/// The workspace's actions, handled on its element.
pub(super) trait WorkspaceActions {
    fn workspace_actions(self, cx: &mut Context<Workspace>) -> Self;
}

impl WorkspaceActions for Div {
    fn workspace_actions(self, cx: &mut Context<Workspace>) -> Self {
        self.on_action(
            cx.listener(|workspace, _: &OpenCommandPalette, window, cx| {
                workspace.toggle_palette(window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, _: &NewTerminal, window, cx| {
            workspace.open_new(PanelKind::Terminal, None, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &SaveLayout, _window, cx| {
            let _ = workspace.save_layout(cx);
        }))
        .on_action(cx.listener(|workspace, _: &SaveLayoutAs, window, cx| {
            workspace.ask_layout_name(window, cx);
        }))
        .on_action(
            cx.listener(|workspace, action: &ChangeBarIcon, window, cx| {
                if let Some(node) = workspace.group_target(&action.0, window, cx) {
                    workspace.ask_bar_icon(node, window, cx);
                }
            }),
        )
        .on_action(cx.listener(|workspace, _: &ToggleImmutable, window, cx| {
            if let Some(node) = workspace.group_target(&GroupTarget::Focused, window, cx) {
                workspace.toggle_immutable(node, cx);
            }
        }))
        .on_action(
            cx.listener(|workspace, action: &ToggleImmutableGroup, window, cx| {
                if let Some(node) = workspace.group_target(&action.0, window, cx) {
                    workspace.toggle_immutable(node, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|workspace, action: &RemoveFromBar, window, cx| {
                if let Some(node) = workspace.group_target(&action.0, window, cx) {
                    workspace.remove_from_bar(node, window, cx);
                }
            }),
        )
        .on_action(cx.listener(|workspace, _: &ShowFileLog, window, cx| {
            workspace.show_file_log(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NewFileLog, window, cx| {
            workspace.open_new(PanelKind::FileLog, None, window, cx);
        }))
        .on_action(
            cx.listener(|workspace, _: &UndoFileOperation, _window, cx| {
                workspace.undo_last(cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &RedoFileOperation, _window, cx| {
                workspace.redo_last(cx);
            }),
        )
        .on_action(cx.listener(|workspace, _: &NewFiles, window, cx| {
            workspace.open_new(PanelKind::Files, None, window, cx);
        }))
        .on_action(
            cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                workspace.open_tab(PanelKind::Terminal, &action.0, window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
            workspace.open_tab(PanelKind::Files, &action.0, window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &ClosePanel, window, cx| {
            if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                workspace.remove_panel(panel, window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, action: &FloatPanel, window, cx| {
            if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                workspace.float_panel(panel, window, cx);
            }
        }))
        .on_action(
            cx.listener(|workspace, action: &OpenLinkedFiles, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.open_linked(PanelKind::Files, panel, window, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|workspace, action: &OpenLinkedTerminal, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.open_linked(PanelKind::Terminal, panel, window, cx);
                }
            }),
        )
        .on_action(cx.listener(|workspace, action: &AttachTo, window, cx| {
            if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                workspace.ask_panel_pick(PickFor::Attach, panel, window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, action: &SendMovesTo, window, cx| {
            if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                workspace.ask_panel_pick(PickFor::Send, panel, window, cx);
            }
        }))
        .on_action(
            cx.listener(|workspace, action: &NewTerminalIn, window, cx| {
                workspace.open_in_group(&action.group, PanelKind::Terminal, window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, action: &NewFilesIn, window, cx| {
            workspace.open_in_group(&action.group, PanelKind::Files, window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &ToggleGroup, window, cx| {
            workspace.toggle_group(&action.group, window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &RunSteps, window, cx| {
            workspace.run_steps(action.0.iter().cloned().collect(), window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &SplitPane, window, cx| {
            if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                workspace.split(panel, window, cx);
            }
        }))
    }
}
