# Lets the panes linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the nushell of a terminal with a config
# that sources your own config.nu and then this, so there is nothing to add.
# It does nothing outside termfiles: there TERMFILES_TERMINAL is unset.
#
# termfiles starts the shell with TERMFILES_BIN (its executable), TERMFILES_TO
# (its pid) and TERMFILES_TERMINAL (this terminal). The shell says once that it
# takes part; after that, when a pane linked with it moves, termfiles sends F17
# as soon as the shell is at its prompt (it waits while a program runs), and F17
# asks termfiles where to go and changes there, leaving what is typed on the
# line alone. A move is never written to disk.

def --env termfiles-cd [] {
  if ($env.TERMFILES_TERMINAL? | is-empty) { return }
  let reply = (
    ^$env.TERMFILES_BIN msg --to $env.TERMFILES_TO take-cd $env.TERMFILES_TERMINAL
    | complete
  )
  let dir = $reply.stdout | str trim --right --char (char nl)
  if $reply.exit_code == 0 and $dir != "" { cd $dir }
}

if ($env.TERMFILES_TERMINAL? | is-not-empty) {
  ^$env.TERMFILES_BIN msg --to $env.TERMFILES_TO shell-ready $env.TERMFILES_TERMINAL
  | complete
  | ignore
}

$env.config.keybindings ++= [{
  name: termfiles_cd
  modifier: none
  keycode: f17
  mode: [emacs vi_normal vi_insert]
  event: { send: executehostcommand cmd: "termfiles-cd" }
}]
