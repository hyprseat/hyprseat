# fish completion of hyprseat(1): commands, and the seats, screens, devices and setups the service
# reports now.

function __hyprseat_seats
    hyprseat status 2>/dev/null | awk -F'\t' 'NF>1{print $1}'
end
function __hyprseat_outputs
    hyprseat outputs 2>/dev/null | awk -F'\t' '{print $1}'
end
# each device, and the port it is on (a Bluetooth one is on none)
function __hyprseat_claims
    hyprseat devices 2>/dev/null | awk -F'\t' '$3=="selectable"{print $1; if (!/^bt:/) {sub(/:.*/,"",$1); print $1}}' | sort -u
end
function __hyprseat_setups
    hyprseat setups 2>/dev/null | awk -F'\t' '{sub(/^[* ] /,"",$1); print $1}'
end
# whether the word being written is number N after the command: __hyprseat_word assign 1 (its device)
function __hyprseat_word
    set -l said (commandline -opc)
    test (count $said) -eq (math $argv[2] + 1); and test "$said[2]" = $argv[1]
end
# number N, or one after it
function __hyprseat_from
    set -l said (commandline -opc)
    test (count $said) -ge (math $argv[2] + 1); and test "$said[2]" = $argv[1]
end
# after `setup save`, `setup edit`...: the word before it is one of those
function __hyprseat_setup
    set -l said (commandline -opc)
    test "$said[2]" = setup; and test (count $said) -ge 3; and contains -- $said[3] $argv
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
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a setup -d 'save, change, apply or delete a setup'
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
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a pieces -d 'what Hyprseat adds to Hyprland'
complete -c hyprseat -n "not __fish_seen_subcommand_from $commands" -a help -d 'the commands'

# each command's own
complete -c hyprseat -n "__hyprseat_from identify 1" -l seconds -x -d 'how long it waits'
complete -c hyprseat -n "__hyprseat_from identify 1" -l exclude -xa "(__hyprseat_claims)" -d 'not this one'
complete -c hyprseat -n "__hyprseat_from identify 1" -l held -d 'also those of seats, and whose'
complete -c hyprseat -n "__hyprseat_word show 1; or __hyprseat_word lend 1; or __hyprseat_word reclaim 1" -a "(__hyprseat_outputs)"
complete -c hyprseat -n "__hyprseat_from show 2" -l seconds -x -d 'for how long'
complete -c hyprseat -n "__hyprseat_from start 2" -l output -xa "(__hyprseat_outputs)" -d 'its screen'
complete -c hyprseat -n "__hyprseat_from start 2" -l device -xa "(__hyprseat_claims)" -d 'its keyboard, mouse...'
complete -c hyprseat -n "__hyprseat_from start 2" -l user -xa "(__fish_complete_users)" -d 'without its login screen'
complete -c hyprseat -n "__hyprseat_from stop 1" -a "(__hyprseat_seats)"
complete -c hyprseat -n "__hyprseat_from stop 1" -l grace -x -d 'seconds to save'
complete -c hyprseat -n "__hyprseat_word assign 1; or __hyprseat_word unassign 1; or __hyprseat_word share 1; or __hyprseat_word unshare 1" -a "(__hyprseat_claims)"
complete -c hyprseat -n "__hyprseat_word assign 2" -a "(__hyprseat_seats)"
complete -c hyprseat -n "__hyprseat_from share 2" -a "seat0 (__hyprseat_seats)"
complete -c hyprseat -n "__hyprseat_from share 2" -a "seat0:ro (__hyprseat_seats):ro" -d 'to read only'
complete -c hyprseat -n "__hyprseat_from eject 1; or __hyprseat_from format 1" -a "(__hyprseat_claims)" -F
complete -c hyprseat -n "__hyprseat_from eject 1" -l force -d 'files open or not'
complete -c hyprseat -n "__hyprseat_from eject 1" -l user -xa "(__fish_complete_users)" -d "close that user's side"
complete -c hyprseat -n "__hyprseat_from eject 1" -l wait -d 'tell them, and wait for their files'
complete -c hyprseat -n "__hyprseat_word mount 1; or __hyprseat_word unlock 1" -a "(__hyprseat_claims)"
complete -c hyprseat -n "__hyprseat_from format 1" -l fs -xa "exfat vfat ext4" -d 'the filesystem'
complete -c hyprseat -n "__hyprseat_from format 1" -l label -x -d 'its name'
complete -c hyprseat -n "__hyprseat_from format 1" -l yes -d 'do not ask'
complete -c hyprseat -n "__hyprseat_word audio 1" -a "(__hyprseat_outputs)"
complete -c hyprseat -n "__hyprseat_word audio 2" -a "seat0 follow (__hyprseat_seats)"
complete -c hyprseat -n "__hyprseat_word setup 1" -a "save edit apply delete"
complete -c hyprseat -n "__hyprseat_word setup 2; and __hyprseat_setup edit delete" -a "(__hyprseat_setups)"
complete -c hyprseat -n "__hyprseat_from setup 2; and __hyprseat_setup apply" -a "(__hyprseat_setups)"
complete -c hyprseat -n "__hyprseat_from setup 2; and __hyprseat_setup apply" -l grace -x -d 'seconds to save, at a seat that stops'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup save edit" -l seat -xa "(__hyprseat_seats)" -d 'with this seat'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup save edit" -l share -xa "(__hyprseat_claims)" -d 'with this share'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup save edit" -l audio -xa "(__hyprseat_outputs)" -d 'with where its sound goes'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup save edit" -l starts -xa "manual login outputs" -d 'when it starts'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup edit" -l rename -x -d 'its new name'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup edit" -l no-shares -d 'without its shares'
complete -c hyprseat -n "__hyprseat_from setup 3; and __hyprseat_setup edit" -l no-audio -d 'without where its sound goes'
complete -c hyprseat -n "__hyprseat_from settings 1" -a "transition notices countdown terminal on off auto"
complete -c hyprseat -n "__hyprseat_word colour 1; or __hyprseat_word layout 1; or __hyprseat_word keyboard 1" -a "(__hyprseat_seats)"
complete -c hyprseat -n "__hyprseat_word colour 2" -a "(seq 1 16)"
complete -c hyprseat -n "__hyprseat_word layout 2" -a "(__hyprseat_outputs)"
complete -c hyprseat -n "__hyprseat_from layout 3" -l mode -x -d 'WxH or WxH@Hz'
complete -c hyprseat -n "__hyprseat_from layout 3" -l at -x -d 'XxY, on its desktop'
complete -c hyprseat -n "__hyprseat_from layout 3" -l scale -x
complete -c hyprseat -n "__hyprseat_from layout 3" -l rotate -xa "0 90 180 270"
complete -c hyprseat -n "__hyprseat_from layout 3" -l forget -d 'where its compositor puts it'
complete -c hyprseat -n "__hyprseat_word keyboard 2" -a "(awk '/^! layout/{f=1;next}/^!/{f=0}f&&NF{print \$1}' /usr/share/X11/xkb/rules/base.lst 2>/dev/null)"
complete -c hyprseat -n "__hyprseat_word keyboard 2" -l forget -d "the computer's"
complete -c hyprseat -n "__hyprseat_word keyboard 3" -a "(awk -v l=(commandline -opc)[4]: '/^! variant/{f=1;next}/^!/{f=0}f&&\$2==l{print \$1}' /usr/share/X11/xkb/rules/base.lst 2>/dev/null)"
complete -c hyprseat -n "__hyprseat_word policy 1" -a "add remove"
complete -c hyprseat -n "__hyprseat_word policy 2" -a "admin user greeter lender"
complete -c hyprseat -n "__hyprseat_word policy 3" -a "(__fish_complete_users)"
complete -c hyprseat -n "__hyprseat_word login-screen 1" -a "on off"
complete -c hyprseat -n "__hyprseat_from doctor 1" -l json -d 'for programs'
complete -c hyprseat -n "__hyprseat_word report 1" -F
complete -c hyprseat -n "__hyprseat_from pieces 1" -l conf -d 'as hyprland.conf'
complete -c hyprseat -n "__hyprseat_word help 1" -a "$commands"
