# Lets the panes linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the zsh of a terminal with ZDOTDIR
# pointing at startup files of its own, which read your .zshenv and .zshrc as
# zsh would have and then this, so there is nothing to add. It does nothing
# outside termfiles: there TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# asks termfiles where to go and changes there on F17 (which termfiles sends
# while the shell is at its prompt), leaving what is typed on the line alone,
# or before a prompt, when the file TERMFILES_CD_WAITING says a move waits.

termfiles-take-cd() {
  [[ -n $TERMFILES_TERMINAL ]] || return
  local dir
  dir=$("$TERMFILES_BIN" msg --to "$TERMFILES_TO" take-cd "$TERMFILES_TERMINAL") || return
  [[ -n $dir ]] && builtin cd -- "$dir"
}

termfiles-cd() {
  termfiles-take-cd
  zle reset-prompt
}

# Before each prompt, keeping the last command's status for the prompt.
termfiles-precmd() {
  local last=$?
  [[ -e $TERMFILES_CD_WAITING ]] && termfiles-take-cd
  return $last
}

if [[ -n $TERMFILES_TERMINAL ]]; then
  "$TERMFILES_BIN" msg --to "$TERMFILES_TO" shell-ready "$TERMFILES_TERMINAL" >/dev/null 2>&1
  zle -N termfiles-cd
  bindkey -M emacs '^[[34~' termfiles-cd
  bindkey -M viins '^[[34~' termfiles-cd
  bindkey -M vicmd '^[[34~' termfiles-cd
  # First, so the user's own hooks see where the shell went.
  precmd_functions=(termfiles-precmd $precmd_functions)
fi
