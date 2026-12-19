# Lets the panes linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the nushell of a terminal with a config
# that sources your own config.nu and then this, so there is nothing to add.
# It does nothing outside termfiles: there TERMFILES_TERMINAL is unset.
#
# termfiles starts the shell with TERMFILES_BIN (its executable), TERMFILES_TO
# (its pid), TERMFILES_TERMINAL (this terminal) and TERMFILES_CD_WAITING (a
# file's path). The shell says once that it takes part; after that, when a
# pane linked with it moves, it asks termfiles where to go and changes there:
# on F17, which termfiles sends while the shell is at its prompt, leaving what
# is typed on the line alone, or, while a program runs, before the next prompt,
# when the file TERMFILES_CD_WAITING is there to say a move waits. Where to go
# is never written to disk.
#
# nushell marks its prompts for the terminal (OSC 133) itself, so this script
# does not. termfiles uses the marks to go from prompt to prompt; turning off
# `$env.config.shell_integration.osc133` turns them off.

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

# Before each prompt, first, so the user's own hooks see where the shell went.
$env.config.hooks.pre_prompt = (
  [{||
    let waiting = $env.TERMFILES_CD_WAITING? | default ""
    if $waiting != "" and ($waiting | path exists) { termfiles-cd }
  }]
  | append ($env.config.hooks.pre_prompt? | default [])
)
