# termfiles

A file manager with a terminal built into it.

The window is a dock of panes, each either a directory listing or a terminal.
Panes can be split, stacked into tabs, popped out to float, and docked back.
The terminal emulator is Ghostty's VT engine ([libghostty-vt]); termfiles
supplies the process, the layout and the drawing, through [gpui].

A listing shows an icon before each name: a folder for a directory, and
for a file one by what it holds (code, an image, an archive and so on),
drawn in the name's color. The icons are [Lucide]'s, as gpui-kit ships them.

[libghostty-vt]: https://crates.io/crates/libghostty-vt
[gpui]: https://crates.io/crates/gpui-pre
[Lucide]: https://lucide.dev

## Building

The build needs the libraries in the Nix dev shell (fontconfig, Wayland, X11,
and pkg-config to find them):

```sh
nix develop          # or let direnv load it: the repo has an .envrc
cargo run
```

`nix run` builds and starts termfiles, and `nix build` builds the `termfiles`
package. The package builds the Ghostty sources libghostty-vt-sys needs from
the flake's `ghostty` input (the commit its build script pins), with their
Zig packages fetched ahead (Ghostty's `build.zig.zon.nix`), as a Nix build
has no network. The tests are not run in it; run them in the dev shell.

The package of `main`'s newest commit, for x86_64 Linux, is built by GitHub
Actions (`.github/workflows/cachix.yml`) into a binary cache, so that it need
not be compiled. `cachix use termfiles` adds the cache, or in a NixOS
configuration:

```nix
nix.settings = {
  substituters = ["https://termfiles.cachix.org"];
  trusted-public-keys = [
    "termfiles.cachix.org-1:T2YfGh9o/6IPr/O8DrOBmeKqawv/PGrd9lSlI4JR+AE="
  ];
};
```

A flake that has termfiles as an input must leave termfiles its own nixpkgs:
with `inputs.nixpkgs.follows`, the package is another one, and is compiled.

The package also installs `assets/termfiles.desktop` and the icon,
`assets/termfiles.svg`, into `share/applications` and
`share/icons/hicolor/scalable/apps`, by which a desktop lists termfiles
and finds the icon of its windows. Built without the flake, copy the two
there yourself (for example, under `~/.local/share`).

Going into archives (see [Archives](#archives)) uses archivemount, whose
path the flake builds in (`TERMFILES_ARCHIVEMOUNT`), and FUSE's
`fusermount3`, which has to be setuid; NixOS's is
`/run/wrappers/bin/fusermount3`. Built without the flake, termfiles looks
for `archivemount` on `PATH`, and without it opens an archive as a file.
Compressing uses libarchive's `bsdtar`, built in the same way
(`TERMFILES_BSDTAR`), or else found on `PATH`. So are ffmpeg's `ffmpeg` and
`ffprobe` (`TERMFILES_FFMPEG`, `TERMFILES_FFPROBE`), which play a preview's
sounds and videos.

The tests run programs the flake builds in too (`TERMFILES_TEST_*`: sh,
cat, sleep, and bash, zsh, fish and nushell for the shell scripts), so they
run the same everywhere, not on whatever the system has in `/bin`. Built
without the flake, each is looked for on `PATH`, and a shell script's test
whose shell is not there is skipped.

### Leaving features out

Some of what a preview can do takes much of the binary, and can be left out
if you do without it. Each is one of Cargo's features, and all are on unless
others are named:

| Feature | What it adds | Without it | Size |
|---|---|---|---|
| `highlight` | Text and Markdown code blocks in color: Bash, C, C++, CMake, CSS, diffs, Elixir, Go, GraphQL, HTML, Java, JavaScript, JSON, Lua, Make, Markdown, PHP, Protocol Buffers, Python, Ruby, Rust, Svelte, TOML, TypeScript, YAML, Zig and a few more | They are shown in one color | 19 MB |
| `highlight-large` | The same for C#, Kotlin, Scala, SQL and Swift, whose grammars are the largest | They are shown in one color | 32 MB |
| `media` | [Sounds and videos](#sounds-and-videos), played | A sound or a video shows its size only | 1 MB, and ffmpeg |
| `pdf` | A PDF's pages | A PDF shows its size only | 9 MB |

A release build with all of them is about 138 MB, and one with none about
77 MB. ffmpeg is a program of its own, which the Nix package brings along, some
240 MB with what it needs, unless `media` is left out. Name those to keep:

```sh
cargo build --release -p termfiles --no-default-features --features highlight,pdf
```

With Nix, override the package (`programs.termfiles.package` in Home Manager):

```nix
termfiles.packages.${system}.default.override { features = [ "highlight" "pdf" ]; }
```

A single language is a feature of gpui-kit's, and is named with it: for Rust
and TOML alone, `gpui-kit/tree-sitter-rust` and `gpui-kit/tree-sitter-toml` in
place of `highlight`. The binary cache has only the package with everything:
any other is compiled.

### With Nix and Home Manager

The flake makes termfiles' config and layout files from Nix, each checked
when it is built by the termfiles it is for (`termfiles config check`,
`termfiles layout check`, keymap rows and all), so a mistake fails the
build rather than the next start. `lib` makes the files and nothing more:

```nix
termfiles.lib.mkConfig {               # a config.toml, its sections as attributes
  inherit pkgs;
  settings.files.vim-keys = true;
}
termfiles.lib.mkLayout {               # a layout file
  inherit pkgs;
  layout = { version = 1; root.tabs = [ { files.dir = "~"; } ]; };
}
termfiles.lib.checkConfig { inherit pkgs; file = ./config.toml; }  # one by hand
termfiles.lib.checkLayout { inherit pkgs; file = ./side.toml; }
```

Each takes `package` too, the termfiles to check with (the flake's unless
given), and gives a file in the store, to use where you like (`--config`,
`--layout`, or `[layouts.default]` by its path).

The Home Manager module, `homeManagerModules.default`, installs termfiles
and links the files made into `~/.config/termfiles`:

```nix
{
  inputs.termfiles.url = "github:termfiles/termfiles";
  # ...
  home-manager.users.me = {
    imports = [ termfiles.homeManagerModules.default ];
    programs.termfiles = {
      enable = true;
      settings = {                     # config.toml (or configFile = ./config.toml;)
        files.vim-keys = true;
        layouts.default.start = "work";
      };
      layouts = {                      # layouts/<name>.toml
        work = { version = 1; root.tabs = [ { files.dir = "~/src"; } ]; };
        side = ./layouts/side.toml;    # a file: by hand, or from lib.mkLayout
      };
      fileChooser.enable = true;       # see below
    };
  };
}
```

- Nothing is written that is not asked for: with no `settings` or
  `configFile`, no config file; with no `layouts`, no layout.
- A file linked so is the store's, read-only: saving a layout over it from
  termfiles fails, and saving it under another name is what is left.
- `fileChooser.enable` sets up the portal as
  [As the desktop's file chooser](#as-the-desktops-file-chooser) says:
  termfilechooser among `xdg.portal.extraPortals`, its config, running this
  termfiles, linked as
  `~/.config/xdg-desktop-portal-termfilechooser/config`, and termfilechooser
  chosen for file choosing. `fileChooser.settings` adds to that config
  (`default_dir`, `open_mode`, ...). Where a switch changes that config, as one
  to another termfiles does, it restarts the portal, which would go on running
  the old one; a file being chosen then is given up.
- `fileChooser.desktops` names the `xdg.portal.config` entries that choose
  it: `common` (`portals.conf`) unless set. A desktop's own
  `<desktop>-portals.conf` is read ahead of `portals.conf`, so on such a
  desktop name it here; the entry written then takes the place of the
  desktop's own file, so whatever that one chose for the other portals is to
  be set in it too, as `xdg.portal.config.gnome.default = [ "gnome" "gtk" ];`.
- `fileManager.enable` makes termfiles the desktop's file manager, as
  [Opening from other applications](#opening-from-other-applications)
  says: the D-Bus service file, as
  `~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service`,
  and termfiles for `inode/directory` in `xdg.mimeApps` (which applies once
  `xdg.mimeApps.enable` is set).
- Archives need FUSE's setuid `fusermount3`, which only the system can give:
  on NixOS, `programs.fuse.enable = true;` (on already with
  `xdg.portal.enable`).

### Opening from other applications

`termfiles <path>` starts in that folder, or a file's folder: every file
pane and terminal the layout gives a `default-dir`, or no directory,
starts there, while one with a `dir` starts in its `dir` (see
[Layouts](#layouts)). Each file pane there puts its cursor on the file, and
the first takes focus; a layout with no file pane has one opened
there. `--reveal` (`-r`) starts in the folder a folder is in too, the
cursor on it. A folder named `layout`, `config` or `file-manager` is
written `./layout`, as those words start subcommands.

A layout can instead name what paths it takes, and which pane each goes
to, with `args` (see [Layouts](#layouts)): `termfiles -l <layout> <path1>
<path2>` then gives each path to the panes that name it, and none to the
others. Such a layout takes as many paths as its `args` names, or fewer,
and `--reveal` is not for it.

The desktop entry passes a path the same way and lists `inode/directory`,
so termfiles can open folders for the desktop: `xdg-mime default
termfiles.desktop inode/directory`, or Home Manager's
`xdg.mimeApps.defaultApplications`.

"Reveal in file manager" (Zed's, and others that go through
xdg-desktop-portal's `OpenDirectory`) asks the D-Bus service
`org.freedesktop.FileManager1` before any of that. `termfiles file-manager
serve` answers it: `ShowFolders` opens a window on each folder, and
`ShowItems` (and `ShowItemProperties`, there being no properties to show)
one on each item's folder, the cursor on the item, a window a folder. D-Bus
starts it when it is called, from a service file, and it ends 10 seconds
after the last call, so nothing is left running. The service file, under
`~/.local/share/dbus-1/services` as
`org.freedesktop.FileManager1.service`, is:

```ini
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=/path/to/termfiles file-manager serve
```

The Home Manager module's `fileManager.enable` writes it. The session bus
reads `~/.local/share` ahead of the system's directories, where Dolphin and
Nautilus put theirs, so termfiles is the one started. The bus reads service
files when it starts: log in again, or have it read them now with
`busctl --user call org.freedesktop.DBus /org/freedesktop/DBus
org.freedesktop.DBus ReloadConfig`.

## Keys and mouse

| Input | Does |
|---|---|
| Ctrl+Shift+P | Open the command palette: every command that works in the focused pane, with its key |
| Ctrl+Shift+T | Open a terminal |
| Ctrl+Shift+F | Open a file pane |
| Ctrl+Shift+C | Copy the terminal's selection |
| Ctrl+Shift+V | Paste into the terminal |
| Ctrl+Shift+A | Select everything in the terminal, scrollback included |
| Ctrl+Shift+R | Search the terminal, scrollback included |
| Ctrl+Shift+Up, Ctrl+Shift+Down | Scroll the terminal to the prompt before or after the top of the view |
| `+` after a group's tabs, or a lone pane's title | Open a terminal or file pane as a tab beside it (`[theme.title]` `new-tab-button = false` leaves the `+` out) |
| The box with an arrow on a pane's title bar | Float the pane |
| **Zoom In** in a group's `…` menu or a pane's right-click menu, or **Workspace: Toggle Zoom** | Fill the dock with the group; **Zoom Out** puts it back |
| × in the shown tab, or beside a lone pane's title | Close the pane (the last of its group: focus goes to the group that takes its space) |
| Shift+drag a floating pane's title bar onto the dock | Dock it there |
| Click a tab | Show its pane |
| Drag a tab, a lone pane's title, or the top edge of a pane with no title bar, onto a group's tabs | Move it there, before the tab a line shows, or past the last |
| Drag a tab to a group's edge | Split it off there; at the very edge (up to 48px in), beside the whole split the group is in |
| Esc while dragging | Cancel the drag, dropping nothing (see [Dragging files](#dragging-files)) |
| Ctrl+Shift+E | Edit the panes and groups on screen; Esc stops (see [Editing on screen](#editing-on-screen)) |

In a terminal:

- Drag selects text; a double click selects a word, a triple click a line.
  Held past the top or bottom of the pane, a drag scrolls the terminal, faster
  the farther out it is. One begun in an output shown only in part scrolls
  that first, held above or below it, and goes on beyond it once the output is
  at its end.
  A finished selection is also put on the primary selection.
- Middle click pastes the primary selection.
- Ctrl+click opens a link: holding Ctrl over one underlines it. An address
  written out (`http`, `https`, `ftp`, `file` or `mailto`) is a link, over
  the rows it wraps to as well, and so is text a program marked as one
  (OSC 8, as `ls --hyperlink` does); where such text is not itself the
  address, the address it goes to shows in the pane's corner. Links are
  handed to `[files] opener`, except that a `file` one opens as its file does
  from a file pane, and one to a folder moves the terminal there, as `cd`
  would, with the panes that follow it. What is typed on the line stays; while
  a program runs, the move waits for the prompt. It takes a shell termfiles
  can move (see [Linked panes](#linked-panes)).
- Ctrl+drag on a link carries it to another pane: a terminal types it, a
  preview shows its file, a file pane goes to it (see
  [Dragging links](#dragging-links)).
- Right click on a link adds Open Link and Copy Link to the menu, with the
  address, if the text is not it.
- Right click opens a menu with Copy, Paste, Select All, Search, Open Linked
  Terminal, Open Linked File Pane, Link With… and Unlink (see
  [Linked panes](#linked-panes)),
  Open Places Pane (see [Places](#places)),
  Split, Split in New Tab, Feed ▸ Directory To… (see [Feeding](#feeding)), Attach To…
  and Show Attachments (see [Attached panes](#attached-panes)). Over a command's
  output it also has Copy Output, Save Output As…, Search Output and Fold Output
  or Unfold Output, and over a tall one Show Whole Output or Limit Output Height.
- The wheel scrolls the scrollback, three rows per notch, gliding there
  over a few frames. A touchpad scrolls smoothly, pixel by pixel. With
  `[terminal] scroll = "rows"` a notch jumps its three rows, and a touchpad
  scrolls one row per line height swiped. Typing or pasting jumps back to
  the bottom.
- Ctrl+Shift+Up scrolls back to the prompt before the top of the view,
  putting it at the top, and Ctrl+Shift+Down forward to the one after; past
  the last, back to the bottom. The view glides there, unless `scroll =
  "rows"`; from more than a screenful away it jumps to the last screenful
  first. It needs a shell that marks where its prompts start (OSC 133): the
  scripts termfiles runs in bash and zsh add the marks (see [Linked
  panes](#linked-panes)), and fish and nushell make them themselves.
- Ctrl+Shift+R, or Search in the right-click menu, opens a search bar over the
  top right of the terminal. What is typed there is found in the whole
  scrollback, upper and lower case alike and over the rows a line wraps to, and
  every match in view is marked. The view goes to the nearest one going back
  from where it was, and the bar says which it is of how many, counted from the
  top. Enter or Up goes to the one before it, Shift+Enter or Down to the one
  after, and from the last on to the first. A match in a folded output unfolds
  it while it is gone to, and one in an output shown only in part scrolls that.
  What is printed meanwhile is searched too. A click in the terminal types there
  again with the bar still open, Ctrl+Shift+R goes back to the bar, and Esc in
  it closes it, leaving the view where it is.
- `Aa` in the search bar, or Alt+C, tells upper from lower case, and `.*`, or
  Alt+R, takes what is typed as a regular expression; the terminal's next search
  starts with them as they were. While it is not a valid one the bar says `not a
  pattern`, and why with the pointer on that.
- Search Output, in the right-click menu over what a command printed, searches
  that alone, as it is printed too, and Search Last Output in the palette what
  the last command printed. The bar says `In output` meanwhile; its × searches
  the whole terminal again.
- Copy Output, in the right-click menu over what a command printed, or
  over its folded line, copies all of it. Copy Last Output, in the
  palette, copies what the last command printed: the one running, or else
  the one before the prompt, past prompts left with nothing typed; if that
  printed nothing, nothing is copied.
  Both go by the same marks, which set the output apart from the prompt
  and the command typed at it.
- Save Output As…, in the same menu, and Save Last Output As… in the palette
  save what these copy as a file. Where is typed in the palette: a path from
  the shell's directory, or one that starts with `/` or `~`. The file is of
  text alone, without its colors. A file already there is dealt with as
  `[name-taken]` says, and the file log can undo it (see
  [Working on files](#working-on-files)).
- Of a command still running, what it prints goes on being saved until it
  ends: twice a second, a progress bar as it is then, and every line of it,
  however many, though the terminal keeps only the last 10,000 or so. Its block
  says `saving` beside its time meanwhile. Stop Saving Output, in the
  right-click menu over it and in the palette, ends that before, as closing the
  pane does; what was printed by then is in the file.
- A command's output folds into one line, `▸ 120 lines folded`: from Fold
  Output in the right-click menu over it, or Fold Last Output in the
  palette. A click on the line, or Unfold Output, shows the output again,
  and Unfold All Output in the palette shows every one. Scrolling counts
  the folded line as one row. Copying takes what is folded too, and so
  does Copy Last Output. It goes by the same marks, and folds only output
  of more than one row. Folding closes the output up into its line as the
  rows below come up, and unfolding spreads it out again, in a moment.
- Each command is a block, its prompt and its output in one frame, which
  lights up under the pointer. It goes by the same marks; without them, and
  in a program with a screen of its own, the terminal is plain. `[terminal]
  blocks = false` makes it plain always: no frames, every output at its full
  height, and no command kept at the top. Folding still works. A prompt left
  with nothing typed, by Enter or Ctrl+C, is a block too.
- The bottom edge of a block says how its command ended: `✓`, or the status
  it failed with and the signal that status stands for, if any, and how long
  it took: `exit 130 (SIGINT) 3.2s`. While the command runs, once that has
  taken a moment, it has the time passed and dots that a light goes round.
  Nothing is there in a pane too narrow for it. That and the whole frame are
  in amber while the command runs, in green once it has succeeded and in red
  if it failed. `[theme.terminal.command]` sets these colors, and that of the
  other blocks: a prompt with no command run yet, and a command the shell does
  not say the end of.
- The block under the pointer has buttons at its top right: Copy Command,
  Copy Output, Show Whole Output or Limit Output Height, and Fold Output or
  Unfold Output, each while there is something for it to do. A button that
  copied shows a tick for a moment.
- The empty rows a prompt starts with (starship's, say) are left out of its
  block, and so are those between a command and its output, unless the output
  itself starts with them. `[terminal] trim-prompt = false` shows them.
- An output of more than 20 rows (`[terminal] output-rows`) shows its last
  20, following what is still being printed, and the wheel over it scrolls
  it on its own; a bar at its right says how far. It fades into the background
  at its top or bottom while more of it is hidden there. Once it is at its
  end, the next turn of the wheel, after a short pause, scrolls the terminal.
  So does the wheel over a command or between two blocks, and, when outputs
  fill the pane, in the lane right of the frames, whose bar says where in the
  whole terminal the view is. Either bar can be dragged, and a press beside
  it, above or below, brings it there.
- Dragging the bottom edge of a block's frame makes its output taller or
  shorter, a row at a time: from one row to all it has, whatever the limit.
  Show Whole Output in the right-click menu shows all of an output, and Limit
  Output Height puts it back to the limit. A program that reads keys itself
  (a menu such as fzf's) is shown whole while it runs.
- Of an output of more than 10,000 rows the last 10,000 or so are kept (up to
  some 15,000 when it comes fast), so that it does not push the commands
  before it out of the scrollback. A line before what is left,
  `… 23,000 lines dropped`, says how many have gone. This too goes by the
  shell's marks, and some outputs are kept whole (see
  [Known limitations](#known-limitations)).
- While the view is in an output whose command is above it, the command
  stays at the top of the view, and the output fades out under it. A click
  on it goes back to it.
- When the program running in the terminal asks for the mouse (vim, htop,
  less, tmux, ...), clicks, drags and the wheel go to it instead. Hold Shift
  to select text anyway, and Ctrl+Shift to open or drag a link.

In a file pane: arrow keys move the cursor; Enter or a double click opens a
row, going into a directory in the pane, and handing a file to the
application the desktop has for it (`[files] opener`, below); one that runs
in a terminal opens in a terminal pane, as with Open With…. Backspace
goes to the parent, the cursor on the directory it came out of. A pane
remembers the way it came: going up by any way, and back down along it,
the cursor is on the next directory of that way (from `/a/b/c` up to `/a`,
on `b`; down to `/a/b` again, on `c`). Home goes to the home directory. A
click picks a row; Ctrl+click adds a row to the selection or takes it out,
Shift+click and Shift with the arrows select every row from the last one
picked, Ctrl+A selects them all, and Escape goes back to the cursor's row
alone. The cursor is outlined when the selection is more than its row, and
rows selected one after another are drawn as one block. The header over the
rows is the address bar. The entries can be a [grid](#a-grid) of tiles
instead of rows, or [columns](#columns), the folders they are in beside them.

The address bar shows the way to the directory as a row of names. A click
on one goes there. A click on the `>` after it lists the folders in it, the
one on the way chosen: a click or Enter goes to one, the arrows move, typing
narrows the list, and Escape closes it. Hidden folders are in it when the
pane shows hidden files. Where there is no room for every name, the first
ones go behind a `…`, which lists them. To type the path instead,
double-click the bar beside the names, press Ctrl+L (`files::EditPath`), or
choose Edit Path in the menu a right click on the bar opens, which has Copy
Path too. Enter goes to the path typed (an absolute one, one from `~`, or
one from the directory shown), into an archive too, or onto a file in its
folder; where there is nothing at the path it says so, and the field stays
to correct it. Escape, or a click elsewhere, leaves it.

With `empty-cursor = true` under `[files]`, the cursor can be on no row.
A directory shown starts with it on none, nothing selected, until a click
or a key puts it on one: Down then goes to the first row, Up to the last.
Going up still puts it on the directory come out of. A click below the
rows, or Escape, takes it off again, the selection with it (a preview fed
the cursor keeps showing what it last did). It cannot be on
with `vim-keys`, whose keys act on the row under the cursor: a config file
with both is refused.
Right click puts the cursor on the row and opens a menu with Open With…,
Open in Preview (on a file), Open Linked Terminal, Open Linked File Pane,
Link With… and Unlink (see [Linked panes](#linked-panes)),
Open Places Pane (see [Places](#places)), Split, Split in New Tab, Feed ▸ (Directory To…, Entry Under Cursor To…, Show Feeds),
Attach To… and Show Attachments.

Open With… (also `files::OpenWith` in the palette) asks which application to
open the row under the cursor with: those the desktop has for the file's type
(its `.desktop` entries, and the type the shared-mime-info database tells),
the desktop's default (by `mimeapps.list`) first, then every other
application that opens a file, marked "Other:".
Each is shown with its icon, from the icon theme KDE or GTK is set to (and
the themes it inherits), then `hicolor`.
An application that runs in a terminal (nvim, Helix), marked "(terminal)",
opens in a terminal pane of termfiles' own, right of the file pane, in the
file's directory; it takes focus, and the pane closes when the
application ends.

A file pane narrows its rows to the names in its directory that hold what
is typed, in order but not necessarily together (`rdm` finds `README.md`),
best match first, with the matched characters in bold. Case counts only
when what is typed has an uppercase letter.

Typing a character on the listing opens a search bar under the header with
the character in it, and Ctrl+F opens it empty (or goes back to it). Its
text edits as any field's does, and it shows how many names match, of how
many. It stays open with nothing in it, until Escape or its × closes it, or
the pane goes into another directory. In it the arrows, Shift with them and
Enter still move about and open rows.

Page Up and Page Down move the cursor a page, Ctrl+Home and Ctrl+End to the
first row and the last.

Each row shows a name, its size and when it was last written to, in
local time, lined up in columns under a line naming them (Name, Size,
Modified). A pane narrower than its longest name scrolls sideways (Shift
with the wheel, or a sideways swipe) rather than cutting names short. Names
starting with `.` are left out until Ctrl+H (`files::ToggleHidden`)
brings them in. The rows go directories first, then by name; a click
on a column's name, Sort By in the pane's right-click menu (Name, Size,
Modified, the one in use checked), or Files: Sort by Name, by Size or by
Modified in the palette, orders them otherwise, and the same one again
turns the order round; the name sorted by is marked with the way it goes
(`Size ↑`). The size and the time are each a pane's own
to show: Show Size and Show Modified in its right-click menu (or Files:
Show or Hide the Size Column, and the Modified Column, in the palette)
take one out or bring it back, the name taking the room. A new pane
starts as `[files]` says (`view`, `show-hidden`, `sort`,
`columns`, `preview-column`); one opened by Split shows its rows as the pane split does
(a list, a grid or columns, hidden names, order and columns), and one from a layout
as the layout says (see [Layouts](#layouts)).

A file pane follows its directory on disk: a file made, removed, renamed or
written to there, by a terminal beside it or anything else, shows in the
listing a moment later, with the cursor and the selection kept on the same
names.

### A grid

Ctrl+G (`files::ToggleGrid`), Show as Grid in the pane's right-click menu, or
Files: Show as Grid or List in the palette turns a file pane's rows into a
grid of tiles, each an icon over a name, and back. Each pane has its own;
`view = "grid"` under `[files]` starts new ones so, and a layout's file pane
can say its `view` too. There is no grid while [vim's keys](#vims-keys) are
on (see [Known limitations](#known-limitations)).

As many tiles are side by side as the pane is wide enough for, in the order
the rows have, along each line and on to the next. The address bar, the
search, hidden names, renaming, and everything the mouse does to a row are the
same. With no columns, the order is chosen by Sort By in the right-click menu
or the palette, and Show Size and Show Modified are left out.

A name takes two lines at most, parted between words where it can be. A
longer one loses its middle, keeping its start and its extension, and
resting the pointer on the tile shows the whole of it.

| Key | Does in a grid |
|---|---|
| ← / → | The tile before / after, from the end of a line on to the next |
| ↑ / ↓ | The tile above / below; the last one, where a short last line has none below |
| Shift with the arrows | Select every tile from the last one picked, in the order shown |
| Page Up / Page Down | Up / down the lines in view, in the same column |

In a list the left and right arrows do nothing, and can be bound to something
else there with the context `Files && !grid && !columns`.

### Columns

Ctrl+Shift+G (`files::ToggleColumns`), Show as Columns in the right-click menu,
or Files: Show as Columns or List in the palette shows where the pane is as
columns, as the macOS Finder does, and turns them back into a list. To the left
of the listing is a column for each folder it is in, from `/`, with the one that
leads to it picked out; to its right is what is in the folder under the cursor.
`view = "columns"`, under `[files]` or for a layout's file pane, starts with
them.

The pane is in one of these folders, the one with the cursor, which the address
bar names. Pasting, searching, making a file and the panes
[linked](#linked-panes) with it all go by that one, so moving the cursor onto a
folder shows what is in it without taking a linked terminal there.

| Key | Does in columns |
|---|---|
| → | Into the folder under the cursor, a file left alone |
| ← | To the folder this one is in, the cursor on the one come out of |

[vim's](#vims-keys) `l` and `h` do the same. A click on a row in another column
goes to that folder with the cursor on the row, and a double click opens it. Files
can be dragged from any column to another, into its folder or into a folder in
it. The pane scrolls sideways by itself to keep the cursor's column in view,
gliding there, so that it is seen which way the columns went.

A long name loses its middle, keeping its start and its extension. Sizes and times are
a list's alone.

Show Preview in the right-click menu (or Files: Show or Hide the Preview Column in
the palette, `files::TogglePreviewColumn`) adds a [preview](#previews) of the file
under the cursor, where a folder's own column would be; `preview-column = true`,
under `[files]` or for a layout's file pane, starts with it. It takes the room the
other columns leave, and is wider than one of them even in a pane they fill. A
sound or a video in it is played with the mouse, and stops as the cursor leaves
it.

### vim's keys

With `vim-keys = true` under `[files]` (see [Configuration](#configuration)),
a file pane moves by vim's keys, much as [yazi](https://yazi-rs.github.io)
does. A character is then a command, so typing one no longer opens the
search bar: `/` or `f` does, and in the bar characters are text as ever.
The keys above keep working beside these, but a file pane is a list or
[columns](#columns), never a [grid](#a-grid).

| Key | Does |
|---|---|
| `j` / `k` | Down / up a row |
| `J` / `K` | Down / up, selecting from where the selection started |
| `h` | The parent directory |
| `l` | Into the directory under the cursor, a file left alone |
| `o` | Open: into a directory, a file with its application (as Enter) |
| `O` | Open With… |
| `gg` / `G` | The first row / the last |
| `Ctrl+d` / `Ctrl+u` | Down / up half a page |
| `Ctrl+f` / `Ctrl+b` | Down / up a page (in place of Ctrl+F's search) |
| `Space` | Select the row, or take it out of the selection, and go down |
| `gh` | The home directory |
| `.` | Show or hide names starting with `.` |
| `,n` / `,s` / `,m` | Sort by name / size / modified; again, the other way round |
| `y` / `x` / `p` | Copy / cut / paste (see [Working on files](#working-on-files)) |
| `d` / `D` | Move to the trash / delete permanently |
| `r` / `a` | Rename / make a file or folder |
| `u` | Undo the newest file operation not undone yet (as Ctrl+Z) |
| `Ctrl+r` | Redo the newest undo not redone yet (as Ctrl+Shift+Z) |
| `/`, `f` | Search |

In the search bar, Enter goes back to the listing with the rows it found
rather than opening one, so `O`, `Space` and the rest act on them; Escape
there, or on the listing, closes the bar.

They are bindings in the `Files && vim` context, which a keymap can change
or add to.

### Working on files

What these work on is the selection, or the row under the cursor when
nothing is selected; they are also in the right-click menu.

| Key | Does |
|---|---|
| Ctrl+C / Ctrl+X | Copy / cut, to paste in this pane or another |
| Ctrl+V | Paste into the directory listed: what was copied moves if it was cut, once |
| Delete | Move to the trash |
| Shift+Delete | Delete permanently, asked first (see `[confirm]`) |
| F2 | Rename the row under the cursor in place: its name in a field there, all but the extension selected; Enter or a click elsewhere sets it, Escape leaves it |
| Ctrl+N | Make a file, or a folder for a name ending in `/` (`src/lib.rs` makes `src` too) |
| Ctrl+Z | Undo the newest file operation not undone yet; again, the one before (see the file log below) |
| Ctrl+Shift+Z | Redo the newest undo not redone yet |

A copy also puts the paths, a line each, on the system clipboard as text,
to paste in a terminal; and paths another application put there, as text or
`file://` URIs, paste as a copy. After a rename or a make, the cursor is on
the new name. The trash is the desktop's (freedesktop.org): what goes there
can be put back from Dolphin or Files.

A name taken where a paste, a drop, a rename, a make, Compress or Extract
Here would put something is dealt with as `[name-taken]` says (see
[Configuration](#configuration)); nothing is ever written over unasked. By
default a modal asks, offering the name `new-name` gives (`note (2)`,
`report (2).txt`, `photos (2).tar.gz`), which can be changed before Enter or
Rename. Replace puts the one there in the trash and takes its place (not
for what is being copied itself, nor in an archive, which has no trash);
Skip leaves this one out and does the rest; Cancel, Escape or a click
outside does none of it. A second operation's names are asked about once the
first's are answered. With more taken, "Do the same for the rest"
answers them all at once, a new name being numbered for each. The other
choices are to name unasked (`rename`), leave the taken ones out unasked
(`skip`), or do nothing and say why (`refuse`). A copy pasted where its
original is finds its own name taken, so with `rename` it is a duplicate.

Each of these, and a drop, can ask first, by `[confirm]` in the config file
(see [Configuration](#configuration)): a palette question naming what is to
happen, Enter confirming and Escape cancelling. Only deleting permanently asks
by default. Making a file asks its name already, so nothing more is asked.

Compress… in the right-click menu (`files::Compress`) opens a modal to make
an archive of the files:

- **Name**, without its ending, which the format adds. It starts as the
  name of what is picked: one file's without its extension, one folder's,
  or for several, the name of the folder they are in.
- **Format**, a row of buttons: zip (the default), tar.gz, tar.xz, tar.zst,
  7z, and plain tar.
- **Compression**: Fast, Normal or Best (greyed for plain tar).
- **Smart contents** (on): a single folder goes in as its contents, not as
  a folder; anything else as it is. Off, everything goes in as it is. It
  changes what goes in, not the name.
- **Password**, for a zip only (AES-256): libarchive encrypts no other
  format.
- **Split into parts of N MB**: `a.zip.001`, `a.zip.002`, …, which 7-Zip
  opens as one, and `cat a.zip.* > a.zip` joins.

Enter in a field or Compress makes it beside the files, the window saying
`Compressing into a.zip…` until it is done, and the cursor goes to it;
Escape, Cancel or a click outside closes the modal. A name taken is dealt
with as for a copy, and what is wrong with the form is said in the modal.

Extract Here, in the same menu for a file with an archive inside
(`files::Extract`, the selection or the row under the cursor), extracts it
beside it, smartly. One that holds a single thing at its top, a
folder or a file, has it put straight beside the archive; one that holds
several has them put in a new folder named after the archive
(`photos.tar.gz` → `photos/`). A name taken there is dealt with as for a
copy. It is extracted into a hidden folder of its own first, so a failure
halfway, or a cancel, leaves nothing but the archive. A zip with a password
asks it in a modal (shown as dots), and again, saying so, while the one
given is wrong; Cancel gives up, on the rest too. bsdtar is given it at its
own prompt, on a pty of its own, so it is in no command line. Of several
archives, one that cannot be extracted does not stop the others: why is said
once they are done.

Workspace: Show File Log in the palette (`workspace::ShowFileLog`) lists
what termfiles has done to files since it started, newest first, each with
its time: copies and moves (with the names they were given), the trash,
deleting permanently, renames, files made, archives made and extracted,
archives written back or their changes discarded, and what was left out
or refused for a taken name. One that failed is marked `✗`, with why.
Choosing an entry that worked on several items lists them, each with where
it went, and what was put in the trash to make room. The log is shared by
the windows of one termfiles, and goes when it quits.

A file log pane shows the same, kept up to date as files are worked on:
Workspace: Open File Log Pane (`workspace::NewFileLog`) opens one, and a
layout places one with `log = {}`. An entry that worked on several items
opens with a click to list them, and closes with another. It is a pane
like the others, to put in a group, float, close or save in a layout,
but in no directory: it takes no part in links or feeds.

An entry there that can be undone has an **Undo** at its end. What was
made (a file or folder, a copy, an archive made or extracted) goes to
the trash; what was moved or renamed moves back; what went to the trash,
by the trash or to make room for a name taken, comes back from it.
Deleting permanently, and an archive written back or its changes discarded,
have no undo. The files are checked first: one no longer where the
operation left it, or a place taken since, refuses the undo with nothing
done. An operation that failed partway has an Undo for the part it did, and
what it had put in the trash to make room for the rest is put back by itself.
The undo goes in the log, and the entry says `undone`. Ctrl+Z in a
file pane, or Workspace: Undo Last File Operation
(`workspace::UndoFileOperation`), undoes the newest entry not undone yet,
and again the one before it.

An undo has a **Redo** at its end, which does the operation again: what
the undo put in the trash comes back, what it moved moves forward again,
what it brought back from the trash goes there again. Ctrl+Shift+Z, or
Workspace: Redo Last File Operation (`workspace::RedoFileOperation`),
redoes the newest undo not redone yet. A redo is undone again as an
operation is. As in an editor, an operation done after an undo ends what
there is to redo: the undos before it stay undone.

### Archives

A tar (`.tar`, and compressed: `.tar.gz`, `.tgz`, `.tar.xz`, `.tar.zst`,
...), a `.zip`, a `.7z`, and the rest libarchive reads (`.rar`, `.iso`,
`.cpio`, `.cab`) open as folders: Enter, a double click or vim's `l` goes
in, and Backspace at its top comes back out, onto the archive. Open With...
still hands one to an application. The address bar shows the path through the
archive (`~/src/a.zip/docs`), and so do a layout and the list of panes.

A file with no extension at all is looked into: one that begins the way a
zip, 7z, tar, cpio, rar, cab or iso image does is an archive too. A name with
another extension says what the file is, so a `.docx`, an `.epub` or a
`.jar`, zips inside, still open with their application. To go into one of
those, the right-click menu has Open as Folder (`files::OpenAsFolder`)
for any file with an archive inside, whatever its extension.

An archive is mounted with archivemount, a FUSE file system, under
`/termfiles/archives/`, so what is inside is real files: a
terminal can `cd` there, and opening, copying, dragging, pasting, renaming,
making and deleting permanently all work in it. What is changed is written back
into the archive when it is unmounted, which happens once no pane, file pane
or terminal, is in it any more and nothing is being copied from it or into it,
and when termfiles quits. A `.rar`, `.iso` or
`.cab` is read-only, since libarchive cannot write those. A layout saved with
a pane in an archive mounts it again to start there.

Mounting a large archive can take a while (a compressed tar is read through
to the end to list it): the window says `Opening a.zip…` until it is done, a
pane gone elsewhere meanwhile stays there, and another pane going into it
waits on the same mount.

What was copied or cut in an archive can be pasted after leaving it: the
archive is mounted again for that, and unmounted once it is done. A cut takes
the files out of it only then. From an archive that cannot be written, a cut or
a drag copies instead, and says so.

With `[confirm] archive = true`, leaving an archive whose contents changed
(by any pane, a terminal too) asks first: write the changes back, discard
them (the archive stays as it was), or keep it open to decide the next time
it is left. One left unchanged is unmounted without asking.

### Dragging files

A file pane's row can be dragged, and with it every other selected row
(a row outside the selection goes alone). A card follows the pointer: the
file's icon and name, or for more files than one a stack of files and how
many. It goes:

- **Onto a file pane**, it is moved into the directory row under the
  pointer, or else into the directory the pane lists (whichever it is, that
  row or the header, is outlined).
  Hold Ctrl at the drop to copy it instead. A directory is moved or copied
  with everything in it, and a move to another filesystem is a copy and then
  a removal. A name taken there is dealt with as `[name-taken]` says (see
  [Working on files](#working-on-files)); a directory that would go inside
  itself is not moved, and a notice says why.
- **Onto a terminal** (outlined), its path is typed at the prompt, quoted
  for the program in the terminal's foreground (nushell's own way, POSIX
  for the others) and followed by a space: bash started from nushell gets
  bash's quoting, and a program that is no shell (vim, ssh) gets POSIX
  quoting. The foreground is read from `/proc`; where it cannot be, the
  quoting is that of the shell the terminal started. It is typed as a
  paste, so nothing runs until Enter, and the terminal takes focus.
- **Out of the window**, it is handed to the other application as a file
  (on Wayland; see [Because of a library](#because-of-a-library)).

Esc cancels a drag before its drop, whether of files, of a pane's tab,
or of a floating pane by its title bar: what was dragged stays where it was
(a floating pane goes back where it was grabbed), and releasing the button
then drops nothing. Out of the window, a drag is the other application's
and the desktop's, and Esc there is theirs.

Files dragged in from another application are taken the same way, onto a
file pane or a terminal.

### Dragging links

A link in a terminal (see [Keys and mouse](#keys-and-mouse)) is dragged by
holding Ctrl and dragging it. Those that can be are those that open (see
[Terminal](#terminal) under the limitations).

A `file` link is dragged as a file, and any other as its address, which the
card shows whatever the link's text says. What it does depends on the pane:

| Dropped on | A file or folder | Another address |
|---|---|---|
| A terminal, the one it came from too | Its path is typed, as a [dropped file's](#dragging-files) is | The address is typed the same way |
| A preview | Shown | Nothing; it is not fetched |
| A file pane | The pane goes there: into a folder, or to a file's folder with the cursor on it | Nothing |

A file pane never moves or copies a file by a link, whichever keys are held:
the link is whatever a program printed, and dragging one is for going to it.
Only a pane that takes what is dragged is outlined. What is typed is quoted, so
that a `&` or `$(…)` in it means nothing to a shell, and is not run.

A `file` link can be dragged out of the window too, as a file (on Wayland).
There it is like any file: another application, or another termfiles window,
does with it what it does with files.

Esc cancels the drag. One let go within a few pixels of where it began was a
click, and opens the link.

## Configuration

termfiles reads `$XDG_CONFIG_HOME/termfiles/config.toml` (`~/.config/termfiles/config.toml`
when `XDG_CONFIG_HOME` is unset) at startup. Every setting is optional, and a
missing file means the defaults. A mistake in it stops termfiles before a
window opens, every problem said on stderr: an unknown key, a value of the
wrong type, a color that does not parse, or a file that is not TOML at all
(for example, a section written twice). Starting with part of it, or with none, would
hide the mistake.

`termfiles --config <path>` (`-c`) reads that file instead. A file named this
way has to exist, or termfiles stops with an error. Mistakes inside it are
handled the same way as in the usual file.

`termfiles config check <path>` checks a config file as a start would,
without starting, keymap rows and all (which a start checks only once its
window is up), and says each mistake; it exits 1 if there are any.

```toml
[font]
family = "IBM Plex Sans JP"                # everything but a terminal's text, and code
                                           # in a preview, which is in the terminal's
                                           # font; default: the first installed of a few
                                           # gpui knows

[terminal]
shell = "/run/current-system/sw/bin/fish"  # default: nu (nushell), not $SHELL
cd-up-to-archive-dir = true                # `cd ..` at an archive's top goes to the dir
                                           # the archive is in; default: false
scroll = "rows"                            # scroll one row at a time, with no
                                           # glide; default: "smooth"
blocks = false                             # a plain terminal: no frame around each
                                           # command and its output, nor a limit on
                                           # the output's height; default: true
output-rows = 40                           # rows of an output shown, in a frame; a
                                           # taller one scrolls on its own; 0 for
                                           # all; default: 20
trim-prompt = false                        # show the empty rows at the edges of a
                                           # prompt in its frame; default: true
padding = [4, 8, 4, 8]                     # px around the text: top, right, bottom, left;
                                           # or one number for them all; default: 0;
                                           # `blocks` adds 12 at the left and 28 at
                                           # the right, for the frames and the lane

[terminal.font]
family = "JetBrains Mono"                  # default: "Maple Mono NF CN"
size = 14                                  # pixels; default: 13
line-height = 1.4                          # times the font's own; default: 1.4

[terminal.cursor]
shape = "bar"                              # a line at the left; or "underline", or
                                           # "block"; default: "block"
blink = 500                                # ms the cursor is shown, then hidden, in the
                                           # pane with focus; default: 0, no blinking

[files]
opener = "xdg-open"                        # given a file's path, or the address of
                                           # a link in a terminal, opens it; "open"
                                           # on macOS; may carry arguments, as
                                           # "handlr open"
vim-keys = false                           # move about a file pane by vim's keys
empty-cursor = false                       # the cursor starts on no row, and a click
                                           # below the rows or Escape takes it off;
                                           # not with vim-keys
view = "list"                              # or "grid": tiles, an icon over each name;
                                           # a grid not with vim-keys; or "columns":
                                           # the folders it is in beside it
show-hidden = false                        # show names starting with `.`
columns = ["size", "modified"]             # beside the name; [] for names alone
preview-column = false                     # preview the file under the cursor in the
                                           # last column, with view = "columns"

[files.sort]
by = "name"                                # or "size" or "modified"
reverse = false                            # the other way round

[mouse]
hide-while-typing = true                   # hide the pointer while typing text

[confirm]                                  # ask before changing files
copy = false                               # copying in, by a paste or a drop
move = false                               # moving, by a paste of a cut or a drop
rename = false                             # renaming, once the name is typed
trash = false                              # moving to the trash
delete = true                              # deleting permanently
archive = false                            # writing back an archive changed inside,
                                           # on leaving it

[name-taken]                               # when a change would land on a name taken
do = "ask"                                 # "ask", "rename" (unasked), "skip" (leave it
                                           # out, do the rest) or "refuse" (do nothing)
new-name = "{name} ({number}){extension}"  # the name asked with, or given: {name} and
                                           # {extension} of the one taken ("photos",
                                           # ".tar.gz"; a folder has none), {number}
                                           # from 2; {{ and }} for a brace

[bar]                                      # the bar along the window's bottom
default-icon = "app-window"                # a group dropped on it gets this Lucide icon

[places]                                   # the folders a places pane lists (unset: the
                                           # usual ones, see Places), until they are
                                           # edited in the window
dirs = ["~", "~/Downloads", { path = "~/src", name = "Code", icon = "code" }]

[layouts.default]                          # the layout each start opens, with no --layout:
                                           # a name, or a path to a layout file
start = "default"                          # termfiles on its own (unset: default.toml,
                                           # else the built-in one)

[layouts.default.pick]                     # termfiles pick
any = "picker"                             # any kind left out below (unset: a file
                                           # pane of its own)
multiple = "picker-many"                   # pick --multiple
directory = "folder"                       # pick --directory
multiple-directory = "folders"             # pick --multiple --directory
save = "saving"                            # pick --save

[theme]                                    # colors as "#rrggbb"; the lengths in px
text = "#e8e8e8"                           # the palette, notices and dialogs
accent = "#7cb0ff"                         # chosen groups, their controls, a
                                           # preview's folder icons

[theme.terminal]                           # the terminal's defaults
background = "#000000"
foreground = "#e8e8e8"
cursor = "#7cb0ff"

[theme.terminal.selection]                 # drawn over selected text, under its letters
color = "#7cb0ff"
opacity = 0.3                              # above 0, up to 1
radius = 4                                 # px, its corners; 0 for square ones

[theme.terminal.search]                    # drawn under what a search found; "#rrggbbaa"
                                           # or "#rrggbb"
match = "#edb21d4d"
current = "#f2701ab3"                      # the match gone to

[theme.terminal.command]                   # a command's frame, and how it ended or how
                                           # long it has run; "#rrggbbaa", whose alpha
                                           # is the frame's alone, or "#rrggbb"
running = "#edb21d99"
succeeded = "#43b26259"
failed = "#d94e4e59"
# other = "#e8e8e81f"                      # the other blocks, a prompt with no command run
                                           # yet among them; default: terminal.foreground,
                                           # faintly

[theme.files]                              # the file pane
directory = "#7cb0ff"
executable = "#7ee0a1"
selection = "#1f1f1f"                      # under the cursor's row, and the shown tab
border = "#3a3a3a"                         # the faint line around the header, a selection and the shown tab
text = "#e8e8e8"
text-muted = "#808080"                     # the other tabs too
error = "#ff6b7a"

[theme.pane]                               # the chrome around the panes
background = "#000000"
border = "#262626"                         # a floating pane or dialog's outline
gap = "#121212"                            # the margin around the docked panes
spacing = 6                                # px between panes, and from them to the window's edge
radius = 10                                # px, the corners of a pane, a floating pane and a dialog
divider = false                            # a line between docked panes, in pane.border

[theme.title]
background = "#000000"
text = "#bdbdbd"                           # a lone pane's title, and the shown tab
hide-alone = false                         # no title bar over a group of one pane
new-tab-button = true                      # the `+` after the tabs (an empty group has it
                                           # anyway)

[theme.button]
text = "#707070"

[theme.button.hover]                       # under the pointer
background = "#1c1c1c"
text = "#ffffff"

# Rows laid over the built-in keymap. A row wins over a built-in one on the
# same keys in the same context.
[[keymap]]
keys = "ctrl-shift-x"
action = "terminal::SelectAll"
context = "Terminal"
```

The `[files]`, `[mouse]`, `[confirm]`, `[name-taken]`, `[bar]` and `[theme]` values shown are the defaults; the
`[terminal]` ones are examples, with each default in its comment.

`[terminal.cursor]` is the cursor a terminal starts with. A
program can set another with DECSCUSR (`CSI Ps SP q`, which says both its shape
and whether it blinks), as Neovim does for its modes and some shells at their
prompt; the cursor goes back to these settings when the program asks for the
default one (`CSI 0 SP q`) or resets the terminal (`reset`). With `blink`
at 0 none blinks, whatever a program asks for. Blinking alone (`CSI ? 12 h` and
`l`) is not a program's to turn on or off: many turn it off on their way out
without meaning to. A cursor blinks only in the pane with focus, while the window
is active; elsewhere it stays shown, and typing or moving it shows it at once.

`[theme]` holds the colors of the whole window, `text` and `accent`, and a
table for each part of it: `[theme.terminal]`, `[theme.files]`,
`[theme.pane]`, `[theme.title]` and `[theme.button]`. A part's key can
also be written in `[theme]` with its table's name in front, as Zed names
its theme's colors: `terminal.background = "#000000"` is the same as
`background` in `[theme.terminal]`.

The actions a keymap row can name:

| Context | Actions |
|---|---|
| `Workspace` | `workspace::NewTerminal`, `workspace::NewFiles`, `workspace::OpenCommandPalette`, `workspace::SaveLayout`, `workspace::SaveLayoutAs`, `workspace::ShowFileLog`, `workspace::NewFileLog`, `workspace::NewPreview`, `workspace::NewPlaces`, `workspace::UndoFileOperation`, `workspace::RedoFileOperation`, `workspace::ToggleImmutable`, `workspace::ToggleZoom`, `workspace::ToggleEditMode`, `workspace::ClearGroupSelection`, `workspace::EqualizeSelectedGroups`, `workspace::SwapSelectedGroups`, `workspace::CombineSelectedGroups`, `workspace::HideSelectedGroups`, `workspace::ToggleSelectedImmutable`, `workspace::CloseSelectedGroups`; on a pane ([targets](#a-pane-or-a-group-to-act-on)), `workspace::ClosePanel`, `workspace::FloatPanel`, `workspace::NewTerminalTab`, `workspace::NewFilesTab`, `workspace::OpenLinkedTerminal`, `workspace::OpenLinkedFiles`, `workspace::LinkWith`, `workspace::Unlink`, `workspace::OpenPlaces`, `workspace::SplitPane`, `workspace::SplitPaneInTab`, `workspace::AttachTo`, `workspace::FeedDirectory`, `workspace::FeedCursor`, `workspace::ShowFeeds`, `workspace::ShowAttachments`, `workspace::MovePaneLeft`, `workspace::MovePaneRight`, `workspace::MovePaneUp`, `workspace::MovePaneDown`; on a group, `workspace::ChangeBarIcon`, `workspace::RemoveFromBar`, `workspace::ToggleImmutableGroup`, `workspace::ToggleZoomGroup`, `workspace::RenameGroup`, `workspace::HideGroup`, `workspace::SwapGroupLeft`, `workspace::SwapGroupRight`, `workspace::SwapGroupUp`, `workspace::SwapGroupDown`, `workspace::WidenGroup`, `workspace::NarrowGroup`, `workspace::HeightenGroup`, `workspace::ShortenGroup`, `workspace::ToggleGroupSelection`, `workspace::MergeSelectedGroups`, `workspace::DuplicateCombinedTab`, `workspace::SeparateCombinedTab`; with `args = { group = "..." }`, `workspace::NewTerminalIn`, `workspace::NewFilesIn` and `workspace::ToggleGroup` |
| `Terminal` | `terminal::Copy`, `terminal::Paste`, `terminal::SelectAll`, `terminal::CopyLastOutput`, `terminal::SaveLastOutput`, `terminal::StopSavingOutput`, `terminal::FoldLastOutput`, `terminal::UnfoldAll`, `terminal::ScrollToPreviousPrompt`, `terminal::ScrollToNextPrompt`, `terminal::Search`, `terminal::SearchLastOutput`, `terminal::WidenSearch`, `terminal::ToggleSearchCase`, `terminal::ToggleSearchRegex`, `terminal::CloseSearch`, `terminal::PreviousMatch`, `terminal::NextMatch` |
| `TerminalSearch > Input` | a terminal's search bar; its defaults bind Enter, Shift+Enter, Up and Down to go from match to match, Alt+C to `terminal::ToggleSearchCase`, Alt+R to `terminal::ToggleSearchRegex`, and Escape to `terminal::CloseSearch` |
| `Files` | `files::SelectPrevious`, `files::SelectNext`, `files::ExtendSelectionUp`, `files::ExtendSelectionDown`, `files::ToggleGrid`, `files::ToggleColumns`, `files::GoToTop`, `files::GoToBottom`, `files::PageUp`, `files::PageDown`, `files::HalfPageUp`, `files::HalfPageDown`, `files::ToggleSelected`, `files::ToggleHidden`, `files::SortByName`, `files::SortBySize`, `files::SortByModified`, `files::ToggleSizeColumn`, `files::ToggleModifiedColumn`, `files::SelectAll`, `files::ClearSelection`, `files::Search`, `files::CloseSearch`, `files::FocusList`, `files::Open`, `files::OpenWith`, `files::OpenInPreview`, `files::OpenAsFolder`, `files::Compress`, `files::Extract`, `files::EnterDirectory`, `files::Copy`, `files::Cut`, `files::Paste`, `files::Trash`, `files::DeletePermanently`, `files::Rename`, `files::ConfirmRename`, `files::CancelRename`, `files::EditPath`, `files::GoToPath`, `files::CancelEditPath`, `files::Create`, `files::GoToParent`, `files::GoHome` |
| `Places` | `places::SelectPrevious`, `places::SelectNext`, `places::GoToTop`, `places::GoToBottom`, `places::Open`, `places::MoveUp`, `places::MoveDown`, `places::Rename`, `places::ConfirmRename`, `places::CancelRename`, `places::ChangeIcon`, `places::Remove`, `places::Eject`, `places::Reset` |
| `Preview` | a preview while it shows a [sound or a video](#sounds-and-videos): `preview::TogglePlay`, `preview::SeekBack`, `preview::SeekForward`, `preview::ToggleMute` |
| `Files && grid` | a file pane while it shows a [grid](#a-grid) and no field in it has focus: `files::SelectLeft`, `files::SelectRight`, `files::ExtendSelectionLeft`, `files::ExtendSelectionRight`. `files::ToggleSizeColumn` and `files::ToggleModifiedColumn` work only in a list |
| `Files && columns` | a file pane while it shows [columns](#columns) and no field in it has focus: `files::GoToParent`, `files::EnterDirectory`, which work in any file pane. `files::TogglePreviewColumn` works only in columns |
| `FilesSearch > Input` | a file pane's search bar; its defaults bind the arrows, Shift with them and Enter to the `files::` actions above, and Escape to `files::CloseSearch` |
| `FilesRename > Input` | the name being typed in a row (F2); its defaults bind Enter to `files::ConfirmRename` and Escape to `files::CancelRename`. `Files` does not hold there, so the listing's keys (Backspace to the parent folder among them) leave the name alone |
| `PlacesRename > Input` | the name being typed in a places pane's row (F2); its defaults bind Enter to `places::ConfirmRename` and Escape to `places::CancelRename`. `Places` does not hold there |
| `FilesPath > Input` | the path being typed in a file pane's address bar (Ctrl+L); its defaults bind Enter to `files::GoToPath` and Escape to `files::CancelEditPath`. `Files` does not hold there either |
| `Files && vim` | a file pane while `[files] vim-keys` is on and neither its search bar nor a name being typed has focus: the `files::` actions, on vim's keys |
| `vim > Input` | a file pane's search bar while `[files] vim-keys` is on; Enter is `files::FocusList` there |

`Workspace` covers the whole window. A `Terminal`, `Files`, `Places` or
`Preview` binding fires only while that kind of pane has focus. In a terminal,
a key with no binding goes to the program.

`workspace::NewTerminalIn` and `workspace::NewFilesIn` open a terminal or a
file pane as a tab in the tab group a layout named, given by the row's
`args`, even one [kept](#kept-groups) with no tabs left. In a
[hidden](#hidden-groups) group the new pane is hidden with it, and
focus stays where it is: only a key that names a group shows it.
`workspace::ToggleGroup` hides that group, or shows it if it is hidden:

```toml
[[keymap]]
keys = "ctrl-alt-t"
action = "workspace::NewTerminalIn"
context = "Workspace"
args = { group = "side" }
```

These need a group name, so the command palette does not offer them; a
keymap row, or `termfiles msg action` with the args, is the way to reach
them. A row for a group
no layout names, or that has been removed, does nothing, and a notice reports it.

### A pane or a group to act on

What a pane's title bar and right-click menu do (close it, float it, open a
tab beside it, a linked pane, Link With…, Unlink, Split, Split in New Tab, Attach To…, Feed ▸) and what a
bar button's menu does to its group (another icon, out of the bar,
immutable or mutable) are actions a key can run too. With no `args`, one
acts on the focused pane, or that pane's group; the command
palette and `termfiles msg action` run them so. A row's `args` can name
another:

| `args` | Acts on |
|---|---|
| none | the focused pane, or its group |
| `{ pane = "shell" }` | the pane a layout gave `name = "shell"` |
| `{ pane = { shown-in = "side" } }` | the tab the group named `side` shows |
| `{ group = "side" }` | the group named `side`, as a whole (a group's actions only) |

```toml
[[keymap]]
keys = "ctrl-alt-w"
action = "workspace::ClosePanel"
context = "Workspace"
args = { pane = { shown-in = "side" } }
```

A pane's action is always given a pane: a group only says where to find
one, so nothing acts on the whole of it by mistake. A new tab beside the tab
a group shows (`workspace::NewTerminalTab`, `workspace::NewFilesTab`) goes
into that group as `workspace::NewTerminalIn` puts one there, so a hidden or
empty group takes it too. What names nothing there now is reported in a notice
and does nothing: no pane of that name open, a hidden group or one with no
tab, a focused floating pane for a group's action.
`workspace::ToggleImmutable` is `workspace::ToggleImmutableGroup` with no
`args`, and `workspace::ToggleZoom` is `workspace::ToggleZoomGroup` with none.

### Conditions

A row's `context` is a condition, gpui's: names joined with `&&`, `||` and
`!`, and `A > B` for "B inside A". A row holds only where its condition
does; elsewhere the key goes to the next row that holds, or to the program
in a terminal. Besides `Workspace`, `Terminal` and `Files`, the window's
context says how each tab group a layout named is, `side` here:

| In `Workspace` | Holds when |
|---|---|
| `side.tabs == 2` | the group has 2 tabs (`!=` too; an empty group's own tab is not counted) |
| `side.empty` | it has no tabs |
| `side.hidden`, `side.shown` | it is hidden, or shown |
| `side.gone` | the dock no longer has it (an unkept group whose last tab went) |

They are in the `Workspace` context, so a condition joins them to
`Workspace` (`Workspace && side.empty`), or to a pane inside it
(`Workspace && side.empty > Terminal`, for a terminal while `side` is
empty). One key can then mean different things, a row for each:

```toml
[[keymap]]   # while side is empty, open a terminal in it and show it
keys = "ctrl-alt-t"
context = "Workspace && side.empty"
actions = [
  { action = "workspace::NewTerminalIn", args = { group = "side" } },
  { action = "workspace::ToggleGroup", args = { group = "side" } },
]

[[keymap]]   # once it has one, hide and show it
keys = "ctrl-alt-t"
action = "workspace::ToggleGroup"
context = "Workspace && !side.empty"
args = { group = "side" }
```

A number can only be compared for being equal or not: gpui's conditions
have no `<` or `>` on values (`>` is "inside").

The `.` is termfiles' own: gpui takes only letters, digits, `_` and `-` in
a name, so a row's condition has each `.` turned into `-` before gpui reads
it, and the window's context holds `side-empty` and the rest. A group name
cannot have a `-` of its own, so a condition can only mean one thing.

### Steps

A row can run several actions one after another: `actions`, a list of
`{ action, args, context }` in place of the row's own `action` and `args`.
Each step's `context` is a condition like a row's, asked just before that
step runs, after the steps before it have acted; a step without one always
runs, and one whose condition does not hold is passed over. A row has
`action` or `actions`, not both.

```toml
[[keymap]]   # a terminal in side, showing side if it is hidden
keys = "ctrl-alt-t"
context = "Workspace"
actions = [
  { action = "workspace::NewTerminalIn", args = { group = "side" } },
  { action = "workspace::ToggleGroup", args = { group = "side" }, context = "Workspace && side.hidden" },
]
```

Each step is sent from where focus is when it runs, as its own key
would be; a step that moves focus moves where the next one is sent
from.

## Layouts

A layout is which panes a window starts with and how they are arranged. Each
one is a file in `$XDG_CONFIG_HOME/termfiles/layouts/`, named by its file name:

```sh
termfiles --layout terminal     # layouts/terminal.toml; also -l terminal
termfiles --layout ./mine.toml  # a layout file anywhere: anything with a /
termfiles layout list           # the names there are
termfiles layout check work     # check layouts as a start would, without starting
termfiles                       # the config's `[layouts.default] start`,
                                # else layouts/default.toml if there is one,
                                # a file pane beside a terminal otherwise
```

A layout's name cannot contain a `/`, so an argument with one is always a
path, and an argument without one is always a name.

A layout of only a terminal, or only a file pane, makes termfiles work as a
terminal or as a file manager on its own; give it its own `app-id` and the
desktop treats it as an app of its own. Such a layout needs no split:

```toml
version = 1
app-id = "termfiles-terminal"
[root]
tabs = [{ terminal = {} }]
```

```toml
version = 1                                  # the format version; required
app-id = "termfiles"                         # the window's app id; default "termfiles"
window = { width = "70%", height = 760 }     # pixels, or a share of the screen;
                                             # default 1200 × 760

[root]
split = "horizontal"                         # side by side; "vertical" stacks
children = [
  { size = "30%", tabs = [{ files = { dir = "~", link = "home" } }] },
  { split = "vertical", children = [
      { tabs = [{ terminal = { dir = "~", link = "home" } }] },
      { size = 200, tabs = [{ terminal = { dir = "~/src", shell = "/bin/bash" } }] },
  ] },
]
```

- A node is a split (`split` and `children`) or a tab group (`tabs`). Splits
  nest. A tab group can also have a `name` of letters, digits and `_`,
  which a key binding finds it and tests it by (see
  [Conditions](#conditions)), and `keep = true` to
  [keep it](#kept-groups) when its last tab goes; a kept group may start
  with `tabs = []`. A named group can start `hidden = true`, and a kept
  one can hide while it is empty with `hide-empty = true`
  ([Hidden groups](#hidden-groups)). A group with an `icon` has a button
  in the window's bottom bar that hides and shows it
  ([The bar](#the-bar)), and one with `immutable = true` keeps its tabs
  ([Immutable groups](#immutable-groups)).
- A group shows its first tab, unless a tab says `shown = true`:
  `tabs = [{ files = {} }, { terminal = { shown = true } }]`. Focus
  starts on the tab the group with `focus = true` shows; one group at
  most has it. With none, it starts on the first terminal a group shows, in
  reading order, or else the first file pane.
- A split's child can have a `size`: pixels, or a percentage of that split.
  The percentages are shares of the split they are in, so in a nested split
  they are shares of its part, not of the window. Children without a size
  share what is left.
- A tab is one pane, or a [combined tab](#combined-tabs) with groups of its
  own. A pane is `files = { dir = ... }` or `terminal = { dir = ...,
  shell = ... }`, each also taking `link`, `name`, `attached-to`, `attached-to-all`, `feeds`
  and `shown`, or a [file log](#working-on-files), `log = {}`, a
  [chosen pane](#choosing-files), `chosen = {}`, or a
  [preview](#previews), `preview = {}`, or a [places pane](#places),
  `places = {}`, each of which takes `name`, `attached-to`, `attached-to-all` and `shown`, a
  preview also `path`, what it shows at the start, and a places pane
  `feeds`. Every field is optional, and `shell` defaults to the configured
  one.
- Where a file pane or a terminal starts: `dir` there always, or
  `default-dir` there unless termfiles is started on a folder
  (`termfiles <path>`, see
  [Opening from other applications](#opening-from-other-applications)),
  which it then starts in instead. With neither, it is as `default-dir`
  in the home directory. A saved layout keeps each under the key it was
  given with; one given neither is saved with `default-dir`.
- `args` at the top of the file says what paths the command line gives
  the layout, and what each must be: `"dir"` a folder, `"file"` a file,
  `"path"` either. A `dir`, a `default-dir` or a preview's `path` then
  names one as `"$args.N"`, counting from 0; a `dir` or `default-dir`
  only one that is `"dir"`. With `args`, the paths go only to the panes
  that name them, rather than starting every pane as one path does:

  ```toml
  version = 1
  args = ["path", "path"]       # termfiles -l two <path1> <path2>

  [root]
  split = "horizontal"
  children = [
    { tabs = [{ preview = { path = "$args.0" } }] },
    { tabs = [{ preview = { path = "$args.1" } }] },
  ]
  ```

  More paths than `args` names, or one that is not what it says, stops
  termfiles with an error. A path not given leaves what names it as if it
  named none: a preview empty, a `default-dir` at home. A `dir` naming
  one not given is an error, unless a `default-dir` beside it says where
  to start then (`dir = "$args.0", default-dir = "~"`). A save writes
  `"$args.N"` back, not the path given, so the layout stays one to give
  paths to.
- A file pane also takes `[files]`' keys for how it shows its rows:
  `files = { dir = "~", view = "list", columns = ["modified"],
  show-hidden = true, sort = { by = "modified", reverse = true } }`. Each one
  left out is as `[files]` says.
- `link` names a [link](#linked-panes): the panes given the same name are
  linked, however many and of whichever kind, and each name is a link of its
  own. The name is only a label within the file. Each pane starts in its own
  `dir`, and they follow each other from the first move on.
- `name` gives a pane a name for `attached-to`, `attached-to-all` and `feeds` to use, and
  for a key to [act on it](#a-pane-or-a-group-to-act-on) by.
  `attached-to` lists the panes it [closes with](#attached-panes):
  `files = { attached-to = ["shell"] }` closes when the pane with
  `name = "shell"` does. `attached-to-all` lists the panes it closes after,
  once all of them have closed. `feeds` lists what it [feeds](#feeding) which
  panes, one entry per feed: `{ dir = ["term"] }` its directory, which a
  file pane or a terminal follows and a preview shows, and, from a file
  pane, `{ cursor = ["pv"] }` the entry under its cursor, which a preview
  shows. `only = "last-focused"` in an entry feeds only the one of its
  panes focused last, instead of every one:

  ```toml
  { files = { name = "files1", feeds = [
    { dir = ["term1", "term2"], only = "last-focused" },
    { dir = ["term3"] },
    { cursor = ["pv"] },
  ] } }
  ```

A layout is checked strictly: an unknown key, a key of a pane on a
[combined tab](#combined-tabs) or the other way round, a node or tab that is
two things at once, percentages adding up to more than 100%, an `args`
entry that is not `"dir"`, `"file"` or `"path"`, a `"$args.N"` that `args`
does not name or that is not a folder where a folder goes, a `path` on a
pane that is not a preview, a `shell` on a file pane, an empty `link`,
`name` or name in a list, a `link` name on one pane alone, two panes
with one `name`, an `attached-to`, `attached-to-all` or `feeds` entry naming no other pane,
one pane in both `attached-to` and `attached-to-all`,
a feed with both or neither of `dir` and `cursor`, or naming no pane,
`cursor` fed by a terminal or to anything but a preview, `dir` fed to
a file log or a chosen pane, `sends-to` or `send` (the keys `feeds`
replaced, refused saying how to write them), `view`, `show-hidden`, `sort`,
`columns` or `preview-column` on a terminal or a file log, both `dir` and
`default-dir` (but beside a `dir` naming a path), a `dir`,
`default-dir`, `shell`, `link` or `feeds` on a file log, `tabs = []` in a group not kept, a `name`, `keep`, `hidden`,
`hide-empty`, `icon`, `immutable` or `focus` on a split, a group `name`
that is not letters, digits and `_`, an `icon` Lucide has no icon of,
`hidden` on a group with neither a `name` nor an `icon`, `hide-empty`
on a group with no `name` or not kept, two groups with one `name`, two
tabs `shown` in a group, `focus` on two groups, or on one hidden, with
no tabs, or in a combined tab that is hidden or not the one shown, a
`[[keymap]]` row with a key it does not know or missing one,
or an unknown version stops termfiles with an error that says where the
mistake is. So does naming a layout that does not exist.

A layout can have `[[keymap]]` rows of its own, written as the config
file's are (see [Configuration](#configuration)). They are laid over the
built-in keymap and the config file's, so a layout's row wins on the same
keys in the same context, and they hold for the window the layout opens. A
row whose action does not exist, or whose keys, context or `args` are wrong,
stops termfiles before the window opens, saying which row.

### Combined tabs

A tab can hold groups of its own, arranged as a window's are, so that panes
that belong together, such as places and the file pane they feed, are shown,
switched and closed as one tab. In a layout, it is a node in place of a pane:
a split (`split` and `children`), or a group (`tabs`).

```toml
[root]
tabs = [
  { split = "horizontal", children = [
    { size = "15%", tabs = [{ places = { feeds = [{ dir = ["files"] }] } }] },
    { tabs = [{ files = { name = "files" } }] },
  ] },
  { shown = true, tabs = [{ terminal = {} }] },
]
```

One is made on screen too: in [edit mode](#editing-on-screen), **Combine**
puts the groups chosen together into one tab, arranged as they are, where the
first of them is in reading order. **Separate Combined Tab**, in the
right-click menu of a pane in it and among a group's edit controls
(`workspace::SeparateCombinedTab`), takes the innermost one apart again: its
groups go where the tab was, or right of its group, if that has other tabs.
The groups keep their names, icons and sizes either way.

**Duplicate Combined Tab**, in the same menu
(`workspace::DuplicateCombinedTab`), opens a copy of the innermost one as the
tab after it: a pane like each in it, as a split opens one, in groups of the
same sizes. What the panes in it have between them (feeds, links,
attachments), the copies have between themselves, so a copy's places feed the
copy's file pane. To panes outside, a copy is as a split's new pane is. The
copy's panes and groups have no names, and its groups no icons, which are the
first's, and none of its groups is immutable.

Everything a group can do it can do in one: it has any number of tabs, one of
which may be a combined tab again, a name, an icon in [the bar](#the-bar), and
can be kept, hidden or made immutable. A tab written this way takes `shown` as
a pane does; the keys of a group (`name`, `icon`, ...) in it are for the group
in it.

- The tab has the title of the pane in it that had focus last, after an icon
  of its own, and shown again gives focus back to that pane. It has its bar with
  `[theme.title] hide-alone` too.
- Its `×` closes everything in it. Closing the last pane in it closes the tab.
- It can be floated by the button beside its `×`, and docked, dragged to
  another group and split off as any tab can.
- A tab is dragged into it, out of it, and from one to another, onto a group's
  tabs or beside a group. Let go close to the edge of a combined tab, it goes
  out of it, beside the group it is a tab of.
- A pane split in it stays in it. In [edit mode](#editing-on-screen), the
  controls are over the groups in it, and swap, merge and move across its
  edge: a pane moved into a group outside leaves the combined tab.
- Showing a group that is in a tab behind another, by its button or its key,
  brings that tab to the front.
- The lock of an [immutable group](#immutable-groups) holds in the combined
  tabs in it. One with an immutable group in it cannot be closed.
- Zoom fills the combined tab with the group, not the window.

### Kept groups

A tab group with `keep = true` stays when its last tab closes, is floated,
or is dragged away: it shows that it is empty, with a `+` in its title bar
to open a tab there again, until a tab comes back. Together with a key
binding that opens a pane in it, a layout can have a place that is always
there for a terminal, say:

```toml
version = 1

[[keymap]]
keys = "ctrl-alt-t"
action = "workspace::NewTerminalIn"
context = "Workspace"
args = { group = "side" }

[root]
split = "horizontal"
children = [
  { tabs = [{ files = { dir = "~" } }] },
  { size = "30%", name = "side", keep = true, tabs = [] },
]
```

A window with a kept group stays open when its last pane closes, since the
group is still there.

### Hidden groups

A named tab group can be hidden and shown again, by a key bound to
`workspace::ToggleGroup`. Hidden, it gives its place up to the groups beside
it; shown, it takes back the same place, at the size it had. Its panes go on
as they were meanwhile: a terminal's program keeps running. A layout can
start a group hidden with `hidden = true`.

```toml
[[keymap]]
keys = "ctrl-alt-s"
action = "workspace::ToggleGroup"
context = "Workspace"
args = { group = "side" }
```

Focus follows. Hiding the group that has it moves it back to the
pane that had it before it went into the group; showing a group gives it
to the tab the group shows, since a group is shown to be used. A pane
opened in a hidden group (`workspace::NewTerminalIn`) is hidden with it, and
the group stays hidden until its key shows it; a row of [steps](#steps) can
open a pane and show the group at one key.
A window whose every group is hidden stays open.

A kept group with `hide-empty = true` hides itself when its last tab
goes, so a place for a pane takes no room while it is empty, and starts
hidden if it starts empty. Nothing shows it again by itself: a tab opened
in it stays hidden with it, until its key shows the group, which
`workspace::ToggleGroup` does not do while the group is empty, there being
nothing in it to show. It needs a `name`, since a key bound to
`workspace::NewTerminalIn` or `workspace::NewFilesIn` is how a tab gets
into a hidden group.

```toml
{ size = "30%", name = "side", keep = true, hide-empty = true, tabs = [] }
```

### The bar

A group whose layout gives it an `icon` has a button in a bar along the
window's bottom, as Zed has: clicking it hides the group, and clicking it
again shows it, as `workspace::ToggleGroup` does (focus following as
it does there). The button is lit while its group is shown. A group in the
window's left half has its button at the bar's left, one in its right half
at the right; which half is read from where the group is in the layout's
splits, so a hidden group keeps its side. The bar is there while a group
has a button, and while a tab is being dragged. Its height is taken from
the groups along the window's bottom, and given back to them when it
goes: a group above them keeps its height.

Dragging a tab onto the bar (it lights up) puts the tab's group in it,
with the icon `[bar] default-icon` names (`app-window` unless the config
file says otherwise); the tab stays where it was. A button's right-click
menu has **Change Icon…**, which lists every icon in the palette, each
drawn beside its name, the one it has first, to be searched by name; and
**Remove from Bar**, which takes the button out (a hidden group with no
`name` is shown first, as nothing else could show it again). What the bar
has is saved with the layout, as each group's `icon`.

`icon` is the name of any of [Lucide](https://lucide.dev/icons)'s icons, as
its site writes them: `"square-terminal"`, `"folder"`, `"bot"`. The tooltip
calls the group by its `name`, or else by its icon. A group with an icon
can start `hidden = true` without a `name`, as its button can show it.

```toml
[root]
split = "horizontal"
children = [
  { size = "25%", icon = "folder", tabs = [{ files = { dir = "~" } }] },
  { tabs = [{ terminal = {} }] },
  { size = "30%", name = "side", icon = "square-terminal", hidden = true, tabs = [{ terminal = {} }] },
]
```

### Immutable groups

A group can be made immutable, so that its tabs and its button in the bar
stay as they are. While it is, no tab is opened in it (its `+`, a
`workspace::NewTerminalIn` key), closed (its `×`, or a pane it is attached
to closing), floated out, or dragged out, in, or along it; and its button
is not added to the bar, given another icon, or taken out. What is refused
is reported in a notice. It can still be hidden and shown, and resized, by the
line between groups or a Split beside it making room: its size is not
kept. Its panes are used as ever: a file pane moves about, a terminal
runs. A terminal in it whose shell ends gets a new shell in the same
place, in the directory it was last in, so the tab stays.

Its title bar shows a lock in place of the box with an arrow, and has no `+` or
`×`; clicking the lock makes the group mutable again. It is made
immutable, or mutable, from a pane's right-click menu (**Make Group Immutable** / **Make Group
Mutable**), from its button's menu in the bar, or with **Workspace: Toggle
Immutable Group** in the palette (`workspace::ToggleImmutable`, for the
group with focus). A layout starts one immutable with
`immutable = true`, and saving keeps it so.

```toml
{ size = "30%", name = "side", icon = "square-terminal", immutable = true, tabs = [{ terminal = {} }] }
```

### Editing on screen

Ctrl+Shift+E, or **Workspace: Edit Panes and Groups** in the palette
(`workspace::ToggleEditMode`), darkens each group shown a little and lays
rows of icon buttons over it; Esc (or the key again) takes them away.
Resting the pointer on a button shows its name and what it does, greyed
or not, with the key bound to it if a keymap row binds one. While they
are there, the groups take no clicks of their own; the palette and its
dialogs, drawn over them, still take Esc first. Over each group, in
strips:

- **The group**: choose it (a box, ticked once chosen; see below), rename
  it (a pencil: letters, digits and `_` as in a layout, for a key and a
  condition to find it by; another group's name is refused), its button's
  icon in [the bar](#the-bar) (giving it a button if it had none), and
  hide it (if its button or a key can show it again), and take the
  [combined tab](#combined-tabs) it is in, if any, apart. Its name and icon,
  and a lock if it is immutable, are shown above.
- **Swap**, double chevrons ← ↑ ↓ →: trades places with the group beside
  it that way, tabs, name, icon and all; each place keeps its size.
- **Size**, unfold and fold, across and along: wider, narrower, taller,
  shorter, a tenth of the split it is in at a time, taken from the group
  after it (or before, for the last), down to 80 pixels.
- **The tab it shows**: arrows ← ↑ ↓ → move it into the group beside as a
  tab there, and split, float and close do what its right-click menu and
  title bar do.

"Beside" is where the groups are drawn: the nearest group that way that
overlaps it across. An immutable group's swaps, moves, icon, float and
close are greyed. Each button is an action
(`workspace::RenameGroup`, `workspace::HideGroup`,
`workspace::SwapGroupLeft` and the other three, `workspace::WidenGroup`,
`workspace::NarrowGroup`, `workspace::HeightenGroup`,
`workspace::ShortenGroup`, `workspace::MovePaneLeft` and the other three),
in the palette too, for the group or pane with focus, and a key can
run one with or without the mode. What is changed is saved with the
layout as any change is.

Groups can be chosen, to act on together: a click on a group, off its
buttons, chooses it or deselects it, as its box does. A chosen group is
drawn in the accent color (`[theme] accent`) and outlined in it, in place
of darker, and numbered in the order chosen. One bar over the top of the
window acts on the groups chosen, saying how many are, with a check mark
after it that stops editing:

- **Equalize** (=): in each split, the places holding a chosen group
  share out their room evenly. Two groups in a row come out as wide as
  each other, the one between them keeping its width; a group beside a
  column holding another comes out as wide as the column.
- **Swap** (⇄), with two chosen: they trade places as the chevrons do,
  wherever they are.
- **Merge**: every tab of the groups chosen goes into the one chosen
  first, numbered 1; a group so emptied goes, its place to the groups
  beside it (a kept one stays, empty).
- **Combine**, with two or more chosen: puts them together into one
  [combined tab](#combined-tabs), where the first of them is. One in a
  combined tab already comes out of it, and what else is in that one stays:
  the new tab then goes where the first of those outside it is.
- **Hide**, **lock** (or unlock, once all are immutable), **close** (asked
  first) act on every one chosen; the last deselects them all.

A choice is of a place, not of the tabs in it, so after a swap the same
places are chosen. Groups are chosen only in the mode, and leaving it
deselects all. These are actions too (`workspace::ToggleGroupSelection`,
`workspace::ClearGroupSelection`, `workspace::EqualizeSelectedGroups`,
`workspace::SwapSelectedGroups`, `workspace::MergeSelectedGroups` into
the group it names, the bar's into the one chosen first,
`workspace::CombineSelectedGroups`,
`workspace::HideSelectedGroups`, `workspace::ToggleSelectedImmutable`,
`workspace::CloseSelectedGroups`).

### Saving a layout

Arrange the window as you like, then save it from the command palette
(Ctrl+Shift+P); neither command has a key of its own, but either can be bound:

- **Workspace: Save Layout** writes over the layout the window started from.
  A window started with no layout named, from the built-in one, saves to
  `layouts/default.toml`, which the same `termfiles` reads next time.
- **Workspace: Save Layout As…** asks for a name and saves to
  `layouts/<name>.toml`. The layouts there are offered too, to replace one.
  Afterwards, Save Layout writes to that one.

A save writes the splits, each split's sizes as percentages (so the layout
fits another window size), the tabs in each group, and where each pane is: a
file pane's directory, and the directory its shell is in now for a terminal.
A file pane keeps how it shows its rows where that differs from `[files]`
(`view`, `show-hidden`, `sort`, `columns`, `preview-column`); the rest it leaves
to `[files]`, so a pane shown as `[files]` says follows it when it changes.
Directories under your home are written with `~`. A terminal keeps a
`shell` only if its layout named one, so the others follow the config.
Linked panes get a `link`, numbered `"1"`, `"2"`, ... in reading order; a
link whose other panes are floating is left out, since they are. A pane
its layout gave a `name` keeps it, for the keys that name it; one that
others are attached to and has none gets a `name`, numbered the same way
past the names kept, and each pane its `attached-to` and `attached-to-all`; an attachment to a floating pane is left out. Feeds
are saved the same way, with `feeds`. A group the layout
named or kept keeps its `name` and `keep`, and a kept group with no tabs is
saved as `tabs = []`. A combined tab is saved with its groups, whether or
not it is the one shown. A hidden group is saved `hidden = true`. The tab each
group shows is saved `shown = true`, unless it is the first, and the group
of the pane that had focus last `focus = true`, unless focus
would start there anyway.

Only `[root]` is rewritten. Everything else in the file stays as you wrote
it, comments included: `app-id`, `[window]`, `[window.layer-shell]`.

### Layer shell

On Wayland, a layout can open its window as a layer-shell surface instead
of an ordinary window: pinned to edges of the screen, on a layer above or
below ordinary windows, the way a dock, a drop-down terminal or a wallpaper
is. A drop-down terminal across the top of the screen:

```toml
version = 1
app-id = "termfiles-dropdown"

[window]
width = "100%"
height = "40%"

[window.layer-shell]
layer = "top"                      # "background", "bottom", "top" (default), "overlay"
anchor = ["top", "left", "right"]  # the edges it is pinned to; none centers it
keyboard = "on-demand"             # "none", "exclusive", "on-demand" (default)
margin = [0, 0, 0, 0]              # pixels: top, right, bottom, left
exclusive-zone = 0                 # pixels other windows keep clear of; -1 draws
                                   # over others' zones; left out, none
namespace = "termfiles-dropdown"   # what compositor rules match; default the app id

[root]
tabs = [{ terminal = {} }]
```

Every field is optional; an empty `[window.layer-shell]` is enough. The window
has no title bar. Layer shell needs a compositor that supports
`zwlr_layer_shell_v1` (Sway, Hyprland, niri and KDE Plasma do; GNOME does not).
Without one, or outside a Wayland session, termfiles stops with an error
rather than opening an ordinary window.

A key of the compositor's can hide it and show it again, its shells running on
(see [Messages](#messages)). In niri, with the layout above saved as `dropdown`:

```kdl
spawn-at-startup "termfiles" "--hidden" "--layout" "dropdown"
binds {
    Mod+Grave { spawn "termfiles" "msg" "--to" "dropdown" "toggle"; }
}
```

`--hidden` starts termfiles with no window, until a message shows it. Its panes
are made then, so the shells start with the first showing.

## Linked panes

Panes can be linked, so each follows the others' directory: `cd` in a shell
and the linked file panes show where it went, and the linked shells change to
it; open a directory in a file pane and the rest follow it. A link holds any
number of panes, of either kind: two terminals, two file panes, or a terminal
with several file panes.

To link, right-click a terminal or a file pane and choose **Open Linked
Terminal** or **Open Linked File Pane**. The new pane opens beside it, in the
same directory, and joins its link, so opening from a linked pane adds to the
group rather than starting another. To link panes already open, choose **Link
With…** and one of the other panes: it joins the link of the pane the menu is
of, and goes to its directory. The panes linked with it are marked ✓, and
choosing one of those takes it out.

Every member's title shows the link's number (`⇄1`). A pane is in one link at a
time, so one chosen for another link leaves the one it is in. It also leaves it
by closing, or by **Unlink**, which keeps it open where it is; a pane left alone
stops showing the number. Links are saved with the layout,
and a layout can make them itself with `link` (see [Layouts](#layouts)).

Only a move a pane makes itself is passed on. A pane that moved because the
link told it to does not pass that on again, so a move reaches each member
once and nothing bounces back.

A file pane follows by being told where to go. A shell following needs the
shell's help, since only a shell can change its own directory: nushell, bash,
zsh and fish each have a script in [`shell/`](shell), and termfiles starts
them so that it runs, with your own config left as it is:

| Shell | Started with | Runs |
|---|---|---|
| nushell (`nu`) | `--config <file>` | your `config.nu`, then the script |
| bash | `--rcfile <file>` | your `~/.bashrc`, then the script |
| zsh | `ZDOTDIR=<dir>`, put back to yours before your files run | your `.zshenv` and `.zshrc`, then the script |
| fish | `--init-command 'source <script>'` | your config, then the script |

The script runs last, so what your config does at startup cannot undo its key
binding. In bash and zsh it also marks where each prompt starts, where what
is typed starts, and where a command's output starts and ends (OSC 133);
the terminal uses the marks to go from prompt to prompt. fish and nushell
make them themselves.

termfiles writes those files under `$XDG_RUNTIME_DIR/termfiles/shells/` when
it first starts each shell. A terminal runs nushell unless `[terminal] shell`
or the layout names another, whatever `$SHELL` says. The shell then moves at
once while it is at its prompt — whatever is typed on the line stays — and,
while a program runs, just before the prompt after it. Any other shell is still
followed by the panes linked with it, or that it feeds, but does not
follow other panes.

The script is a small protocol any shell could implement, over
[`termfiles msg`](#messages). termfiles starts the shell with `TERMFILES_BIN`
(its executable), `TERMFILES_TO` (its pid), `TERMFILES_TERMINAL` (the
terminal's id) and `TERMFILES_CD_WAITING` (a file's path, in the runtime
directory). The shell sends `shell-ready <terminal>` once, to say it takes
part. When a pane linked with it, or [feeding](#feeding) it, moves, or a link
to a folder is opened in it, termfiles keeps the directory (one that comes before `shell-ready` too,
sent once it comes), and the shell asks for it with `take-cd <terminal>`,
which replies with the directory, and changes there. It asks on F17, which
termfiles sends if its line editor is reading keys when the move comes;
while a program runs, termfiles makes the file `TERMFILES_CD_WAITING`
instead, and the shell asks from a hook that runs before each prompt and
looks for the file, so a prompt with nothing waiting starts no process.
Asking takes the file away. Where to go is never written to disk.

## Feeding

A pane can feed others, one way: they follow it, and it does not follow
them. What it feeds is one of two things:

- **Its directory**, which a file pane or a terminal it feeds follows, and
  a preview shows. A file pane and a terminal can feed it.
- **The entry under its cursor** (a file or a folder), which a preview
  shows. Only a file pane can feed it.

What each kind of pane can feed, and take when another feeds it:

| Pane | Feeds | Takes |
|---|---|---|
| File pane | `dir`, `cursor` | `dir` (follows it) |
| Terminal | `dir` | `dir` (follows it) |
| Preview | nothing | `dir`, `cursor` (shows it) |
| Places pane | `dir` (the folder clicked) | nothing |
| File log, chosen pane | nothing | nothing |

The right-click menu offers only what the pane can feed, the panes listed
are only those that take it, and a layout feeding anything else is
refused. A key bound to Feed on a pane that cannot feed that says so in a
notice.

Right-click the pane and choose **Feed ▸ Directory To…** or **Feed ▸
Entry Under Cursor To…**: the panes that can take it are listed, each
marked with how it is fed (✓ always, ◐ only when it is the one focused
last). Choosing one asks how it is to be fed: **Always**, **Only when it is
the one focused last** (of the panes fed that way, which the row names),
or **Not at all**.

**Feed ▸ Show Feeds** (**Workspace: Show Feeds** for the focused pane, a
preview included; `workspace::ShowFeeds`) shows what the pane feeds and what
feeds it: it is tinted, and each of those panes is outlined, with a card
saying which way the feed goes, what it carries, and whether it comes only
when that pane is the one focused last. A pane that is not on screen (behind
another tab, or in a hidden group) is named on the card of the pane chosen.
Esc or a click anywhere takes it all away, as does choosing Show Feeds again.

A pane feeds its directory when it moves by itself, and when it gains
focus, so clicking into it brings the panes it feeds round to it. A file
pane feeds the entry under its cursor as you move the cursor, by a key, a
click or a search, and when it gains focus; where a listing puts the
cursor (a pane's first, a folder just entered, a file just made) is
not fed. A pane that moved because it was fed does not feed that on, so
two panes can feed each other without a move bouncing back.

For example, two file panes in different directories can both feed their
directory to one terminal, and the terminal feed its own to the one of
them focused last: click into either file pane and the terminal goes
there; `cd` in the terminal and only that file pane follows, while the
other stays where it is. A file pane feeding a terminal that feeds nothing
back is a terminal that follows it, and not the other way.

A pane can have any number of feeds: a file pane can feed its directory to
two terminals, only the one of them focused last, and to a third always,
and the entry under its cursor to a preview.

**Split** opens another pane like the one right-clicked (a file pane or a
terminal), in its directory, beside it, and puts it in that pane's place in
the feeds, both ways: every feed reaching it reaches the new one too, only
the one of the two focused last, and the new pane feeds what it does, the
same way. Starting from a file pane and a terminal feeding each other,
splitting the file pane gives the example above. **Split in New Tab**
(`workspace::SplitPaneInTab`) does the same, but opens the new pane as the tab
after that one, in its group, where the `+` after the tabs opens a pane that has
no part in the feeds. To have only splits, leave the `+` out with
`new-tab-button = false` in `[theme.title]`. Split is off for a pane
that a feed reaches together with others at once: that feed wants all of
them to follow, which turning it to the last focused would undo, so it
wants another arrangement.

Feeding sits beside [links](#linked-panes), which remain the quick way to
have every pane follow every other. A layout keeps feeds with `name` and
`feeds` (see [Layouts](#layouts)).

## Previews

A preview pane shows what one file or folder holds: a folder's entries
(folders first), an archive's entries (as bsdtar lists them), an image,
Markdown drawn as a document, a PDF's pages (told by what the file
starts with, whatever its name), or text, highlighted by what its name says
it is (Rust, Python, TOML, shell and some thirty more), or a sound or a video, to be
played ([below](#sounds-and-videos)). Colors, PDFs and playing can be
[left out of a build](#leaving-features-out). Of a long text, the
first 256 KiB is shown; of a long folder or archive, the first 2000
entries. A file that is not text (a NUL in its start, or not UTF-8) shows
its size only, as does a named pipe, a socket or a device, which is never
opened. A header names the path and what kind it is.

A PDF's pages are one below the other, as wide as the pane: scroll through
them, or drag the scrollbar. A page is drawn as it comes into view, and is
white until then. It is drawn as large as it is shown, however high it is.

Text and Markdown can be selected: drag over it, or double-click a word
and triple-click a line. Ctrl+C copies the selection, and Ctrl+A selects
all of it, once the text has been clicked (see
[Because of a library](#because-of-a-library)).

It shows nothing until it is given a path:

- **Drop** a file on it, from a file pane or from outside the window; it
  shows the first of them. Nothing is moved or copied. A terminal's link to a
  file can be dropped too (see [Dragging links](#dragging-links)).
- **Feed** it the entry under a file pane's cursor: a file pane that
  feeds it that (`feeds = [{ cursor = [...] }]`, or Feed ▸ Entry Under
  Cursor To…, see [Feeding](#feeding)) shows it the entry you move the cursor
  to, by a key, a click or a search, and the one it is on when the pane
  gains focus. Where a listing puts the cursor (a pane's first, a
  folder just entered, a file just made) is not fed, so a preview stays
  empty until a cursor is moved or a pane is clicked into, and shows a
  folder you enter until you move in it. Several file panes can feed one
  preview: the latest move is shown. A pane can also feed a preview its
  directory, which it then shows.
- **Open in Preview** on a file in a file pane's right-click menu (or
  Files: Open in Preview, `files::OpenInPreview`): a preview pane of its own
  opens to the right of the file pane, showing the file under the cursor. It
  is a new pane each time, so another preview keeps what it shows; it is fed
  nothing, and shows that file until something else is given to it.

Workspace: New Preview Pane (`workspace::NewPreview`) opens one, and a
layout places one with `preview = {}`, named for `feeds`:

```toml
children = [
  { tabs = [{ files = { default-dir = "~", feeds = [{ cursor = ["pv"] }] } }] },
  { tabs = [{ preview = { name = "pv" } }] },
]
```

### Sounds and videos

A file named as a sound or a video (mp3, flac, ogg, opus, wav, m4a and others;
mp4, mkv, webm, mov, avi and others) is played in the preview, by ffmpeg. It
starts paused, as a preview that follows a cursor would otherwise play each
file it passes: a video shows its first picture, and a sound its cover, if it
has one, with its title and artist.

Below it are a button to play and pause it, how far it is, a bar to click or
drag to go elsewhere in it, how long it is, and a button to mute it. A click on
the picture plays and pauses too, and so do these keys while the pane has
focus:

| Key | |
|---|---|
| Space | Play, or pause |
| ←, → | Five seconds back, or on |
| M | Mute, or unmute |

At its end it stops, and plays from its start again. It goes on playing while
its pane is behind another tab or hidden, and stops once the preview shows
another file or is closed. A preview muted stays so for the files it shows
next.

## Places

A places pane lists folders to go to, as a file manager's side panel
does. A click on one [feeds](#feeding) it as a directory: the panes it
feeds go there (a file pane, a terminal) or show it (a preview), as they
would follow a pane's own directory. Choose them as for any pane:
right-click the places pane and choose **Feed ▸ Directory To…**. Until it
feeds one, a click says so in a notice. The folder clicked last is picked
out.

The folders are `dirs` in `[places]` in the config file, in order, each a
path (`~` is the home folder) or a table of its `path`, the `name` it is
shown by (its folder's name, unless given) and a Lucide `icon` (`folder`,
unless given). Without `dirs` it lists the home folder, those of the
desktop's own folders that exist (Desktop, Documents, Downloads, Music,
Pictures, Videos, as `~/.config/user-dirs.dirs` names them), and `/`.

Under them, after a line, are the drives that can be taken out: USB sticks,
external disks, cards and discs, and whatever else the desktop mounted under
`/run/media` or `/media` from a disk. They come and go by themselves. One that
is plugged in and not mounted is fainter, and a click on it mounts it and goes
there. A drive with no name is shown by its size. A drive is clicked, dragged onto
another pane and gone to by keys as a folder is, but it is not renamed, moved
or taken off. Drag one up among the folders to keep it as one of them, which
stays there once it is unmounted. A drive that is a folder listed already is not
listed again.

**Eject**, in a drive's right-click menu (`places::Eject`, for the outlined one),
unmounts it, and turns it off, or puts the disc or card out. A notice says to
wait, and then that it can be unplugged: what was written to a slow drive can
take minutes to be on it. Where another part of the same drive is still
mounted, the notice says so, and the drive stays on. A drive in use is left as
it is, and the notice names the terminals in it, or else the programs that
have a file on it open. An encrypted drive is locked again. Eject is there for
a folder of the list that a drive is mounted on, too.

Mounting and ejecting are done by udisks2, the service desktops use for it,
which may ask for a password. Without it, only drives already mounted are
listed, and Eject is off.

The row of a drive, and of any folder a file system is mounted on (`/`, a disk
mounted on `/mnt/data`), says how full it is: what is free, at the right, where
the name leaves room for it, and a bar under it as long as the drive is full,
in the color of an error (`[theme.files]` `error`) once more than 90% is. Hold
the pointer over the row for what is used and the whole. Another folder says
nothing, nor does another part of the disk `/` is on (a btrfs subvolume). It is
read again every 30 seconds while the pane is on screen.

They can be edited in the pane:

- **Add**: drop a folder on it, from a file pane or another application. A
  line shows where it goes. One listed already is moved there. The folder
  itself is not moved.
- **Move**: drag one up or down the list.
- **Open elsewhere**: drag one onto another pane. A file pane goes into the
  folder, a preview shows it, and a terminal types its path. The folder is
  never moved or copied, whichever keys are held.
- **Rename**: right-click it and choose **Rename**, and type in its row the
  name to show. Enter or a click elsewhere sets it, and Escape leaves it. Left
  empty, it is the folder's own name again. The folder itself is not renamed.
- **Change Icon…**, in the same menu, lists every Lucide icon, to search by
  name.
- **Remove**: right-click it and choose **Remove … from Places**. The folder
  itself is not touched.

While the pane has focus, one of the places is outlined, and keys act on it:

| Key | |
|---|---|
| ↑ ↓ | Move the outline |
| Home, End | To the first, the last |
| Enter | Feed it, as a click does |
| Alt+↑, Alt+↓ | Move it up or down the list |
| F2 | Rename it, as shown here |
| Delete | Take it off the list; the folder itself is not touched |

The config file is not written. The list goes to
`~/.local/share/termfiles/places.toml` (under `$XDG_DATA_HOME`, if set), and
from then on it is what is listed, whatever `dirs` says. It is written as
`[places]` is in the config file, so it can be copied there, for the names
and icons too. **Reset Places** in the right-click menu (`places::Reset`) goes back to the
config file's folders, and keeps the edited list beside it as
`places.toml.old`.

**Open Places Pane**, in the right-click menu of a file pane or a terminal
(**Workspace: Open Places Pane** for the focused one; `workspace::OpenPlaces`),
opens a narrow one at its left that feeds it, and gives it focus. It closes
once the pane, and every pane split from it, have closed. If a places pane
feeds the pane already, that one gets focus instead, shown if it was hidden.

Workspace: New Places Pane (`workspace::NewPlaces`) opens one that feeds
nothing yet, and a layout places one with `places = {}`, its `feeds` naming
the panes:

```toml
children = [
  { size = "15%", tabs = [{ places = { feeds = [{ dir = ["files"] }], attached-to-all = ["files"] } }] },
  { tabs = [{ files = { name = "files" } }] },
]
```

With `attached-to-all` it stays while the file pane, or any pane split from it,
is open, and closes with the last (see [Attached panes](#attached-panes)).

## Attached panes

A pane can be attached to others, so that it closes with them: a small file
pane kept beside a terminal goes when the terminal does. Right-click the pane
and choose **Attach To…**, one of the other panes, and when to close with it:

- **As soon as it closes** (marked ✓ in the list of panes).
- **Once it and the others have all closed** (marked ◐): the pane stays for as
  long as any pane marked so does, and goes with the last. A pane
  [split](#feeding) from one of them, in a new tab or not, is waited for too.
- **Not at all**.

The second is for a pane that is of no use by itself, such as a
[places pane](#places) beside the file panes it feeds: split one, close either,
and it stays, and closing the last file pane closes it too.

**Show Attachments**, under it (**Workspace: Show Attachments** for the focused
pane; `workspace::ShowAttachments`), shows what closes with what: the pane is
tinted, and each pane that closes when it does, or that it closes with, is
outlined, with a card saying which. A pane that goes only because another one
does says through which, one that waits for others says for which, and one that stays, its group being
[immutable](#immutable-groups), says so. A pane that is not on screen is named
on the card of the pane chosen. Esc or a click anywhere takes it all away, as
does choosing it again.

An attachment goes one way. A file pane attached to a terminal closes with
it, and closing the file pane leaves the terminal. Attach the two to each
other and they close together; attach three in a ring (a to b, b to c, c to
a) and closing any one closes all three, since each close sets off the next.
A pane closes with what it is attached to however that closes: its ×, its
shell exiting, or as part of another attachment.

A layout keeps attachments with `name`, `attached-to` and `attached-to-all` (see
[Layouts](#layouts)).

## Messages

A running termfiles can be told what to do from outside, by a script or a
compositor key binding:

```sh
termfiles msg action workspace::NewTerminal  # run an action, as its key would
termfiles msg action workspace::ClosePanel '{ pane = "shell" }'  # with args
termfiles msg save-layout                    # Save Layout
termfiles msg save-layout dropdown           # Save Layout As, without asking
termfiles msg toggle                         # hide the window, or show it again
termfiles msg hide                           # hide it
termfiles msg show                           # show it, or give it focus
termfiles msg close                          # close the window
termfiles msg info                           # its pid, layout and app id
termfiles msg list                           # every termfiles running
```

A terminal's shell also sends `shell-ready` and `take-cd`, to follow other
panes ([Linked panes](#linked-panes), [Feeding](#feeding)); they
are not meant to be sent by hand.

With one termfiles running, that is the one a message goes to. With more,
say which with `--to` (`-t`): a layout's name (`--to dropdown`), or a pid
when several run the same layout. A window started from the built-in
layout is `default`.

`hide` takes the window off the screen while its shells, and copies under
way, go on; `show` brings it back as it was, with focus where it was. A name
being typed is set as it hides, and an open dialog stays open. A terminal whose
program ends meanwhile is closed once the window is shown; if no pane would be
left, termfiles ends. While it is hidden, `show`, `toggle`, `save-layout`,
`info` and `close` work, and an `action` is refused.

`action` takes the names in [Configuration](#configuration)'s table and
runs the action where focus is, so a terminal's action acts on the
terminal that has it. An action that nothing there handles is refused
instead of doing nothing, and one that goes wrong as it runs (no pane of
that name, an immutable group) replies with what its notice says. A word after the name is the action's `args`,
written as a keymap row writes them, braces and all or without them
(`'pane = { shown-in = "side" }'`): a pane or a group to
[act on](#a-pane-or-a-group-to-act-on), or the group of
`workspace::NewTerminalIn`, `workspace::NewFilesIn` and
`workspace::ToggleGroup`. One word, so quote it for the shell. `msg` prints what the window replied and exits 0
when it worked, 1 when it did not.

Each termfiles listens on `$XDG_RUNTIME_DIR/termfiles/<pid>.sock`. A
message is one line of JSON, a list of strings (`["action",
"workspace::NewTerminal"]`), and the reply is one line too:
`{"ok":true,"output":""}`.

## Choosing files

`termfiles pick` opens termfiles as a file chooser: a window on a file
pane, with a bar above it saying what is being chosen. What is chosen is
printed, a path a line, or written to `--output`, and the window closes;
closed without choosing, it prints nothing and exits 1.

```sh
termfiles pick                         # a file, starting here
termfiles pick --multiple ~/Pictures   # files, starting in ~/Pictures
termfiles pick --directory             # a folder
termfiles pick --save ~/notes/new.md   # a place to save, new.md offered
```

- **A file**: Enter or a double click on one chooses it; with `--multiple`
  (`-m`), the selection's files with it (Ctrl+A, Space with vim's keys).
  Ctrl+Enter, or Choose, chooses what the pane has. An archive is chosen as
  a file, not entered (Open as Folder still enters it).
- **A folder** (`--directory`, `-d`): go into it, and Choose (Ctrl+Enter)
  takes the folder the pane is in; with `--multiple`, the folders selected,
  if any are.
- **From more than one folder**, with `--multiple`: Add (Shift+Enter) keeps
  what the pane has, files or folders, and choosing goes on elsewhere. The
  bar shows what was added (Clear takes it back), and what is chosen at the
  end comes with it. A **chosen pane**, to the file pane's right, lists
  each one added: Remove takes it back, and a click on it shows it in the
  file pane. A layout places one with `chosen = {}`, and Picker: Open
  Chosen Pane (`picker::OpenChosen`) opens one.
- **A place to save** (`--save`, `-s`): type the name in the bar (Enter on
  a file puts its name there), and Save (or Enter in the name) takes it in
  the folder the pane is in. A name already taken is reported, and Save again replaces
  it.

The keys are the built-in ones; the bar and the chosen pane name the keys
the keymap binds now, so a row that binds Choose or Add elsewhere shows
there.
The path given is where to start: a folder, or a file to start in its
folder (for a save, the name offered). The window is one file pane (with a chosen
pane, for `--multiple`), under the app id `termfiles-picker`, for a
compositor rule to float it by; `--layout` opens a layout instead,
choosing from the file pane used last, and so does the config's
`[layouts.default.pick]`, a layout for each kind of pick: `save`,
`directory`, `multiple`, `multiple-directory`, and `any`
for any left out (see [Configuration](#configuration)). A layout with a
chosen pane has to place it, `chosen = {}`. Choose, Cancel, Add, Clear and
Open Chosen Pane are `picker::Choose`, `picker::Cancel`, `picker::Add`,
`picker::ClearAdded` and `picker::OpenChosen`, bound in the `Picking`
context, which the window has only while choosing.

### As the desktop's file chooser

An app asking for a file through the desktop portal (for example, a
browser's Open or Save dialog) can get termfiles through
[xdg-desktop-portal-termfilechooser](https://github.com/boydaihungst/xdg-desktop-portal-termfilechooser),
which runs a wrapper script. termfiles has one,
`shell/termfilechooser-wrapper.sh`, installed by the flake as
`share/termfiles/termfilechooser-wrapper.sh` (running that termfiles). With
Home Manager, the module sets all of this up (see
[With Nix and Home Manager](#with-nix-and-home-manager)). Otherwise,
in `~/.config/xdg-desktop-portal-termfilechooser/config`:

```ini
[filechooser]
cmd=/path/to/termfilechooser-wrapper.sh
default_dir=$HOME
create_help_file=0
```

`create_help_file=0` is needed for saving. Without it the portal (1.4.3)
first writes a file of instructions at the name offered, for file managers
that can only choose a file that is there: termfiles then says the name is
there already, and saving under another name fails and leaves that file
behind.

and the portal chosen for file choosing, in
`~/.config/xdg-desktop-portal/portals.conf` (or your desktop's
`<desktop>-portals.conf`):

```ini
[preferred]
org.freedesktop.impl.portal.FileChooser=termfilechooser
```

The portal reads its config only as it starts, so restart it after changing
the config (and an app's dialog that does not open at all says why in
`journalctl --user -u xdg-desktop-portal-termfilechooser`):

```sh
systemctl --user restart xdg-desktop-portal-termfilechooser
```

## Known limitations

### Configuration

- **Changes apply on the next start.** The file is read once, at startup.
- **A built-in binding cannot be removed**, only bound to another action by
  a row of your own.
- **The panes' rounded corners are painted over, not clipped.** gpui clips
  to rectangles only, so each docked group's four corners are covered in the
  `pane.gap` color, as gpui-kit's own `RoundedFrameCover` does for scroll
  viewports (gpui-kit 0.7.3). The color is solid: a background that is not
  one color (a gradient) would show the corners as notches of `pane.gap`.
  A collapsed group (only its tab bar) is rounded by its bar alone.
- **Not everything can be themed yet.** The dock's dividers, drop zones and
  menus are drawn by gpui-kit (0.7.3), which takes only part of the `[theme]`
  colors: they follow `[theme.pane]`, `[theme.title]` and `[theme.button]`,
  the rest of its palette stays its own dark one. The terminal's
  256-color palette is the built-in one.
- **A group of one pane with `title.hide-alone` has no title bar, and so
  none of its controls.** Its pane is dragged by a strip 8px tall along its
  top, where a grip shows under the pointer, and which the pane takes no
  press in (a terminal does not select text from it). No tab is dropped on a bar it does not have: one dropped on its
  middle with Shift joins it, and brings the bar back. It closes, floats, opens a tab beside it
  and zooms from the command palette (**Workspace: Close Pane**, **Float
  Pane**, **New Terminal Tab**, **New File Pane Tab**, **Toggle Zoom**) or
  keys bound to those, and zooms and is made mutable again from its
  right-click menu too.
  An empty group, and a collapsed one, keep their bar.

### Terminal

- **Blocks, going from prompt to prompt, copying or saving an output and
  folding output need the shell's marks** (OSC 133). A shell other than nushell,
  bash, zsh and fish has none unless it makes them itself, and neither has a
  bash without readline (which does not run the script) or a nushell with
  `shell_integration.osc133` turned off: Ctrl+Shift+Up then does nothing,
  and the menu has no Copy Output or Save Output As…. None of them works in
  a program with a screen of its own (vim, less), which has no scrollback,
  and folds are not shown while one runs.
- **An output being saved is written until its command ends**, however large
  the file gets: `yes` fills the disk if it is let. Quitting termfiles, which
  ends the command, can lose the last half second of it.
- **What a program clears from the screen is not saved** with its output, if
  it had not scrolled off by then.
- **A fold holds the rows there were when it was made**: a command still
  running goes on printing below its folded line.
- **The scrollback is limited by memory, not by rows**: 64 MiB for each
  terminal, taken as it fills. That is some 95,000 rows in a pane 80 columns
  wide, 64,000 in one of 120 and 38,000 in one of 200, and it cannot be set.
- **The oldest rows of a long output are gone for good**: Copy Output, Save
  Output As…, Show Whole Output and Select All have only the 10,000 or so
  that are left. How many are kept cannot be set.
- **Some long outputs are not cut to 10,000 rows**, and can still push the
  commands before them out of the scrollback: one with links (OSC 8), very
  many colours, or many emoji or letters made of several characters among its
  last 10,000 rows, if it has an image there too or for as long as the mouse
  button is held down in the pane; and any in a shell without marks. See [Because of a library](#because-of-a-library).
- **A long output with links is slower than others**: past 10,000 rows, one
  such as nushell's `ls` takes over half as long again, and stops for some
  0.06 s every 5,000 rows, as those to keep are printed again.
- **An output is limited to fewer rows than `output-rows` in a low pane**:
  five less than the pane has, for the command and the next prompt to be in
  view with it, though never under three.
- **A selection scrolls only the output it was begun in**: dragged from
  elsewhere into another output shown only in part, it can end only at a row
  in view there. Rows hidden between its two ends are selected with the rest.
- **A menu the shell itself draws is limited like any output** (nushell's
  `input list`), as the shell is then running no program.
- **Ctrl+Shift+R, Ctrl+Shift+Up and Ctrl+Shift+Down never reach the program**
  in the terminal, which some editors bind, and the keymap has no way to give
  them back.
- **A search goes to the last 100,000 matches alone**, with a `+` after how many
  there are: a regular expression such as `.` is found at every character.
- **A regular expression is looked for in one line at a time**, so none matches
  over several, and it has no look-around or backreferences (it is the `regex`
  crate's).
- **Searching a full scrollback takes a moment**: some 0.2 s for 64,000 wide
  rows as the bar is opened or the pane gets another width, and up to 0.1 s for
  each letter typed.
- **Programs that use the mouse get whole wheel notches**, so in vim or
  less a touchpad scrolls by rows, as those programs do.
- **Shift+click never reaches the program.** While a program tracks the
  mouse, Shift always makes the terminal select text instead, as in xterm.
  Programs that bind Shift+click themselves (a Neovim `<S-LeftMouse>`
  mapping, Emacs `S-mouse` bindings) do not get it. The standard way for a
  program to ask for Shift events, XTSHIFTESCAPE (`CSI > 1 s`), is not
  exposed by libghostty-vt 0.2.2.
- **No context menu while a program tracks the mouse.** The right button
  goes to the program then, and the menu is not offered at all — Shift does
  not bring it back, since the menu opens before the terminal sees the
  click. Use the key bindings instead, and Ctrl+Shift+click for a link.
- **Only some kinds of link open**: `http`, `https`, `ftp`, `file` and
  `mailto`. Whatever runs in a terminal can print a link, and an address of
  another kind can start a program to its liking. One marked with OSC 8 can
  still be copied, from the menu. A `file` link to another machine (from `ls
  --hyperlink` over ssh) is refused.
- **A link to a file with a control character in its path neither opens nor is
  dragged**: typed into a terminal, the character could be taken for a key.
- **An address written out ends at the first character outside ASCII**, so
  that Japanese text right after one is not taken into it. One with such
  characters in it, not percent-encoded, is cut short there. Nor is an
  address without its scheme (`example.com`) a link, or a file's path.
- **An address a program breaks over rows itself is cut at the row's end**:
  only the terminal's own wrapping is seen through. A link marked with OSC 8
  is whole either way.
- **Ctrl pressed with the pointer still underlines a link only in the
  focused terminal.** In another, the pointer has to move first; the click
  works all the same.
- **A block cursor hides the character under it**, or the half of a wide one
  that it is on. The other shapes (`[terminal.cursor]`) leave it to be read.
- **What is typed after a paste waits behind it**, Ctrl+C included: if the
  program is not reading, a large paste cannot be cut short but by closing
  the pane. Once 16 MiB wait for the program, what is sent after that is
  dropped, with a warning in the log.

### File pane

- A file's icon goes by its extension alone (its contents are not read),
  so a file with none, or one not known, has the plain file icon. A link
  has the link icon, and one to a directory the folder icon, like the
  directory itself.
- What is changed in an archive reaches the archive file only when it is
  unmounted (once no pane is in it, or at quit), and writing it back rewrites
  the whole archive: for a large one, a while after the last pane leaves.
  Another program reading the archive before then sees it unchanged.
- What was copied in an archive since left pastes only in the same termfiles:
  the paths on the system clipboard are those of the mount, which is gone for
  a terminal or another application.
- Moving a file out of an archive, or into one, can be undone only while
  the archive is open: the undo does not mount it again.
- `[confirm] archive` asks only on leaving an archive: quitting termfiles, or
  closing its last pane (which closes the window), writes back what changed
  without asking.
- `[confirm]` covers what a file pane does; what a program in a terminal
  does to files is its own business (inside an archive it is still asked
  about on leaving, as a change).
- The file log is kept only while termfiles runs (nothing is written to
  disk), its latest 1000 entries, and only for what a file pane does: what
  a program in a terminal does to files is not in it.
- **An undo can stop partway.** It checks all its steps first, but if the
  files change while it runs (or a disk fills up), it stops at the first step
  that fails. The part it did can be taken back, as an operation's.
- A file made with folders on the way to it (`src/new.rs`) takes only the file
  when undone; the folders stay. In an archive there is no trash, so what was
  copied or made there cannot be undone. A folder moved to another filesystem
  whose original could not be removed whole is left in both places, with no
  undo: the copy is the whole one.
- `[name-taken]`'s Replace is not offered in an archive (there is no trash
  there to put the one replaced in), nor for a split archive's name.
- A file in an archive cannot go to the trash (the trash for another file
  system is at its top, which would be inside the archive); it can be
  permanently deleted.
- Going up (`cd ..`) from the top of an archive in a terminal goes to the
  directory the mounts are in, not to where the archive is, and a file pane
  linked with it follows it there. With `[terminal] cd-up-to-archive-dir =
  true` the shell is moved on to where the archive is, as a linked pane asks
  it to, and the panes it moves are told it went there (`cd -` then comes
  back to the mounts' directory). That needs a shell that runs termfiles'
  script (see [Linked panes](#linked-panes)), and going up further in one
  step (`cd ../..`) is not caught.
- A layout's terminal saved in an archive starts where the archive is: it
  starts before the archive is mounted, and is not moved in after.
- An archive is known by its name's ending, or with no extension, by its
  first bytes. One with another extension opens as a file; one with none
  that is a compressed tar (gzip, xz, zstd, ...) does too, as telling it
  from any other compressed file would mean decompressing it. A file named
  as an archive that is not one reports an error when it fails to mount.
- An archivemount left mounted by a termfiles that crashed is unmounted at
  the next start, which writes its changes back; the `<name>.orig` backup
  that leaves stays (see [Because of a library](#because-of-a-library)).
- **There is no grid with vim's keys**: `h` and `l` go to the parent directory
  and into one, and would have to go sideways in a grid. With `vim-keys = true`,
  a config file with `view = "grid"` is refused, Ctrl+G, the right-click menu
  and the palette offer no grid, and a layout's file pane with
  `view = "grid"` shows a list; saving that layout drops the key.
- **In a grid, the search bar's field keeps the left and right arrows for its
  text**, so from the field only ↑ and ↓ move among the tiles. Files: Focus
  List (`files::FocusList`, which has no key in a grid unless bound) gives
  the tiles focus with the search left open, and so does a click on one.
- A name is typed on one line of its tile (F2), and a longer one scrolls in it.
- A grid's tiles have one size, and show no picture of what a file holds.
- In columns, each is as wide as the others, whatever the names in it, and no
  tooltip tells a name cut short. The selection, renaming and the search are the
  listing's alone: a drag from another column takes the one row. An archive
  shows what it holds only once it is gone into, or in the preview column.
- The preview column has no focus of its own, so the keys that play a sound or
  a video in a preview pane do nothing in it.
- A layout keeps how a file pane shows its rows only where it differs from
  `[files]` at the save: a key left unwritten because it matched follows
  `[files]` afterwards, even if `[files]` then changes it. Times are dates,
  not ages ("2 hours ago").
- vim's keys cover moving about, opening, selecting, searching and working
  on files, not the rest of yazi's: no visual mode, no `n`/`N` through the
  matches, and no history to go back and forth in.
- Ctrl+Z undoes the newest operation that can be undone, passing over
  one that cannot (for example, deleting permanently) for the one before it: it does
  not report the one it skipped.
- The system clipboard gets the paths as text only, so another file
  manager pastes them as text, not as files.
- A file on another filesystem goes to the trash at that filesystem's top
  (`.Trash-`); where that cannot be made (for example, a read-only top), it
  cannot be trashed, only permanently deleted.
- Open With… does not remember the choice or make it the default. It reads
  the desktop's entries, the shared-mime-info database and `mimeapps.list`,
  so it works where those are (Linux and the BSDs), not on macOS.
- A terminal pane an application runs in is saved in a layout as a
  terminal in that directory: the layout starts the shell there, not the
  application.
- Enter or a double click opens a file in a terminal pane when the
  desktop's default for it runs in a terminal only with the opener left at
  `xdg-open`: another opener (for example, `handlr open`) picks the application
  itself, and one that runs in a terminal gets none.
- An application's icon is looked for only in the theme KDE (`kdeglobals`)
  or GTK (`settings.ini`) names, those it inherits, `hicolor` and
  `pixmaps`: a theme set some other way is not seen. An icon only in XPM
  is not drawn, and a faint square stands in for it.
- A file is opened by handing its path to the opener, which picks the
  application. A notice shows only what the opener itself reports: an
  opener that hands the file on and returns (as `xdg-open` does for most
  desktops) cannot say whether the application then managed to open it.
- The character that opens the search bar goes in as the key gives it,
  before an input method has a field to compose in: to search by text typed
  through one (for example, Japanese), open the bar with Ctrl+F first.
- Filtering looks only at the names in the directory listed, not in its
  subdirectories, and while it is on the rows go best match first, not
  directories first.
- A directory that cannot be watched is not followed: past inotify's limit
  on watches (`fs.inotify.max_user_watches`), or on a filesystem that does
  not report changes, such as a network mount changed from another machine.
  Its listing stays as it was read, until the pane moves or a drop changes
  it, and the log records that.
- Only the directory's own entries are watched, not what is inside its
  subdirectories, which the listing does not show.
- A pane inside a directory that was moved away shows it no longer exists, rather
  than following it to its new name.
- Whether Ctrl is held is the window's last word on it. For files dragged in
  from another application, the window may not have heard the key, and the
  drop then moves them.

### Command palette

- **The search matches what you type as it is written**, ignoring case: a
  part of a command's name finds it (`select` finds "Terminal: Select All"),
  but letters out of order do not (`sla` does not).

### Layouts

- **Floating panes cannot be part of a layout**, and a window's position is
  not set (only its size). Saving leaves floating panes out.
- **Saving keeps the window size the layout gave**, not the size the window
  has now.
- **Comments inside `[root]` are lost on a save**, since that part is written
  anew; comments elsewhere in the file are kept.
- **A terminal is saved where its shell is, read from `/proc`.** That is
  Linux only; elsewhere a terminal is saved in the directory it started in.
  A program running in the shell (an editor that changed directory, an `ssh`
  session) does not count: it is the shell's own directory.
- **A layout starts fresh panes.** A terminal starts a new shell in the
  layout's directory, with no scrollback.
- **Splits in the same direction merge.** A horizontal split nested directly
  in another becomes one split with all their children, so dragging a
  divider afterwards treats them as siblings. The sizes still come out as
  the layout gave them.
- **A layout with an `app-id` of its own has no icon on Wayland.** A
  Wayland desktop finds a window's icon through the `.desktop` file named
  after its app id, and only `termfiles.desktop` is installed. A
  `<app-id>.desktop` beside it, with `Icon=termfiles` and `NoDisplay=true`,
  gives the layout's windows the icon. On X11 the icon is on the window
  itself, so every layout has it.

### Combined tabs

- **One that a pane outside feeds along with others cannot be duplicated**, as
  such a pane cannot be split: the copy would be fed at the same time. Nor can
  one that floats, or one in an immutable group.
- **A copy's groups are all shown**, a hidden group's too: with no name or
  icon, nothing could show it.
- **A group in one that floats is combined only with others in it**: dock it
  first.
- **One that floats cannot be taken apart**: dock it first. Nor can one with
  an immutable group in it, or in one.
- **The name and icon of the group it was the only tab of are lost** when it
  is taken apart, unless that group is kept, since the group goes.
- **The group it is a tab of has no controls in edit mode** while it shows it,
  since those of the groups in it are there. With another of its tabs shown,
  it has them.

### Kept and hidden groups

- **An empty kept group shows a tab of its own**, "side (empty)": the dock
  draws a tab for whatever a group holds. It cannot be closed, floated or
  dragged, and goes as soon as a real tab arrives.
- **Only a layout keeps a group.** A group made by a drag or a split
  later is not kept, and none can be kept on screen. One can be named there
  ([Editing on screen](#editing-on-screen)), but its name cannot be taken
  away again, only changed; a key bound to the old name then finds nothing.
- **A group is found by its name only while the dock has it**: an unkept
  named group that lost its last tab is removed, and its bindings do nothing.
- **A hidden group with no icon shows nowhere on screen**, and nothing
  offers to show it: only its key brings it back, so a layout that hides
  such a group should bind one. One with an icon has its button in the bar.
- **The dock's own close is removed**, its tab × and its group menu's: every
  pane closes by the × in its tab, termfiles' own, which keeps the window's
  proportions and a kept group as the dock's own close could not.

### Linked panes

- **Link With… links one pane at a time**, and tells panes apart only by kind,
  title and directory, as Attach To… does.
- **Only nushell, bash, zsh and fish follow other panes**, by a link or a
  send. Another shell would need a script like those in `shell/`
  implementing the protocol in [Linked panes](#linked-panes).
- **bash's prompt shows the old directory** after a move, until the next
  prompt: bash does not redraw it after a bound command. The shell has moved.
- **A zsh prompt built in `precmd`** (`vcs_info`, powerlevel10k) shows the
  old details after a move, until the next prompt: the prompt is redrawn, but
  `precmd` runs only before a new one. A prompt using `%~` shows the move.
- **A bash without readline does not follow**, such as the one a Nix dev shell
  puts first on `PATH` (so `shell = "bash"` under `nix develop` finds it):
  name the system's bash by its path instead.
- **A shell that will not start is replaced by `/bin/sh`**, which does not
  follow other panes: nushell not installed with no `[terminal] shell` set, for example,
  or a `shell` naming no program.
- **A terminal passes on only its shell's own moves**, read from `/proc`
  (so on Linux only): a program running in it that changes directory (an
  editor, an `ssh` session) does not move the rest.
- **It needs `XDG_RUNTIME_DIR`** for the shell to follow, since the shell
  asks through `termfiles msg`.
- **F17 is taken** in a terminal whose shell runs the script: it makes the
  shell ask for a waiting move.
- **A shell that runs the script but has another key bound to F17**, or no
  line editor, never asks at its prompt; a move that comes while it is
  there waits until the next prompt, or until the next move replaces it.

### Feeding

- **What feeds what is shown a pane at a time.** Show Feeds shows the feeds
  of one pane, and only while called up; nothing shows every feed in the
  window at once. In a layout file they are spread over the panes' `name` and
  `feeds`, so the more there are, the harder they are to follow.
- **A card shown for a feed, or an attachment, can be covered**: one over a docked pane is
  under any pane floating in front of it.
- **Every feed is set up one by one**, a pane at a time: there is no way to
  make a whole arrangement of them in one step.
- **The right-click menu makes one "only when focused last" feed per kind**:
  choosing it for a pane adds the pane to the first such feed of the pane
  right-clicked. Two separate ones of the same kind (two pairs of panes,
  each fed only the one of the pair focused last) can only be written in
  a layout.
- **"Focused last" means the window's keyboard focus**: a pane counts as
  focused when focus goes into it, by a click or a key, and only
  while the window itself is active.
- **Focusing a pane that feeds moves the panes it feeds**, even when that
  was not the point of the click. A pane that feeds back to it (as the
  terminal in the example does) is moved to where the pane is, which is
  where it already is unless its shell could not follow.

### Attached panes

- **What is attached to what is shown a pane at a time.** Show Attachments shows
  what goes with one pane, and only while called up. In a layout file they are
  spread over the panes' `name`, `attached-to` and `attached-to-all`, so the
  more there are, the harder they are to follow.
- **A pane that closes after others waits only for those named and those split
  from them.** A file pane opened another way (a tab's `+`, a new or a linked
  pane) is not waited for until it is chosen in Attach To….
- **Every attachment is made one by one.** Panes that should all close
  together need a ring through all of them, or every pair attached both
  ways; there is no "these close together" in one step.
- **Attach To… tells panes apart only by kind, title and directory**, so
  two terminals with the same title in the same directory look alike there.

### Choosing files (`termfiles pick`)

- **Nothing inside an archive can be chosen**: the archive's mount goes
  when termfiles closes, and the path with it.
- **An app's filters are not offered.** The portal's wrapper is given
  neither the file types an app asks for nor its choices (the
  termfilechooser interface has only `multiple`, `directory`, `save`, a path
  and where to write), so every file shows.
- **A save asks again only over a name taken**; what to do with the file
  is the app's.

### Previews

- **Sound needs PulseAudio, or PipeWire with its PulseAudio server**
  (`pipewire-pulse`), and is played in stereo. Without either a video plays in
  silence, saying why, and a sound does not play, or stops where it is. How
  loud it is is set in the desktop's own mixer, where termfiles is listed while
  it plays.
- **A video is decoded by the processor**, not the graphics card, shows 60
  pictures a second at most, and is drawn with no more pixels than 1920 × 1080
  has, stretched in a larger pane. One that is decoded too slowly drops
  pictures, and stays with its sound.
- **The first sound and the first video in a file are played**, with no way to
  choose another, and no subtitles.
- **A sound or a video is told by its name**: one named otherwise is a file that
  is not text. A MPEG transport stream named `.ts` or `.mts` is not played, as
  those are TypeScript's.
- **A PDF's pages are images**, so their text cannot be selected, nor links
  followed. One over 64 MiB is not drawn, as it is read whole, and shows its
  size. In a pane more than 2400 pixels wide, a page is drawn 2400 pixels
  wide and stretched. hayro, which draws it, is young: a page it cannot draw
  well may differ from what a PDF reader shows.
- **Text is highlighted by its name**, not by what it holds: a script with
  no extension is plain text. It is drawn as one Markdown code block, so a
  very long one takes a moment to lay out.
- **An archive that asks a password to list it shows nothing of it**:
  bsdtar is given nothing to read, and is stopped after 10 seconds.
- **Only the entry under a file pane's cursor is fed**, not its selection.
- **Copying and selecting all take a click in the text first**, and their
  keys cannot be rebound: they are the text view's own, not termfiles'
  actions (see [Because of a library](#because-of-a-library)).

### Places

- **An edit of `places.toml` by hand is read as termfiles starts**, or at the
  next edit in the window.
- **Another termfiles already open does not show an edit** until it is
  started again, or edits the list itself, which it does from the list as it
  is by then.
- **A folder in an archive cannot be added**: it is there only while the
  archive is mounted.
- **A place cannot be dragged out of the window.**
- **`[files] vim-keys` does not apply to it**: `j` and `k` move through it only
  with `[[keymap]]` rows for `places::SelectNext` and `places::SelectPrevious`.
- **An encrypted drive is listed only once it is unlocked**, which Places does
  not do: `udisksctl unlock` does.
- **Disks inside the computer and network shares are not listed**, nor the
  trash, unless `dirs` names their folders. A disk inside is listed when it
  is mounted under `/run/media` or `/media`.
- **Ejecting one part of a drive leaves the others mounted**: eject each in turn.
- **Without udisks2, a drive is shown by the name of the folder it is mounted
  on**, which can be a long number.

### Messages (`termfiles msg`)

- **`toggle` and `show` do not start termfiles** when it is not running: start
  it beforehand, with `--hidden` to have no window yet.
- **One started with `--hidden` has no panes until it is first shown**, so its
  layout cannot be saved before, and a compositor without layer shell is
  noticed only then.
- **An ordinary window shown again is a new one to the desktop**, which places
  it as it places any new window: on Wayland, maybe on another workspace than
  before. A layer-shell window comes back where its layout puts it.
- **A window opened to choose files (`termfiles pick`) cannot be hidden**, as a
  program is waiting for it.
- **It needs `XDG_RUNTIME_DIR`.** Without it a window still opens, but
  nothing can reach it, and `msg` reports it.
- **An action's reply says only what went wrong as it started.** One
  that goes on afterwards (asking in the palette, as Attach To… does, or
  finding something off the UI thread, as Open With… does) has replied
  `ok` by then; what goes wrong later shows only as a notice.
- **Any process of yours can send to it.** The sockets are in a directory
  only you can open, and nothing checks beyond that.
- **A socket left by a crash stays until the next `msg`**, which removes the
  ones nobody answers on.

### The desktop's file manager

- **A Dolphin or Nautilus already running keeps the name.** Whichever has
  `org.freedesktop.FileManager1` is called; the service file only decides
  what D-Bus starts when nothing has it.
- **Each call opens a window of its own**, a termfiles process, not a tab
  in one already open.
- **A call that comes as the service ends can fail**, the name being given
  up just then; the portal then opens the folder with the `inode/directory`
  default instead.

### Programs and libraries outside Rust

What termfiles runs or links that is not a Rust crate. Each is found at the
path the flake built in, or else on `PATH`; one missing turns its feature
off with a notice, and one of another version can behave differently, or
word its errors and prompts differently, which termfiles reads. A Rust
crate would be steadier, and more natural to call than a program whose
output is parsed; where there is one, it is named.

- **bsdtar** (libarchive) makes and extracts archives, and is given a
  password on a pty (`crates/termfiles/core/src/bsdtar.rs`); a preview
  lists an archive with it (`crates/panes/preview/core/src/read.rs`).
  The `zip` crate reads and writes zips, AES passwords included; `tar` with
  `flate2`, `xz2` and `zstd` (those two bind C libraries) the tars; and
  `sevenz-rust2` 7z, with passwords. With them a password would be a
  function argument, and an error a value rather than text.
- **ffmpeg** and its **ffprobe** play a preview's sounds and videos
  (`crates/panes/preview/core/src/media`): one ffmpeg draws the pictures and
  another writes the sound, each into a pipe. They are left out with the
  [`media` feature](#leaving-features-out). For sound alone the `symphonia`
  crate could take their place, but for a few formats; for video there is no
  Rust decoder of H.264, H.265 or VP9 to take it.
- **PulseAudio** or **PipeWire**, whichever runs, is handed the sound, over its
  socket by the `pulseaudio` crate, with no library of theirs.
- **archivemount** and FUSE's **fusermount3** mount an archive as a folder
  (`crates/termfiles/core/src/archives/mounter.rs`). The `fuser` crate could
  serve the archive's contents itself, from the crates above; mounting as
  a user still needs the setuid `fusermount3`, which is the kernel's rule.
  So no archive opens in a termfiles started with no_new_privs, as some apps
  and sandboxes start the programs they run (Claude Desktop's terminal, for
  one): a setuid program gains nothing there, and the failure says why.
  Each archivemount runs in the foreground as termfiles' own child, from
  going into its archive until it is unmounted: a mount is taken as made
  once the kernel's mount table shows it, and as failed once archivemount
  exits first; an unmount waits for it to exit, having written the archive
  back.
- **xdg-desktop-portal-termfilechooser**, optional, runs termfiles as the
  desktop's file chooser through `shell/termfilechooser-wrapper.sh` (see
  [As the desktop's file chooser](#as-the-desktops-file-chooser)). A portal
  of termfiles' own, on D-Bus with the `zbus` crate, would take it and its
  wrapper away, and could pass an app's filters on.
- **xdg-open** opens a file, or a link
  (`crates/termfiles/core/src/opener.rs`). termfiles already reads a file's
  type and its default application itself (`crates/termfiles/core/src/mime.rs`)
  and the `.desktop` files (`crates/termfiles/core/src/apps.rs`), which leaves
  running the chosen application's `Exec` line, as `freedesktop-desktop-entry`
  could, to take it away.
- **udisks2**, optional, is the service that mounts and ejects the drives a
  places pane lists, asked over D-Bus
  (`crates/termfiles/core/src/drives/udisks.rs`). No crate can stand in for it:
  a user may mount a drive only through a service that runs as root.
- **libghostty-vt** is Ghostty's terminal engine, in Zig, built and linked
  in statically by its crate's build script; it is the emulator by design
  (see the Terminal notes), not a stand-in for a crate.
- The shells a terminal runs, and what a file is opened with, are the
  user's own programs, which is the point of them.

### Because of a library

What a dependency imposes, or what termfiles works around in it, with the
version it was found in. When one of these crates is updated, check its entry:
the limit may be gone, and the workaround with it.

**gpui-kit 0.7.3** (its dock lives in gpui-base 0.7.3)

- **What is behind a menu shows through its edge.** gpui-component 0.7.3 draws
  the faint light line around a right-click menu, a submenu, a button's menu
  and the address bar's list as a shadow one pixel wide outside the menu
  (`popover_style` in its `styled.rs`), a tenth as opaque as the text, so it
  lies over the panes and not over the menu's background. Neither its theme
  nor the menu lets that be changed, and 1.0.0 does the same. Mending it takes
  a patched copy of the crate.
- **A TextView's text is selected by a drag only under the window's
  `TextSelectionLayer`**; without it, only a double or triple click
  selects. gpui-base's `Root` mounts one, but also binds Tab, Shift+Tab and
  Ctrl+C over the whole window, which a terminal needs, so termfiles mounts
  the layer itself, as the first child of its window
  (`crates/termfiles/ui/src/panels/workspace.rs`, `Workspace::render`).
- **A preview's Ctrl+C and Ctrl+A are the TextView's own**, bound in its own
  key context: they are not in termfiles' keymap or the palette, and
  cannot be rebound. Ctrl+C copies the selection trimmed of the whitespace
  at its ends.
- **The dock can be locked only as a whole** (`DockArea::set_locked`), not
  a group at a time, so an [immutable group](#immutable-groups) is kept by
  termfiles: a drag out of it or into it is refused at its release, ahead
  of the dock's drop handlers, and the dock's drop indicator is not drawn
  over it (`crates/termfiles/ui/src/panels/immutable.rs`). The dock still lets
  such a tab be picked up, and draws its drag, until it is released.
- **The dock does not keep proportions when a group goes.** A group that
  loses its last pane leaves its slot to nobody, and the survivors are
  rescaled to fill; a move that dissolves a split can leave the row's sizes
  adding up to less than the window. termfiles measures the slots before
  each close, float and drop and sets them right afterwards
  (`crates/termfiles/ui/src/panels/dock/shares.rs`). Since the dock reports a tab
  drop only once it has moved the pane, the measuring happens on the mouse
  release (`Workspace::measure_before_drop`), and which neighbour a new group
  was split off has to be guessed. If the dock handed a vacated slot to a
  neighbour itself, all of that could go.
- **A split that changes size rescales every slot in proportion**
  (`ResizableState::adjust_to_container_size`), so the dock made shorter
  by [the bar](#the-bar) would shrink a group at the window's top as much
  as the one beside the bar. Setting the slots right afterwards still shows
  one frame drawn that way, as the dock scales the sizes it is given to the
  height it had the frame before. So the dock keeps the window's height:
  the bar is drawn over its bottom, and the groups along the bottom leave
  room for it under their cards (`crates/termfiles/ui/src/panels/bar/room.rs`).
  A way to say which slot takes a change of size would let the bar sit
  under the dock.
- **A dock takes no tab from another dock.** A [combined tab](#combined-tabs)
  is a dock in a tab, and gpui-base 0.7.3 takes a tab dropped on a group of
  another dock and ignores it. So termfiles sees to such a drop itself, where
  the group showed it would go (`Workspace::drop_across`,
  `crates/termfiles/ui/src/panels/dragging.rs`),
  and moves a pane across by taking it out of the one and adding it to the
  other (`Workspace::move_docked`,
  `crates/termfiles/ui/src/panels/dock/docks.rs`).
- **A split's sizes are pixels until it is first drawn**, and only then
  follow its size in proportion. A combined tab first shown after the window
  has changed size would have the wrong shares, so termfiles scales its splits
  before (`Workspace::fit_combined`, in the same file).
- **Adding a panel always lands it in the first tab group**, and shows it
  there. `insert_panel` (`panels/dock/mod.rs`) adds it and then moves it,
  and puts back the tab the first group was showing. An insert that takes a
  target would make that one call.
- **Splits in the same direction merge** (see Layouts above): the dock
  flattens them whenever it tidies its tree.
- **A tab group is removed the moment its last panel goes**, with no way to
  keep one. A kept group is given an empty panel of termfiles' own just
  before its last tab leaves it (`crates/termfiles/ui/src/panels/dock/empty.rs`,
  `Workspace::hold_group`), and loses it once a tab is back
  (`Workspace::tidy_kept`). Since the dock moves a dropped tab itself, the
  drag's release is where its group is held, as with the proportions above.
  A group the host could keep would make all of it go.
- **The dock has no swap of two groups**, and drops a group the moment its
  last tab leaves, so a swap in [edit mode](#editing-on-screen) holds each
  group with an empty panel while the tabs cross, then takes the two away
  (`Workspace::swap_group`,
  `crates/termfiles/ui/src/panels/editing/arranging.rs`).
  What termfiles notes of each group goes with its tabs to the other node.
  A swap in the dock would make that one call.
- **A panel's own close in the dock goes around the host**: its tab's × and
  its group menu close it with no say from termfiles. So the panels tell the
  dock they cannot be closed (`closable`), and close by a × of termfiles' own.
- **The dock calls a region empty when nothing in it is drawn**
  (`DockArea::is_empty`), so a window whose every group is hidden would
  count as empty and close. termfiles counts the panes in its groups
  instead (`Workspace::close_window_if_empty`).
- **A drop splits only the group it lands on.** Dropped at the right edge of
  the top group of a split, a pane goes beside that group alone, and the
  dock offers no way to choose a wider target. termfiles shows its own zone
  near a group's outer edge and takes the release itself, ahead of the
  group, moving the pane beside the whole split
  (`crates/termfiles/ui/src/panels/dock/wide_drop.rs`). It also learns where the
  dock drew each node by hooking the renderer's frames, since the dock keeps
  that to itself (`crates/termfiles/ui/src/panels/dock/shared.rs`). A drop
  target the host could choose, or zones for the enclosing splits, would
  make all of it unnecessary.

**gpui-component 0.7.3**

- **The dock's tab bar has one look**, tabs divided by lines, with no way to
  choose another, and a drag preview that can show far from the pointer. So
  termfiles draws a group's bar itself, over what the dock's renderer hands it
  (`crates/termfiles/ui/src/panels/dock/tab_bar.rs`). A choice of the kit's own tab
  styles (`TabVariant`) in the dock's skin would do.
- **A context menu opens on the right button's press**, before the element
  it wraps sees the click, so it cannot be cancelled per click. That is why
  a terminal tracking the mouse gets no menu at all (see Terminal above).
- **A menu's first Down goes to its first item, and Enter runs it, whether
  or not it is a label or disabled.** So a link's address comes below Open
  Link and Copy Link, and Open Link is left out, not disabled, for a link
  that does not open
  (`crates/termfiles/ui/src/panels/terminal/hyperlinks.rs`).
- **A drag begins only from a press its element was listening for.** gpui-pre
  0.3.9 notes a press where a drag or a click is heard as the button goes down,
  and a terminal offers a drag only once a link is pressed on. So the terminal also hears
  clicks, and does nothing with them
  (`crates/termfiles/ui/src/panels/terminal/mod.rs`).
- **A shortcut hint shows only the first key of a sequence.** `Kbd`'s
  lookup of an action's binding (`Kbd::binding_for_action_in`, which the
  menus draw their hints with) keeps its first keystroke alone, so vim's
  `, n`, `, s` and `, m` would all read `,`. The palette and the file
  pane's Sort By draw the whole binding themselves
  (`crates/termfiles/ui/src/shortcut.rs`). A menu item made the usual way,
  and the key in an edit-mode button's tooltip (`Tooltip::action`), still
  show only the first key, which matters once a key you bind
  (`[[keymap]]`) is a sequence; a lookup that kept every keystroke would
  let `shortcut.rs` go.
- **There is no web pane.** gpui-component 0.7.3 has no webview (earlier
  versions had one, around wry), and gpui-pre 0.3.9 draws no native child
  window in a pane. wry 0.57, the webview crate Tauri uses, embeds one in
  another window only on X11 (`build_as_child`), not on Wayland, which
  termfiles runs on; there it needs a GTK window (`build_gtk`) and GTK's
  event loop run beside gpui's, and it brings in WebKitGTK and GTK (C
  libraries). A pane that shows web pages waits for one of these: wry or
  gpui-component embedding on Wayland, or a Rust engine (Servo, Blitz)
  drawing into a pane.
- **The caret dims near an end of a long name being typed in a row.** A
  name longer than its column fades out at the end that is scrolled out
  of view, drawn as a gradient from clear to the row's color laid over the
  `Input` (gpui-pre 0.3.9 cannot make text fade itself). The `Input` (its
  state is gpui-base 0.7.3's) keeps the caret in view but no further in
  than it must, so the caret is often under the gradient and dims with
  the letters. Where the caret is drawn is public only through a hidden
  function (`cursor_layout`, `#[doc(hidden)]`), so the gradient does not
  step around it (`crates/termfiles/ui/src/panels/files/renaming.rs`). A
  public caret position, or a fade the `Input` drew itself, would fix it.

**libarchive 3.8.9** (its `bsdtar`)

- **bsdtar takes a password only on its command line or its terminal**
  (`--passphrase`, or its "Enter passphrase:" prompt; no environment
  variable). On the command line any user's `ps` can read it, so termfiles
  runs bsdtar on a pty of its own and types the password at the prompt,
  telling a wrong one by a second prompt
  (`crates/termfiles/core/src/bsdtar.rs`). That reads bsdtar's prompt
  text, which another version may change.
- **Only a zip can have a password**: libarchive's 7z writer encrypts
  nothing (`crates/termfiles/core/src/compress.rs`).

**archivemount 1b**

- **Entries a zip or 7z records no owner for are root's** in the mount,
  so they cannot be renamed or removed. termfiles mounts with the user's
  `uid` and `gid` (`crates/termfiles/core/src/archives/mounter.rs`).
- **`-o nobackup` is not heeded**: writing an archive back leaves the old one
  beside it as `<name>.orig`. termfiles removes that once the archive is
  unmounted. When a file of that name is there before the mount, the
  archive is mounted read-only instead, so archivemount does not write over
  it.

**gpui-pre 0.3.9**

- **A variable font is drawn in its default weight only** on Linux
  (`cosmic_text_system.rs` in gpui-pre-wgpu asks for no other). That of Noto
  Sans CJK's variable build, which many systems have, is its thinnest, so
  Japanese, Chinese and Korean text falling back to it is faint, and never
  bold. Name a font with a file for each weight in `[font]` instead, one that
  has those characters.
- **A scrolled strip cannot start scrolled to one of its items.** What a
  `ScrollHandle` is to scroll to is let go as the strip first draws, before it
  learns that the strip scrolls, so a group with more tabs than fit would
  start with the shown one out of sight. termfiles asks again once it
  is drawn (`crates/termfiles/ui/src/panels/dock/tab_bar.rs`).
- **It needs the system's shared libraries to draw and to read
  the keyboard**: libxcb and libxkbcommon (linked), and Wayland's client
  library, libGL/EGL, the Vulkan loader and the GPU's driver, and
  fontconfig (opened at run time). A build outside Nix has to find them on
  the system, and the flake's package puts them on its library path
  (`flake.nix`); a system whose driver does not suit them is where it
  fails. None is termfiles' own to replace.
- **A window is hidden by closing it, and shown by opening another** on the
  same panes, as gpui-pre 0.3.9 cannot hide one on Linux. What gpui binds to one
  window is set up again in the next
  (`crates/termfiles/ui/src/panels/hiding.rs`).
- **A glyph taller than its line can be drawn over what is painted after it**:
  a line of text is ordered by the line's own bounds (`paint_layer` in
  `text_system/line.rs`), not by how far its glyphs reach. termfiles cuts a
  terminal's rows off at the bottom of the command kept at the top of the view
  (`crates/panes/terminal/ui/src/view/mod.rs`).
- **Text being composed in an input method is drawn plain**, underlined, with
  a cursor at its end, in a terminal: not where the input method has its own
  cursor in it, nor which part is being converted. gpui hands over the text
  alone (`handle_ime` in gpui-pre-linux's `wayland/window.rs`). The
  candidates' own window still shows the part being converted.
- **A window's own icon is set only on X11** (`WindowOptions::icon`, an
  `image::RgbaImage`); there termfiles draws `assets/termfiles.svg` with
  resvg 0.46 at start (`crates/termfiles/src/app_icon.rs`). Wayland has no
  such property: the desktop takes the icon from the app id's `.desktop`
  file (see Layouts above).
- **A drag leaves the window only on Wayland.** gpui hands a drag that
  leaves the window to the platform (`external_drag_payload`), and only its
  Wayland backend can take one; on X11 a file dragged out of the window
  goes nowhere. Dragging files in works on both. The tests cannot leave the
  window either, so dragging out is not covered by them.
- **What is dragged is not shown outside the window.** Inside it, gpui
  draws the files being dragged; once the drag leaves, only the pointer
  shows, as gpui-pre-linux 0.3.9 starts the Wayland drag with no icon
  (`wl_data_device.start_drag` given `None`, in `start_external_drag`).
  Showing one would mean patching that crate to draw an icon surface; a
  gpui that took an icon for the drag would let termfiles hand it one.
- **A style for a drag over an element's group alone does nothing.**
  `group_drag_over` is applied only where the element has a hitbox of its
  own, and is not among what gives it one (`should_insert_hitbox`). A file
  pane's header and its directory rows' surfaces, outlined while a drop
  would go into them, are each made a group to get one
  (`crates/panes/files/ui/src/view.rs`).
- **The test scheduler rejects wake-ups from other threads.** A real shell's
  output arrives on the pty's reader thread, so the workspace tests run a
  silent `cat` instead. Real shells are covered without gpui's scheduler:
  `termfiles-terminal`'s own tests, and the shell scripts' tests in
  `crates/termfiles/core/src/shells.rs`, which drive the terminal pane directly.
  A workspace test that needs a real shell keeps its terminals' read loops
  from starting (`READ_BY_HAND`, in `panels/terminal/moves.rs`) and reads
  their output itself, which wakes nothing.
- **A key binding condition's names take only letters, digits, `_` and `-`**, and a
  value can only be compared for being equal or not. termfiles writes a
  group's state as `side.empty` and turns the `.` into `-` before gpui
  parses the condition (`keymap::build`); a group's name has no `-`, so the
  two cannot be confused.
- **Opening the window takes most of the start**: about 190 of 240 ms,
  where termfiles' own setup and its panes take under 40. gpui-pre-wgpu
  (0.3.9, on wgpu 29) sets up a Vulkan device and its pipelines, and also
  brings up OpenGL (EGL) for an adapter it then passes over, which costs
  about 30 ms; its instance's backends are fixed, with no setting to leave
  GL out. The Vulkan loader also loads every Vulkan driver installed (13 of
  Mesa's on NixOS), another 45 ms or so: naming the one in use with
  `VK_DRIVER_FILES` (on an AMD card,
  `/run/opengl-driver/share/vulkan/icd.d/radeon_icd.x86_64.json`) in
  termfiles' environment saves that. Measured on Mesa 26.2 with radv, with
  0.3.8.

**hayro 0.10.0**

- **A malformed PDF may panic it**, as it reads what any program wrote, so
  `OpenPdf` (`crates/panes/preview/core/src/pdf.rs`) catches a panic while
  it reads or draws, and the preview says that the PDF could not be read, or
  that the page could not be drawn.
- **It draws on premultiplied pixels**, so a page is drawn on white, where
  every pixel is opaque and premultiplied is the same as straight, before
  its red and blue are swapped for gpui (`draw`, the same file).

**libghostty-vt 0.2.2**

- **XTSHIFTESCAPE is not exposed**, so Shift+click never reaches the program
  (see Terminal above).
- **Its `RustPngDecoder` cannot be constructed** (no `new`, a private field),
  so termfiles has its own PNG decoder for Kitty graphics
  (`crates/panes/terminal/core/src/png.rs`).
- **An OSC 8 link's `id` is not exposed**, only its address, so the parts of
  one link that are apart on screen (a link wrapped within a column of a
  table) are underlined one at a time (`marked_link`,
  `crates/panes/terminal/core/src/hyperlink.rs`). Each still opens it.
- **Whether the cursor blinks is one value**, set by DECSCUSR and by mode 12
  (`CSI ? 12 h`) alike, so termfiles, which follows the first alone, picks it out
  of the output itself (`crates/panes/terminal/core/src/cursor_blink.rs`).
- **`max_scrollback` is in bytes**, though its documentation calls it a
  number of lines: 10,000 of them kept only a few hundred rows. It is also
  fixed as the terminal is made, before its pane has a width. So termfiles
  gives it 64 MiB (`SCROLLBACK_BYTES`, `crates/panes/terminal/core/src/vt.rs`),
  and how many rows that is depends on the width (see Terminal above). If it
  comes to count lines, that number has to change with it.
- **Only the oldest rows of the scrollback can be dropped**, not some in the
  middle (libghostty-vt 0.2.2). To cut a long output termfiles makes the
  emulator's screen taller for a moment, reaching back to it, and scrolls the
  rows off there (`crates/panes/terminal/core/src/trim.rs`). Moving rows so
  loses some of them, with no error, where they have more links, styles or
  combined characters than a page of libghostty's has room for, so the rows to
  keep of an output that could are printed again instead
  (`crates/panes/terminal/core/src/reprint.rs`). Its formatter does not write
  links out, and the `id` of one is not told, so termfiles writes the rows out
  itself, without those.
- **A further row of a prompt is marked as one only where a line feed or a
  wrapping line leads to it.** nushell moves the cursor there instead since
  0.118, so termfiles also goes by the marks of the characters on a row
  (`prompt_row`, `crates/panes/terminal/core/src/vt/commands.rs`).
- **A row can keep the mark of a prompt once there** after the scrollback is
  cleared (`CSI 3 J`), so where the output being saved ends goes by the shell's
  own marks, if it sends them, and not by the next prompt (`rest_of`,
  `crates/panes/terminal/core/src/vt/following.rs`).
- **Whether the output ends in the middle of an escape sequence is not told**,
  and termfiles must not write its own there, so it follows the sequences
  itself (`crates/panes/terminal/core/src/escapes.rs`).
- **Raw Kitty graphics payloads (`f=24`, `f=32`) come through in the format
  they arrived in**, not as RGBA, so `render_image`
  (`crates/panes/terminal/ui/src/images.rs`) converts each format itself.
- **libghostty-vt-sys builds the Zig code from cargo's `DEBUG`**, not from
  `opt-level`, and a debug build of it parses output some 700 times slower.
  The workspace `Cargo.toml` turns debug info off for that crate so it builds
  optimized, and `the_emulator_is_built_optimized` checks it.

**portable-pty 0.9.0**

- **`Child::kill` does not reap the child**: it sends SIGHUP, polls for up
  to ~200 ms on the calling thread, sends SIGKILL, and never waits. A closed
  pane's shell is reaped on a thread of its own instead (the `Drop` of
  `Pty`, `crates/panes/terminal/core/src/pty.rs`).

**pulseaudio 0.3.2**

- **It logs an error each time a sound is closed** (`Reactor error: Client
  disconnected`), the same as when the sound server goes away, and has no way to
  close a connection without. So termfiles leaves that line out of its log
  (`crates/termfiles/src/logging.rs`). If the server goes away while a sound
  plays, the preview says so.

**xdg-mime 0.4.0**

- **`get_parents` gives nothing for a type that is not an alias**: it looks
  the type up among the aliases first and stops when it is not one. So the
  types a type is a kind of are read from each data directory's
  `mime/subclasses` by termfiles itself (`type_parents`,
  `crates/termfiles/core/src/apps.rs`).
- **A guess given a path opens it**, to read what the file begins with, and
  opening a named pipe waits for a writer. So `file_type`
  (`crates/termfiles/core/src/mime.rs`) reads only a regular file, itself,
  and names a pipe, a socket or a device by its `inode/` type.
- **`SharedMimeInfo::new` panics with no data directory** (no home), so
  `database` (`crates/termfiles/core/src/mime.rs`) gives none there, and a
  file then has no type.
