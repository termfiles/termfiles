//! The actions the workspace handles, each wired to what does it: a key's,
//! a menu's, a button's, the palette's or a message's (see
//! [`crate::actions::workspace`]). A target an action names (a pane, a
//! group) is found here, before what it does is asked (see
//! [`super::targets`]).

use gpui::{Action, Axis, Context, Div, EntityId, InteractiveElement, Window};
use gpui_kit::component::dock::NodeId;

use crate::actions::workspace::{
    AttachTo, ChangeBarIcon, ClearGroupSelection, ClosePanel, CloseSelectedGroups,
    CombineSelectedGroups, DuplicateCombinedTab, EqualizeSelectedGroups, FeedCursor, FeedDirectory,
    FloatPanel, GroupTarget, HeightenGroup, HideGroup, HideSelectedGroups, LinkWith,
    MergeSelectedGroups, MovePaneDown, MovePaneLeft, MovePaneRight, MovePaneUp, NarrowGroup,
    NewFileLog, NewFiles, NewFilesIn, NewFilesTab, NewPlaces, NewPreview, NewTerminal,
    NewTerminalIn, NewTerminalTab, OpenCommandPalette, OpenLinkedFiles, OpenLinkedTerminal,
    OpenPlaces, PaneTarget, RedoFileOperation, RemoveFromBar, RenameGroup, RunSteps, SaveLayout,
    SaveLayoutAs, SeparateCombinedTab, ShortenGroup, ShowAttachments, ShowFeeds, ShowFileLog,
    SplitPane, SplitPaneInTab, SwapGroupDown, SwapGroupLeft, SwapGroupRight, SwapGroupUp,
    SwapSelectedGroups, ToggleEditMode, ToggleGroup, ToggleGroupSelection, ToggleImmutable,
    ToggleImmutableGroup, ToggleSelectedImmutable, ToggleZoom, ToggleZoomGroup, UndoFileOperation,
    Unlink, WidenGroup,
};

use super::editing::Direction;
use super::feeds::Feed;
use super::opening::SplitTo;
use super::pane_cards::Relation;
use super::panel::PaneKind;
use super::prompts::PickFor;
use super::workspace::Workspace;

/// What an action that names a group or a pane does to it, once found.
type OnGroup = fn(&mut Workspace, NodeId, &mut Window, &mut Context<Workspace>);
type OnPane = fn(&mut Workspace, EntityId, &mut Window, &mut Context<Workspace>);

/// The workspace's actions, handled on its element.
pub trait WorkspaceActions: Sized {
    fn workspace_actions(self, cx: &mut Context<Workspace>) -> Self;

    /// The actions that edit the window's groups and panes (see
    /// [`super::editing`]) or act on the groups chosen there (see
    /// [`super::selection`]).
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

impl WorkspaceActions for Div {
    fn workspace_actions(self, cx: &mut Context<Workspace>) -> Self {
        self.on_action(
            cx.listener(|workspace, _: &OpenCommandPalette, window, cx| {
                workspace.toggle_palette(window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, _: &NewTerminal, window, cx| {
            workspace.open_new(PaneKind::Terminal, None, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &SaveLayout, _window, cx| {
            let _ = workspace.save_layout(cx);
        }))
        .on_action(cx.listener(|workspace, _: &SaveLayoutAs, window, cx| {
            workspace.ask_layout_name(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &ToggleImmutable, window, cx| {
            if let Some(node) = workspace.group_target(&GroupTarget::Focused, window, cx) {
                workspace.toggle_immutable(node, cx);
            }
        }))
        .on_action(cx.listener(|workspace, _: &ToggleZoom, window, cx| {
            if let Some(node) = workspace.group_target(&GroupTarget::Focused, window, cx) {
                workspace.toggle_zoom(node, window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, _: &ShowFileLog, window, cx| {
            workspace.show_file_log(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NewFileLog, window, cx| {
            workspace.open_new(PaneKind::FileLog, None, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NewPreview, window, cx| {
            workspace.open_new(PaneKind::Preview, None, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NewPlaces, window, cx| {
            workspace.open_new(PaneKind::Places, None, window, cx);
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
            workspace.open_new(PaneKind::Files, None, window, cx);
        }))
        .on_action(
            cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                workspace.open_tab(PaneKind::Terminal, &action.0, window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
            workspace.open_tab(PaneKind::Files, &action.0, window, cx);
        }))
        .on_action(
            cx.listener(|workspace, action: &NewTerminalIn, window, cx| {
                workspace.open_in_group(&action.group, PaneKind::Terminal, window, cx);
            }),
        )
        .on_action(cx.listener(|workspace, action: &NewFilesIn, window, cx| {
            workspace.open_in_group(&action.group, PaneKind::Files, window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &ToggleGroup, window, cx| {
            workspace.toggle_group(&action.group, window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &RunSteps, window, cx| {
            workspace.run_steps(action.0.iter().cloned().collect(), window, cx);
        }))
        .on_group(
            |action: &ChangeBarIcon| &action.0,
            |workspace, node, window, cx| workspace.ask_bar_icon(node, window, cx),
            cx,
        )
        .on_group(
            |action: &ToggleImmutableGroup| &action.0,
            |workspace, node, _window, cx| workspace.toggle_immutable(node, cx),
            cx,
        )
        .on_group(
            |action: &ToggleZoomGroup| &action.0,
            |workspace, node, window, cx| workspace.toggle_zoom(node, window, cx),
            cx,
        )
        .on_group(
            |action: &RemoveFromBar| &action.0,
            |workspace, node, window, cx| workspace.remove_from_bar(node, window, cx),
            cx,
        )
        .on_pane(
            |action: &ClosePanel| &action.0,
            |workspace, panel, window, cx| workspace.remove_panel(panel, window, cx),
            cx,
        )
        .on_pane(
            |action: &FloatPanel| &action.0,
            |workspace, panel, window, cx| workspace.float_panel(panel, window, cx),
            cx,
        )
        .on_pane(
            |action: &SplitPane| &action.0,
            |workspace, panel, window, cx| workspace.split(panel, SplitTo::Beside, window, cx),
            cx,
        )
        .on_pane(
            |action: &SplitPaneInTab| &action.0,
            |workspace, panel, window, cx| workspace.split(panel, SplitTo::Tab, window, cx),
            cx,
        )
        .on_pane(
            |action: &OpenLinkedFiles| &action.0,
            |workspace, panel, window, cx| {
                workspace.open_linked(PaneKind::Files, panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &OpenLinkedTerminal| &action.0,
            |workspace, panel, window, cx| {
                workspace.open_linked(PaneKind::Terminal, panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &LinkWith| &action.0,
            |workspace, panel, window, cx| {
                workspace.ask_panel_pick(PickFor::Link, panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &Unlink| &action.0,
            |workspace, panel, _window, cx| workspace.unlink(panel, cx),
            cx,
        )
        .on_pane(
            |action: &OpenPlaces| &action.0,
            |workspace, panel, window, cx| workspace.open_places(panel, window, cx),
            cx,
        )
        .on_pane(
            |action: &AttachTo| &action.0,
            |workspace, panel, window, cx| {
                workspace.ask_panel_pick(PickFor::Attach, panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &FeedDirectory| &action.0,
            |workspace, panel, window, cx| {
                workspace.ask_panel_pick(PickFor::Feed(Feed::Dir), panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &FeedCursor| &action.0,
            |workspace, panel, window, cx| {
                workspace.ask_panel_pick(PickFor::Feed(Feed::Cursor), panel, window, cx)
            },
            cx,
        )
        .on_pane(
            |action: &ShowFeeds| &action.0,
            |workspace, panel, _window, cx| workspace.toggle_cards(Relation::Feeds, panel, cx),
            cx,
        )
        .on_pane(
            |action: &ShowAttachments| &action.0,
            |workspace, panel, _window, cx| {
                workspace.toggle_cards(Relation::Attachments, panel, cx)
            },
            cx,
        )
        .edit_actions(cx)
    }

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
            cx.listener(|workspace, _: &CombineSelectedGroups, window, cx| {
                workspace.combine_selected(window, cx);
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
            |action: &SeparateCombinedTab| &action.0,
            |workspace, node, window, cx| workspace.separate_combined(node, window, cx),
            cx,
        )
        .on_group(
            |action: &DuplicateCombinedTab| &action.0,
            |workspace, node, window, cx| workspace.duplicate_combined(node, window, cx),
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
