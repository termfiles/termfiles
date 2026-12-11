# Lets the panes linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the bash of a terminal with `--rcfile`
# naming an rc file that sources your own ~/.bashrc and then this, so there
# is nothing to add. It does nothing outside termfiles: there
# TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# asks termfiles where to go and changes there on F17 (which termfiles sends
# while the shell is at its prompt), leaving what is typed on the line alone,
# or before a prompt, when the file TERMFILES_CD_WAITING says a move waits.
#
# bash does not redraw the prompt after a bound command, so after F17 the
# prompt goes on showing the old directory until the next one; the shell has
# moved already.

termfiles_cd() {
  [ -n "$TERMFILES_TERMINAL" ] || return
  local dir
  dir=$("$TERMFILES_BIN" msg --to "$TERMFILES_TO" take-cd "$TERMFILES_TERMINAL") || return
  [ -n "$dir" ] && builtin cd -- "$dir"
}

# Before each prompt, keeping the last command's status for the prompt.
termfiles_prompt() {
  local last=$?
  [ -e "${TERMFILES_CD_WAITING:-}" ] && termfiles_cd
  return $last
}

# A bash built without readline (the one a Nix dev shell puts first on PATH
# is) has no `bind` and no line editor to send a key to: it does not take part.
if [ -n "$TERMFILES_TERMINAL" ] && type bind >/dev/null 2>&1; then
  "$TERMFILES_BIN" msg --to "$TERMFILES_TO" shell-ready "$TERMFILES_TERMINAL" >/dev/null 2>&1
  bind -x '"\e[34~": termfiles_cd'
  # First, so the user's own prompt commands see where the shell went.
  # PROMPT_COMMAND may be a list (bash 5.1) or one string.
  if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(termfiles_prompt "${PROMPT_COMMAND[@]}")
  else
    PROMPT_COMMAND="termfiles_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
  fi
fi
