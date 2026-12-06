//! The actions the workspace handles, each wired to what does it: a key's,
//! a menu's, a button's, the palette's or a message's (see
//! [`crate::actions::workspace`]). A target an action names (a pane, a
//! group) is found here, before what it does is asked (see
//! [`super::targets`]).

use gpui::{Action, Axis, Context, Div, EntityId, InteractiveElement, Window};
use gpui_kit::component::dock::NodeId;

use crate::actions::workspace::{
    AttachTo, ChangeBarIcon, ClearGroupSelection, ClosePanel, CloseSelectedGroups,
    EqualizeSelectedGroups, FloatPanel, GroupTarget, HeightenGroup, HideGroup, HideSelectedGroups,
    MergeSelectedGroups, MovePaneDown, MovePaneLeft, MovePaneRight, MovePaneUp, NarrowGroup,
    NewFileLog, NewFiles, NewFilesIn, NewFilesTab, NewTerminal, NewTerminalIn, NewTerminalTab,
    OpenCommandPalette, OpenLinkedFiles, OpenLinkedTerminal, PaneTarget, RedoFileOperation,
    RemoveFromBar, RenameGroup, RunSteps, SaveLayout, SaveLayoutAs, SendMovesTo, ShortenGroup,
    ShowFileLog, SplitPane, SwapGroupDown, SwapGroupLeft, SwapGroupRight, SwapGroupUp,
    SwapSelectedGroups, ToggleEditMode, ToggleGroup, ToggleGroupSelection, ToggleImmutable,
    ToggleImmutableGroup, ToggleSelectedImmutable, UndoFileOperation, WidenGroup,
};

use super::editing::Direction;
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
        .edit_actions(cx)
    }
}

/// What an action that edits the window does, to the group or the pane it
/// names, once found.
type OnGroup = fn(&mut Workspace, NodeId, &mut Window, &mut Context<Workspace>);
type OnPane = fn(&mut Workspace, EntityId, &mut Window, &mut Context<Workspace>);

/// The actions that edit the window's groups and panes (see
/// [`super::editing`]).
trait EditActions: Sized {
    fn edit_actions(self, cx: &mut Context<Workspace>) -> Self;

    /// Handle `A`, run on the group `target` names in it.
    fn on_group<A: Action>(
        self,
        target: fn(&A) -> &GroupTarget,
        run: OnGroup,
        cx: &mut Context<Workspace>,
    ) -> Self;

    /// Handle `A`, run on the pane `target` names in it.
    fn on_pane<A: Action>(
        self,
        target: fn(&A) -> &PaneTarget,
        run: OnPane,
        cx: &mut Context<Workspace>,
    ) -> Self;
}

impl EditActions for Div {
    fn edit_actions(self, cx: &mut Context<Workspace>) -> Self {
        use Direction::{Down, Left, Right, Up};
        self.on_action(cx.listener(|workspace, _: &ToggleEditMode, _window, cx| {
            workspace.toggle_edit_mode(cx);
        }))
        .on_action(
            cx.listener(|workspace, _: &ClearGroupSelection, _window, cx| {
                workspace.clear_selection(cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &EqualizeSelectedGroups, window, cx| {
                workspace.equalize_selected(window, cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &SwapSelectedGroups, window, cx| {
                workspace.swap_selected(window, cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &HideSelectedGroups, window, cx| {
                workspace.hide_selected(window, cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &ToggleSelectedImmutable, _window, cx| {
                workspace.toggle_selected_immutable(cx);
            }),
        )
        .on_action(
            cx.listener(|workspace, _: &CloseSelectedGroups, window, cx| {
                workspace.ask_close_selected(window, cx);
            }),
        )
        .on_group(
            |action: &ToggleGroupSelection| &action.0,
            |workspace, node, _window, cx| workspace.toggle_selected(node, cx),
            cx,
        )
        .on_group(
            |action: &MergeSelectedGroups| &action.0,
            |workspace, node, window, cx| workspace.merge_selected_into(node, window, cx),
            cx,
        )
        .on_group(
            |action: &RenameGroup| &action.0,
            |workspace, node, window, cx| workspace.ask_group_name(node, window, cx),
            cx,
        )
        .on_group(
            |action: &HideGroup| &action.0,
            |workspace, node, window, cx| workspace.hide_group(node, window, cx),
            cx,
        )
        .on_group(
            |action: &SwapGroupLeft| &action.0,
            |workspace, node, window, cx| workspace.swap_group(node, Left, window, cx),
            cx,
        )
        .on_group(
            |action: &SwapGroupRight| &action.0,
            |workspace, node, window, cx| workspace.swap_group(node, Right, window, cx),
            cx,
        )
        .on_group(
            |action: &SwapGroupUp| &action.0,
            |workspace, node, window, cx| workspace.swap_group(node, Up, window, cx),
            cx,
        )
        .on_group(
            |action: &SwapGroupDown| &action.0,
            |workspace, node, window, cx| workspace.swap_group(node, Down, window, cx),
            cx,
        )
        .on_group(
            |action: &WidenGroup| &action.0,
            |workspace, node, window, cx| {
                workspace.resize_group(node, Axis::Horizontal, true, window, cx)
            },
            cx,
        )
        .on_group(
            |action: &NarrowGroup| &action.0,
            |workspace, node, window, cx| {
                workspace.resize_group(node, Axis::Horizontal, false, window, cx)
            },
            cx,
        )
        .on_group(
            |action: &HeightenGroup| &action.0,
            |workspace, node, window, cx| {
                workspace.resize_group(node, Axis::Vertical, true, window, cx)
            },
            cx,
        )
        .on_group(
            |action: &ShortenGroup| &action.0,
            |workspace, node, window, cx| {
                workspace.resize_group(node, Axis::Vertical, false, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &MovePaneLeft| &action.0,
            |workspace, panel, window, cx| workspace.move_pane(panel, Left, window, cx),
            cx,
        )
        .on_pane(
            |action: &MovePaneRight| &action.0,
            |workspace, panel, window, cx| workspace.move_pane(panel, Right, window, cx),
            cx,
        )
        .on_pane(
            |action: &MovePaneUp| &action.0,
            |workspace, panel, window, cx| workspace.move_pane(panel, Up, window, cx),
            cx,
        )
        .on_pane(
            |action: &MovePaneDown| &action.0,
            |workspace, panel, window, cx| workspace.move_pane(panel, Down, window, cx),
            cx,
        )
    }

    fn on_group<A: Action>(
        self,
        target: fn(&A) -> &GroupTarget,
        run: OnGroup,
        cx: &mut Context<Workspace>,
    ) -> Self {
        self.on_action(cx.listener(move |workspace, action: &A, window, cx| {
            if let Some(node) = workspace.group_target(target(action), window, cx) {
                run(workspace, node, window, cx);
            }
        }))
    }

    fn on_pane<A: Action>(
        self,
        target: fn(&A) -> &PaneTarget,
        run: OnPane,
        cx: &mut Context<Workspace>,
    ) -> Self {
        self.on_action(cx.listener(move |workspace, action: &A, window, cx| {
            if let Some(panel) = workspace.pane_target(target(action), window, cx) {
                run(workspace, panel, window, cx);
            }
        }))
    }
}
