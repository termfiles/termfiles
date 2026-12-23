# Roadmap

What may be built next. Nothing here is promised, and the sizes are guesses.
What termfiles does today, and what it cannot do, is in [README.md](README.md);
an entry here goes once it is built, in the same change.

## Next

In this order:

1. **A notification when a long command ends** (medium). For a terminal that is
   out of sight: in a hidden window, one behind others, or another tab. It says
   what ran, how it ended and how long it took, and a click goes to that
   terminal. How long is long is a setting. Whether a click can bring the window
   to the front on Wayland has to be found out first.
2. **Back and forward in a file pane** (small), through the directories it has
   been in.
3. **Copying and pasting files with other file managers** (medium). The system
   clipboard gets only their paths, as text.
4. **Searching subdirectories** (medium to large). The search bar looks only at
   the names in the directory listed.
5. **Pictures of what files hold in a grid** (medium), images first.

## Later

### Terminal

- **Notifications a program asks for** (OSC 9 and OSC 777) (small, once there
  are notifications for commands).
- **Settings for how much is kept** (small): the size of the scrollback, and the
  10,000 rows of one output.
- **The 256-color palette in the theme** (small).

### File pane

- **Making the application chosen in Open With… the default** (small).
- **Renaming several files at once** (medium).
- **vim's keys in a grid and in Places** (small to medium).

### Previews

- **All the pages of a PDF** (medium).
- **Video** (large).

### Places

- **Disks inside the computer, and network shares** (medium).
- **Unlocking an encrypted drive** (medium).

### Panes

- **All feeds and attachments in one view** (medium), to see and set up several
  at once, rather than a pane at a time.

### Choosing files

- **An app's filters** (size unknown). The portal's wrapper is not given them, so
  how to get them has to be found out first.

## Cleanup

- **Split the longest window tests** (small): `terminal.rs` and `combined.rs` in
  `crates/termfiles/window-tests/src/` are over 1,000 lines each.

## Not planned

- **Reading `config.toml` again while termfiles runs.** Changes apply on the
  next start.

What waits for a library is not listed here, but in the README, under "Because
of a library".
