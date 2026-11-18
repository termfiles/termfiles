# Lets a file pane linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the bash of a terminal with `--rcfile`
# naming an rc file that sources your own ~/.bashrc and then this, so there
# is nothing to add. It does nothing outside termfiles: there
# TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# F17 (which termfiles sends once the shell is at its prompt) asks termfiles
# where to go and changes there, leaving what is typed on the line alone.
#
# bash does not redraw the prompt after a bound command, so the prompt goes on
# showing the old directory until the next one; the shell has moved already.

termfiles_cd() {
  [ -n "$TERMFILES_TERMINAL" ] || return
  local dir
  dir=$("$TERMFILES_BIN" msg --to "$TERMFILES_TO" take-cd "$TERMFILES_TERMINAL") || return
  [ -n "$dir" ] && builtin cd -- "$dir"
}

# A bash built without readline (the one a Nix dev shell puts first on PATH
# is) has no `bind` and no line editor to send a key to: it does not take part.
if [ -n "$TERMFILES_TERMINAL" ] && type bind >/dev/null 2>&1; then
  "$TERMFILES_BIN" msg --to "$TERMFILES_TO" shell-ready "$TERMFILES_TERMINAL" >/dev/null 2>&1
  bind -x '"\e[34~": termfiles_cd'
fi
