# fish completion of hyprseat(1): commands, and the seats, screens, devices and setups the service
# reports now.

function __hyprseat_seats
    hyprseat status 2>/dev/null | awk -F'\t' 'NF>1{print $1}'
end
function __hyprseat_outputs
    hyprseat outputs 2>/dev/null | awk -F'\t' '{print $1}'
end
function __hyprseat_claims
    hyprseat devices 2>/dev/null | awk -F'\t' '$3=="selectable"{print $1; sub(/:.*/,"",$1); print $1}' | sort -u
end
function __hyprseat_setups
    hyprseat setups 2>/dev/null | awk -F'\t' '{sub(/^[* ] /,"",$1); print $1}'
end

set -l commands status devices outputs identify notices show lend reclaim start stop lock sign-out assign unassign share unshare media eject mount unlock format audio setups setup settings colour layout keyboard watch provide policy login-screen recover doctor report pieces help
complete -c hyprseat -f
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a status -d 'the seats'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a devices -d 'USB devices, hubs and ports'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a outputs -d 'the screens'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a identify -d 'it names the device you use'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a notices -d 'what you were told lately'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a show -d 'the name of its seat on a screen'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a lend -d 'take a screen off your desktop'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a reclaim -d 'put a screen back on your desktop'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a start -d 'start a seat'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a stop -d 'end a seat'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a lock -d 'at a seat: lock your screen'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a sign-out -d 'at a seat: end your desktop'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a assign -d 'move a device to a seat'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a unassign -d 'give a device back to you'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a share -d 'share a device with seats'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a unshare -d 'end a share'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a media -d 'the sticks mounted'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a eject -d 'close your side of a stick'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a mount -d 'open again a stick you ejected'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a unlock -d 'unlock an encrypted stick'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a format -d 'erase a stick and make a new filesystem'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a audio -d "where each screen's sound goes"
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a setups -d 'the saved setups'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a setup -d 'save, apply or delete a setup'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a settings -d 'what holds for the whole computer'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a colour -d "a seat's colour"
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a layout -d "where a seat's screens go"
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a keyboard -d "a seat's keyboard layout"
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a watch -d 'a line each time something changes'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a provide -d "lend this session's screens"
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a policy -d 'who may do what'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a login-screen -d 'the login screen lending screens'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a recover -d 'give back what no seat holds'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a doctor -d 'check the system'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a report -d 'write a report for a bug'
complete -c hyprseat -n "__fish_seen_subcommand_from report" -F
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a pieces -d 'what Hyprseat adds to Hyprland'
complete -c hyprseat -n "__fish_seen_subcommand_from pieces" -l conf -d 'as hyprland.conf'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a help -d 'the commands'

complete -c hyprseat -n "__fish_seen_subcommand_from stop assign" -a "(__hyprseat_seats)"
complete -c hyprseat -n "__fish_seen_subcommand_from share" -a "seat0 (__hyprseat_seats)"
complete -c hyprseat -n "__fish_seen_subcommand_from audio" -a "seat0 follow (__hyprseat_seats)"
complete -c hyprseat -n "__fish_seen_subcommand_from show lend reclaim audio" -a "(__hyprseat_outputs)"
complete -c hyprseat -n "__fish_seen_subcommand_from assign unassign share unshare mount eject unlock format" -a "(__hyprseat_claims)"
complete -c hyprseat -n "__fish_seen_subcommand_from format" -l fs -xa "exfat vfat ext4" -d 'the filesystem'
complete -c hyprseat -n "__fish_seen_subcommand_from format" -l label -x -d 'its name'
complete -c hyprseat -n "__fish_seen_subcommand_from format" -l yes -d 'do not ask'
complete -c hyprseat -n "__fish_seen_subcommand_from eject" -l force -F
complete -c hyprseat -n "__fish_seen_subcommand_from start" -l output -xa "(__hyprseat_outputs)"
complete -c hyprseat -n "__fish_seen_subcommand_from start" -l device -xa "(__hyprseat_claims)"
complete -c hyprseat -n "__fish_seen_subcommand_from start" -l user -xa "(__fish_complete_users)"
complete -c hyprseat -n "__fish_seen_subcommand_from setup; and not __fish_seen_subcommand_from save apply delete" -a "save apply delete"
complete -c hyprseat -n "__fish_seen_subcommand_from apply delete" -a "(__hyprseat_setups)"
complete -c hyprseat -n "__fish_seen_subcommand_from save" -l seat -xa "(__hyprseat_seats)"
complete -c hyprseat -n "__fish_seen_subcommand_from save" -l share -xa "(__hyprseat_claims)"
complete -c hyprseat -n "__fish_seen_subcommand_from save" -l audio -xa "(__hyprseat_outputs)"
complete -c hyprseat -n "__fish_seen_subcommand_from save" -l starts -xa "manual login outputs"
complete -c hyprseat -n "__fish_seen_subcommand_from policy; and not __fish_seen_subcommand_from add remove" -a "add remove"
complete -c hyprseat -n "__fish_seen_subcommand_from add remove" -a "admin user greeter lender (__fish_complete_users)"
complete -c hyprseat -n "__fish_seen_subcommand_from login-screen" -a "on off"
complete -c hyprseat -n "__fish_seen_subcommand_from settings" -a "transition notices countdown terminal on off auto"
complete -c hyprseat -n "__fish_seen_subcommand_from colour layout keyboard" -a "(__hyprseat_seats)"
complete -c hyprseat -n "__fish_seen_subcommand_from keyboard" -l forget
complete -c hyprseat -n "__fish_seen_subcommand_from keyboard" -a "(awk '/^! layout/{f=1;next}/^!/{f=0}f&&NF{print \$1}' /usr/share/X11/xkb/rules/base.lst 2>/dev/null)"
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -a "(__hyprseat_outputs)"
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -l mode -x
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -l at -x
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -l scale -x
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -l rotate -xa "0 90 180 270"
complete -c hyprseat -n "__fish_seen_subcommand_from layout" -l forget
complete -c hyprseat -n "__fish_seen_subcommand_from identify" -l seconds -x
complete -c hyprseat -n "__fish_seen_subcommand_from identify" -l exclude -xa "(__hyprseat_claims)"
complete -c hyprseat -n "__fish_seen_subcommand_from help" -a "$commands"
