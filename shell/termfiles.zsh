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
#
# It also marks the prompts for the terminal (OSC 133): where each starts,
# where what is typed starts, where a command's output starts, and where it
# ends, with its status. termfiles uses them to go from prompt to prompt.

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
  # The end of the command before, if there was one.
  (( ${termfiles_prompted:-0} )) && print -n "\e]133;D;$last\a"
  termfiles_prompted=1
  [[ -e $TERMFILES_CD_WAITING ]] && termfiles-take-cd
  return $last
}

# After the user's own hooks, which may set PS1 anew (a prompt theme often
# does): mark where the prompt starts and where what is typed starts.
termfiles-mark-prompt() {
  [[ $PS1 == *'133;A'* ]] || PS1=$'%{\e]133;A\a%}'$PS1$'%{\e]133;B\a%}'
}

# As a command starts: where its output starts.
termfiles-preexec() {
  print -n '\e]133;C\a'
}

if [[ -n $TERMFILES_TERMINAL ]]; then
  "$TERMFILES_BIN" msg --to "$TERMFILES_TO" shell-ready "$TERMFILES_TERMINAL" >/dev/null 2>&1
  zle -N termfiles-cd
  bindkey -M emacs '^[[34~' termfiles-cd
  bindkey -M viins '^[[34~' termfiles-cd
  bindkey -M vicmd '^[[34~' termfiles-cd
  # termfiles-precmd first, so the user's own hooks see where the shell
  # went, and termfiles-mark-prompt last, after any that set PS1.
  precmd_functions=(termfiles-precmd $precmd_functions termfiles-mark-prompt)
  preexec_functions+=(termfiles-preexec)
fi
