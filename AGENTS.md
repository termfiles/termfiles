# Working on termfiles

For coding agents. What termfiles does, and every setting and key, is in
[README.md](README.md); how a part works is in its module's `//!` comment,
which is worth reading before changing it.

## Commands

Everything runs in the Nix dev shell, which has the toolchain, the libraries
and the programs the tests use:

```sh
nix develop -c cargo fmt --all
nix develop -c cargo clippy --workspace --all-targets
nix develop -c cargo test --workspace
nix develop -c cargo test -p termfiles-tests picker   # the window's tests matching a name
nix develop -c cargo doc --workspace --no-deps --document-private-items
nix build                                       # the package; runs no tests
```

A change is done when formatting, clippy and the tests are clean, and the
docs build without warnings. The one warning to expect is cargo's about
`nix v0.28.0` and future Rust versions.

What someone may do without is a Cargo feature of `termfiles`, on by default
(README, "Leaving features out"). The commands above build with all of them, so
after changing what one covers, check without it too: `cargo clippy` and
`cargo test` with `-p termfiles-preview-core --no-default-features`.

`nix build` sees only files git knows: `git add --intent-to-add` a new one
first, or the build fails on a missing module. Python and jq are not in the
dev shell.

To use the flake from a Nix expression (for example, trying the Home
Manager module), name it `builtins.getFlake "git+file:///path/to/termfiles"`.
A bare path copies the whole directory into the store, the ignored `target/`
(gigabytes) with it, again for every change, which fills the disk.

## Where things are

The app, and each kind of pane, is split into crates (see "How the crates are
split" below):

- `crates/termfiles`: the app: the `termfiles` binary, and a library with
  what it opens the window by (`app.rs`), reads its command line by and
  checks files by.
  - `protocol/`, `core/`, `ui/`: `termfiles-protocol`, `termfiles-core`,
    `termfiles-ui`.
  - `window-tests/`: `termfiles-tests`, the window's tests.
  - In the UI, `panels.rs` maps `panels/`, the window and everything in
    it: a module for each part, and a folder for each with parts of its
    own (`dock/` the dock and its groups, `file_log/` the log and its pane,
    `picker/` the file chooser and its pane of chosen files).
    `actions.rs`, `keymap.rs` hold actions, the palette's commands and
    built-in keys.
  - The protocol's `settings/`, `layout/` are what the config file and a
    layout file say, and read and check their text; the core's
    `settings.rs`, `layout/` find those files, read them and write a
    layout back. The core's `archives/` mounts archives as folders.
- `crates/panes/terminal`: a terminal pane (pty, emulator, drawing).
- `crates/panes/files`: a file pane (listing, selection, file operations,
  trash).
- `crates/panes/preview`: a preview pane (reading what a file holds,
  drawing it).
- `crates/panes/file-log`, `crates/panes/chosen`: the file log and the
  pane of files chosen for a file chooser. Neither has a joining crate: the
  app's core holds what they show, and the app's UI makes them.
- None of the panes' crates knows of the app or the dock.
- `crates/jobs`: a core's work off the UI thread, and running it.
- `shell/`: the shell integration scripts, built into the binary, and the
  file chooser portal's wrapper.
- `nix/`: the flake's `lib`, making checked config and layout files, and
  its Home Manager module, `programs.termfiles`.

A **pane** is what is shown; a **panel** is a pane made dockable. The code
keeps the two apart, while the UI and the README say "pane" for both. A new
kind of panel starts at the top of `panels/panel.rs` in `termfiles-ui`.
What each kind takes when something is dropped on it is in `panels/drops.rs`.

## How the crates are split

The app and each kind of pane are up to four crates, each of one **kind**,
told by its name:

| Kind | Name | Holds | May use |
|---|---|---|---|
| protocol | `…-protocol` | The types the other three share: the **commands** a UI sends, the **state** it draws, the **events** it is told of. No I/O, no gpui. | other protocols |
| core | `…-core` | The work: state, and every read and change of the file system, process and socket. No gpui. | protocols, other cores |
| ui | `…-ui` | Drawing and input, with gpui. Reads files only to draw them (an image, an icon, a font). | protocols, other UIs |
| joining | no suffix | Makes a core and a UI and connects them. | everything but tests |
| tests | `…-tests` | The window's tests, which need a UI's insides and a core at once. Nothing uses it. | everything |

A crate uses crates of its own kind and protocols, never a crate of
another kind: a UI never calls a core, and a core never knows the UI.
`crates/termfiles/tests/crate_kinds.rs` checks it; each UI's
`clippy.toml` refuses the calls that change files or run programs.

How a UI and a core talk:

- A UI keeps a copy of the state it draws. A user's input, after gpui has
  made it an action, becomes a **command** (`Command`, in the protocol),
  which the UI hands to the core through a function the joining crate gave
  it. What comes back is an **update**: the new state, and events for
  others (the cursor moved, say). Handing a command is a plain call, done
  before the handler returns, so nothing waits a frame.
- gpui's actions stay in the UI, with their names: they are the users'
  keymaps (see "Code"). The UI turns each into a command.
- What a core does off the UI thread (reading a folder, copying) it
  queues as a **job** (`termfiles-jobs-core`): a blocking function, which
  the joining crate runs on gpui's executor (`termfiles-jobs`), handing
  its result back to the core and the update to the UI. A core makes no
  threads of its own: gpui's tests run its executor in an order they
  decide, and fail on a thread that wakes the UI at a moment they do not.
- A core gives each such request a number, and drops a result that comes
  back for a request since replaced (a folder left before its listing
  arrived).
- A core keeps its decisions apart from its I/O: what a command changes is
  worked out by code that reads and writes nothing, and tested without a
  disk.
- What is only seen belongs to the UI and never goes to the core: a scroll
  position, a hover, a drag on its way, a name being typed. What is
  decided (the cursor, the selection, the folder, the filter) belongs to
  the core.
- The app's UI makes panes through functions the app's joining crate
  registers (`PaneMakers`), since it may not use the panes' joining
  crates.
- The app's core, unlike a pane's, answers each command by itself: the UI
  asks with `work::Core::ask`, and the answer comes back to the asker. A
  quick command is asked from the UI thread; one that may block (copying,
  compressing, mounting) from gpui's background executor, so the core is
  reached from several threads and keeps its state behind locks, held only
  for a moment. It never waits for another command: where several wait for
  one mount, the UI shares the one task among them.

## Code

- Tidy first: clean up confusing names, duplication or an overgrown module
  before building a feature on it.
- Comments and docs are in plain English, and say why, or what is not
  evident from the code.
- Action names are an interface: renaming one breaks users' keymaps.
- A mistake in a config or layout file is refused, naming the key, never
  ignored.
- Prefer a Rust crate to an external program or a shared library.
- `gpui` here is `gpui-pre`, which gpui-kit pins exactly: update the two
  together, then check their entries under "Because of a library" in the
  README.
- gpui panics when an entity is read or updated while it is already being
  updated. When a panel's handler calls into the workspace, which may read
  that panel, put it off with `cx.defer_in` or `window.defer`.

## Tests

- The window's tests are in `crates/termfiles/window-tests/src/`, a file to
  each part of the window, with what they share in `support.rs`. A test of
  one module that needs neither a core nor a changed file stays in it.
- They reach the panels through the `testing` feature of `termfiles-ui`,
  which makes its `panels` and `palette` public; so what is in those is
  `pub` where another module or a test uses it, and a helper only tests use
  is `#[cfg(feature = "testing")]`. Nothing but the tests crate turns it on
  (`crate_kinds.rs` checks it), and what the app does must not depend on it.
- Run programs through `test_programs` (`TERMFILES_TEST_*`), never from
  `/bin`.
- Never touch the user's real trash: point it at a scratch directory with
  `termfiles_files_core::use_trash_on_this_thread`, and back with `None`.
- Focus events reach only an active window: call `window.activate_window()`
  in a test that depends on which pane had focus last.

## README

Update it in the same change as the behaviour it describes.

- A caveat or limitation goes under "Known limitations", in its subsection,
  and comes out once it is fixed.
- One caused by a dependency, or a workaround for it, goes under "Because of
  a library", with the crate's version and where the workaround is.
- A program or library that is not a Rust crate goes under "Programs and
  libraries outside Rust", with the crate that could replace it.

## The user's machine

- Leave the user's own configuration alone (`~/.config`, their shell's
  included).
- A layout or config for trying something goes outside
  `~/.config/termfiles`. Give its absolute path, for `--layout` or
  `--config`.

## Commits

- Commit only when asked, and never push unasked.
- History is linear, on `main`.
- The subject is `kind(place): change`, so that the log alone shows what
  changed and where: `feat(files): go to a folder by its name in the address
  bar`. The change is plain and imperative, in lower case, with no full stop,
  and names the part of the place it is in (the address bar).
  - Kinds: `feat` (something new or different for the user), `fix`, `style`
    (looks alone), `refactor` (the same behaviour), `perf`, `test`, `docs`,
    `build` (Nix, dependencies).
  - Places: a pane (`files`, `terminal`, `preview`, `file-log`, `chosen`);
    `window` (the dock, the bar, edit mode), `palette`, `layout`, `config`,
    `keymap`, `archives`, `cli`, `desktop` (D-Bus, the file chooser);
    `crates`, `nix`, `deps`. Leave it out, with its parentheses, when there
    is no one place.
- The body says what was so before, what is so now, and why.
