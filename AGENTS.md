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
nix develop -c cargo test -p termfiles picker   # the tests matching a name
nix develop -c cargo doc --workspace --no-deps --document-private-items
nix build                                       # the package; runs no tests
```

A change is done when formatting, clippy and the tests are clean, and the
docs build without warnings. The one warning to expect is cargo's about
`nix v0.28.0` and future Rust versions.

`nix build` sees only files git knows: `git add --intent-to-add` a new one
first, or the build fails on a missing module. Python and jq are not in the
dev shell.

To use the flake from a Nix expression (for example, trying the Home
Manager module), name it `builtins.getFlake "git+file:///path/to/termfiles"`.
A bare path copies the whole directory into the store, the ignored `target/`
(gigabytes) with it, again for every change, which fills the disk.

## Where things are

- `crates/termfiles-terminal`: a terminal pane (pty, emulator, drawing).
- `crates/termfiles-files`: a file pane (listing, selection, file
  operations, trash).
- `crates/termfiles-preview`: a preview pane (reading what a file holds,
  drawing it).
- `crates/termfiles`: the app. None of the crates above knows of the dock.
  - `panels.rs` maps `panels/`, the window and everything in it.
  - `actions.rs`, `keymap.rs`: actions, the palette's commands, built-in keys.
  - `settings/`, `layout/`: the config file and layout files.
  - `archives/`: archives mounted as folders.
- `shell/`: the shell integration scripts, built into the binary, and the
  file chooser portal's wrapper.
- `nix/`: the flake's `lib`, making checked config and layout files, and
  its Home Manager module, `programs.termfiles`.

A **pane** is what is shown; a **panel** is a pane made dockable. The code
keeps the two apart, while the UI and the README say "pane" for both. A new
kind of panel starts at the top of `panels/panel.rs`.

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

- The window's tests are in `crates/termfiles/src/panels/tests/`, with what
  they share in `support.rs`.
- Run programs through `test_programs` (`TERMFILES_TEST_*`), never from
  `/bin`.
- Never touch the user's real trash: point it at a scratch directory with
  `termfiles_files::use_trash_on_this_thread`, and back with `None`.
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
- The subject is a plain imperative sentence saying what changes for the
  user or the code ("Undo and redo the last file operation by a key"), with
  no prefix. The body says what was so before, what is so now, and why.
