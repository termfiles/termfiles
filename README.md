# termfiles

A file manager with a terminal built into it.

The window is a dock of panes, each either a directory listing or a terminal.
Panes can be split, stacked into tabs, popped out to float, and docked back.
The terminal emulator is Ghostty's VT engine ([libghostty-vt]); termfiles
supplies the process, the layout and the drawing, through [gpui].

[libghostty-vt]: https://crates.io/crates/libghostty-vt
[gpui]: https://crates.io/crates/gpui-pre

## Building

The build needs the libraries in the Nix dev shell (fontconfig, Wayland, X11,
and pkg-config to find them):

```sh
nix develop          # or let direnv load it: the repo has an .envrc
cargo run
```

`nix build` builds the `termfiles` package.

## Keys and mouse

| Input | Does |
|---|---|
| Ctrl+Shift+T | Open a terminal |
| Ctrl+Shift+F | Open a file pane |
| Ctrl+Shift+C | Copy the terminal's selection |
| Ctrl+Shift+V | Paste into the terminal |
| Ctrl+Shift+A | Select everything in the terminal, scrollback included |
| `+` on a pane's title bar | Open a terminal or file pane as a tab beside it |
| ⇱ / × on a title bar | Float the pane / close it |
| Shift+drag a floating pane's title bar onto the dock | Dock it there |

In a terminal:

- Drag selects text; a double click selects a word, a triple click a line.
  A finished selection is also put on the primary selection.
- Middle click pastes the primary selection.
- Right click opens a menu with Copy, Paste and Select All.
- The wheel scrolls the scrollback.
- When the program running in the terminal asks for the mouse (vim, htop,
  less, tmux, ...), clicks, drags and the wheel go to it instead. Hold Shift
  to select text anyway.

In a file pane: arrow keys move, Enter opens a directory, Backspace goes to
the parent, Home goes to the home directory.

## Known limitations

### Terminal

- **Shift+click never reaches the program.** While a program tracks the
  mouse, Shift always makes the terminal select text instead, as in xterm.
  Programs that bind Shift+click themselves (a Neovim `<S-LeftMouse>`
  mapping, Emacs `S-mouse` bindings) do not get it. The standard way for a
  program to ask for Shift events, XTSHIFTESCAPE (`CSI > 1 s`), is not
  exposed by libghostty-vt 0.2.2.
- **No context menu while a program tracks the mouse.** The right button
  goes to the program then, and the menu is not offered at all — Shift does
  not bring it back, since the menu opens before the terminal sees the
  click. Use the key bindings instead.
- **A drag stops at the pane's edge.** Mouse moves are only delivered while
  the pointer is over the pane, so a selection or a reported drag does not
  follow the pointer outside it (the release is still caught). Selecting does
  not scroll when the pointer reaches the top or bottom.
- **`$SHELL` has to be an interactive shell.** A new terminal runs `$SHELL`
  (falling back to `/bin/sh`). If it points at a bash built without readline,
  such as the one a Nix dev shell names, the prompt's `\[ \]` markers
  (starship's, for one) are printed as text. This can happen without
  noticing: a Nix dev shell exports a lowercase `shell` variable, and a shell
  whose environment is case-insensitive (nushell) loads it as `SHELL` when
  direnv applies the dev shell.
- **An exited child is not reaped.** A shell that ignores SIGHUP can linger
  as a zombie after its pane closes.
- The cursor does not blink, and the colors are built in rather than read from
  a configuration.

### File pane

- Opening a file (rather than a directory) is not implemented yet.
- The listing does not refresh when the directory changes on disk.

### Layout

- The layout is not saved between runs.
