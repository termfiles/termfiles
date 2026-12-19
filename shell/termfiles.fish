# Lets the panes linked with a termfiles terminal move this shell.
#
# termfiles builds it in, and starts the fish of a terminal with
# `--init-command` sourcing it, which fish runs after your own config, so there
# is nothing to add. It does nothing outside termfiles: there
# TERMFILES_TERMINAL is unset.
#
# The protocol is termfiles.nu's: the shell says once that it takes part, and
# asks termfiles where to go and changes there on F17 (which termfiles sends
# while the shell is at its prompt), leaving what is typed on the line alone,
# or before a prompt, when the file TERMFILES_CD_WAITING says a move waits.
#
# fish marks its prompts for the terminal (OSC 133) itself, so this script
# does not. termfiles uses the marks to go from prompt to prompt.

function termfiles_take_cd
    set -q TERMFILES_TERMINAL; or return
    set -l dir ($TERMFILES_BIN msg --to $TERMFILES_TO take-cd $TERMFILES_TERMINAL); or return
    test -n "$dir"; and cd $dir
end

function termfiles_cd
    termfiles_take_cd
    commandline -f repaint
end

if set -q TERMFILES_TERMINAL
    $TERMFILES_BIN msg --to $TERMFILES_TO shell-ready $TERMFILES_TERMINAL >/dev/null 2>&1
    # fish names keys only up to F12, so F17 is bound by its sequence.
    bind \e\[34~ termfiles_cd
    bind -M insert \e\[34~ termfiles_cd

    # Before each prompt.
    function termfiles_prompt --on-event fish_prompt
        test -e "$TERMFILES_CD_WAITING"; and termfiles_take_cd
    end
end
