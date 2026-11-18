# Lets a file pane linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the zsh of a terminal with ZDOTDIR
# pointing at startup files of its own, which read your .zshenv and .zshrc as
# zsh would have and then this, so there is nothing to add. It does nothing
# outside termfiles: there TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# F17 (which termfiles sends once the shell is at its prompt) asks termfiles
# where to go and changes there, leaving what is typed on the line alone.

termfiles-cd() {
  [[ -n $TERMFILES_TERMINAL ]] || return
  local dir
  dir=$("$TERMFILES_BIN" msg --to "$TERMFILES_TO" take-cd "$TERMFILES_TERMINAL") || return
  [[ -n $dir ]] && builtin cd -- "$dir"
  zle reset-prompt
}

if [[ -n $TERMFILES_TERMINAL ]]; then
  "$TERMFILES_BIN" msg --to "$TERMFILES_TO" shell-ready "$TERMFILES_TERMINAL" >/dev/null 2>&1
  zle -N termfiles-cd
  bindkey -M emacs '^[[34~' termfiles-cd
  bindkey -M viins '^[[34~' termfiles-cd
  bindkey -M vicmd '^[[34~' termfiles-cd
fi
