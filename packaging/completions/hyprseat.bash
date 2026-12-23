# bash completion of hyprseat(1): commands, and the seats, screens, devices and setups the service
# reports now.

_hyprseat() {
    local cur prev words cword
    _init_completion || return
    local commands="status devices outputs identify notices show lend reclaim start stop lock sign-out
        assign unassign share unshare media eject mount unlock format audio setups setup settings colour layout keyboard watch
        provide policy login-screen recover doctor report pieces help"
    local seats outputs claims setups
    seats() { hyprseat status 2>/dev/null | awk -F'\t' 'NF>1{print $1}'; }
    outputs() { hyprseat outputs 2>/dev/null | awk -F'\t' '{print $1}'; }
    claims() { hyprseat devices 2>/dev/null | awk -F'\t' '$3=="selectable"{print $1; sub(/:.*/,"",$1); print $1}' | sort -u; }
    setups() { hyprseat setups 2>/dev/null | awk -F'\t' '{sub(/^[* ] /,"",$1); print $1}'; }

    if ((cword == 1)); then
        COMPREPLY=($(compgen -W "$commands" -- "$cur"))
        return
    fi
    case ${words[1]} in
    stop) COMPREPLY=($(compgen -W "$(seats)" -- "$cur")) ;;
    show | lend | reclaim) COMPREPLY=($(compgen -W "$(outputs)" -- "$cur")) ;;
    unassign | unshare | mount | unlock) COMPREPLY=($(compgen -W "$(claims)" -- "$cur")) ;;
    format)
        case $prev in
        --fs) COMPREPLY=($(compgen -W "exfat vfat ext4" -- "$cur")) ;;
        --label) ;;
        *) COMPREPLY=($(compgen -W "--fs --label --yes $(claims)" -- "$cur")) ;;
        esac ;;
    eject) COMPREPLY=($(compgen -W "--force $(claims)" -- "$cur")) ;;
    assign)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(claims)" -- "$cur"))
        else COMPREPLY=($(compgen -W "$(seats)" -- "$cur")); fi ;;
    share)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(claims)" -- "$cur"))
        else COMPREPLY=($(compgen -W "seat0 $(seats)" -- "$cur")); fi ;;
    audio)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(outputs)" -- "$cur"))
        else COMPREPLY=($(compgen -W "seat0 follow $(seats)" -- "$cur")); fi ;;
    start)
        case $prev in
        --output) COMPREPLY=($(compgen -W "$(outputs)" -- "$cur")) ;;
        --device) COMPREPLY=($(compgen -W "$(claims)" -- "$cur")) ;;
        --user) COMPREPLY=($(compgen -u -- "$cur")) ;;
        *) ((cword > 2)) && COMPREPLY=($(compgen -W "--output --device --user" -- "$cur")) ;;
        esac ;;
    setup)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "save apply delete" -- "$cur"))
        elif [[ ${words[2]} == apply || ${words[2]} == delete ]]; then COMPREPLY=($(compgen -W "$(setups)" -- "$cur"))
        else
            case $prev in
            --seat) COMPREPLY=($(compgen -W "$(seats)" -- "$cur")) ;;
            --share) COMPREPLY=($(compgen -W "$(claims)" -- "$cur")) ;;
            --audio) COMPREPLY=($(compgen -W "$(outputs)" -- "$cur")) ;;
            --starts) COMPREPLY=($(compgen -W "manual login outputs" -- "$cur")) ;;
            *) ((cword > 3)) && COMPREPLY=($(compgen -W "--seat --share --audio --starts" -- "$cur")) ;;
            esac
        fi ;;
    policy)
        case $cword in
        2) COMPREPLY=($(compgen -W "add remove" -- "$cur")) ;;
        3) COMPREPLY=($(compgen -W "admin user greeter lender" -- "$cur")) ;;
        4) COMPREPLY=($(compgen -u -- "$cur")) ;;
        esac ;;
    login-screen) COMPREPLY=($(compgen -W "on off" -- "$cur")) ;;
    settings)
        case $prev in
        transition | notices | countdown) COMPREPLY=($(compgen -W "on off" -- "$cur")) ;;
        terminal) COMPREPLY=($(compgen -W "auto foot kitty alacritty ghostty wezterm konsole gnome-terminal kgx xfce4-terminal xterm" -- "$cur")) ;;
        *) COMPREPLY=($(compgen -W "transition notices countdown terminal" -- "$cur")) ;;
        esac ;;
    keyboard)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(seats)" -- "$cur"))
        elif ((cword == 3)); then COMPREPLY=($(compgen -W "--forget $(awk '/^! layout/{f=1;next}/^!/{f=0}f&&NF{print $1}' /usr/share/X11/xkb/rules/base.lst 2>/dev/null)" -- "$cur"))
        elif ((cword == 4)); then COMPREPLY=($(compgen -W "$(awk -v l="${words[3]}:" '/^! variant/{f=1;next}/^!/{f=0}f&&$2==l{print $1}' /usr/share/X11/xkb/rules/base.lst 2>/dev/null)" -- "$cur")); fi ;;
    colour)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(seats)" -- "$cur"))
        elif ((cword == 3)); then COMPREPLY=($(compgen -W "$(seq 1 16)" -- "$cur")); fi ;;
    layout)
        if ((cword == 2)); then COMPREPLY=($(compgen -W "$(seats)" -- "$cur"))
        elif ((cword == 3)); then COMPREPLY=($(compgen -W "$(outputs)" -- "$cur"))
        else
            case $prev in
            --rotate) COMPREPLY=($(compgen -W "0 90 180 270" -- "$cur")) ;;
            --mode | --at | --scale) ;;
            *) COMPREPLY=($(compgen -W "--mode --at --scale --rotate --forget" -- "$cur")) ;;
            esac
        fi ;;
    identify) COMPREPLY=($(compgen -W "--seconds --exclude" -- "$cur")) ;;
    help) ((cword == 2)) && COMPREPLY=($(compgen -W "$commands" -- "$cur")) ;;
    esac
}
complete -F _hyprseat hyprseat
