//! Layout files (see `termfiles_protocol::layout` for the layout itself):
//! finding one by name or path, listing them, writing one back; and the
//! command line's paths checked against a layout.

mod files;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use termfiles_protocol::layout::{ArgKind, BUILTIN, Layout, Pane, PaneDir, Source};

use crate::settings;

pub use files::{layouts_dir, list, path_for_name, resolve, write};

/// Check the command line's `paths` (absolute, each there) against the
/// layout's `args`: no more of them than it names, each of the kind its
/// entry names, and every `dir` naming one either given or with a
/// `default-dir` beside. The error says which path, or which pane, and
/// why. The layout itself is left as written: the panes take their paths
/// as they are built (see [`PaneDir::start`], [`StartPath::resolve`](termfiles_protocol::layout::StartPath::resolve)).
///
/// A layout with no `args` takes one path at most, which every pane
/// without a `dir` starts in (see [`Node::start_in`](termfiles_protocol::layout::Node::start_in)).
pub fn check_args(layout: &Layout, paths: &[PathBuf]) -> Result<(), String> {
    if layout.args.is_empty() {
        if paths.len() > 1 {
            return Err(format!(
                "this layout names no `args`, so it takes one path, not {}",
                paths.len()
            ));
        }
        return Ok(());
    }
    if paths.len() > layout.args.len() {
        let kinds: Vec<&str> = layout.args.iter().map(|kind| kind.key()).collect();
        return Err(format!(
            "this layout takes {} path{} ({}), not {}",
            layout.args.len(),
            if layout.args.len() == 1 { "" } else { "s" },
            kinds.join(", "),
            paths.len()
        ));
    }
    for (ix, (path, kind)) in paths.iter().zip(&layout.args).enumerate() {
        let fits = match kind {
            ArgKind::Dir => path.is_dir(),
            ArgKind::File => path.exists() && !path.is_dir(),
            ArgKind::Path => path.exists(),
        };
        if !fits {
            let wanted = match kind {
                ArgKind::Dir => "a folder",
                ArgKind::File => "a file",
                ArgKind::Path => "a file or a folder",
            };
            return Err(format!(
                "`$args.{ix}` ({}) is not {wanted}, as this layout's `args[{ix}]` says",
                path.display()
            ));
        }
    }
    layout
        .root
        .each_tab("root", &mut |tab, at| match &tab.pane {
            Pane::Files {
                dir: PaneDir::Arg(arg),
                ..
            }
            | Pane::Terminal {
                dir: PaneDir::Arg(arg),
                ..
            } if arg.fixed && arg.fallback.is_none() && arg.arg >= paths.len() => Err(format!(
                "`{at}.dir` is \"$args.{}\", which was not given, and there is no \
             `default-dir` beside it to start in",
                arg.arg
            )),
            _ => Ok(()),
        })
}
