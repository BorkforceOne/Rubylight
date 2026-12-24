#!/bin/sh
# Virtual keyboards, mice and controllers work at once, without a restart: load their modules and
# let udev give the signed-in user access.
modprobe -a uinput uhid 2>/dev/null
udevadm control --reload 2>/dev/null
udevadm trigger --action=add --name-match=uinput --name-match=uhid 2>/dev/null
exit 0
