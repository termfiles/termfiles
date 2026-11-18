# Lets a file pane linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the fish of a terminal with
# `--init-command` sourcing it, which fish runs after your own config, so there
# is nothing to add. It does nothing outside termfiles: there
# TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# F17 (which termfiles sends once the shell is at its prompt) asks termfiles
# where to go and changes there, leaving what is typed on the line alone.

function termfiles_cd
    set -q TERMFILES_TERMINAL; or return
    set -l dir ($TERMFILES_BIN msg --to $TERMFILES_TO take-cd $TERMFILES_TERMINAL); or return
    test -n "$dir"; and cd $dir
    commandline -f repaint
end

if set -q TERMFILES_TERMINAL
    $TERMFILES_BIN msg --to $TERMFILES_TO shell-ready $TERMFILES_TERMINAL >/dev/null 2>&1
    # fish names keys only up to F12, so F17 is bound by its sequence.
    bind \e\[34~ termfiles_cd
    bind -M insert \e\[34~ termfiles_cd
end
