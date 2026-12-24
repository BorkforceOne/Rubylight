#!/bin/sh
# Virtual keyboards, mice and controllers work at once, without a restart: load their modules and
# let udev give the signed-in user access.
modprobe -a uinput uhid 2>/dev/null
udevadm control --reload 2>/dev/null
# One by one: udevadm gives up at the first device a kernel doesn't have.
for device in uinput uhid; do
	udevadm trigger --action=add --name-match=$device 2>/dev/null
done
exit 0
