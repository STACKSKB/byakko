# Invoked by the desktop with a scope and the corresponding embedded rules.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 022
cd /
command -v udevadm >/dev/null
test -x /usr/bin/sha256sum
rules=/etc/udev/rules.d
mkdir -p "$rules"
install_rule() {
    stage=$(mktemp "$rules/.byakko-seat.XXXXXXXX")
    trap 'rm -f "$stage"' EXIT
    printf '%s\n' "$2" > "$stage"
    chmod 644 "$stage"
    mv -fT "$stage" "$rules/$1"
}
case "$1" in
    bluetooth)
        install_rule 71-byakko-bluetooth.rules "$2"
        match='^HID_ID=0005:00003151:00004013$'
        ;;
    usb|receiver)
        install_rule 71-byakko-seat.rules "$2"
        if test "$1" = receiver; then
            install_rule 71-byakko-receiver-events.rules "$3"
        fi
        match='^HID_ID=0003:00003151:000040(11|15)$'
        ;;
    *) exit 2 ;;
esac
udevadm control --reload-rules
# The reloaded rule checks each candidate's descriptor before granting access.
for node in /sys/class/hidraw/hidraw*; do
    test -f "$node/device/uevent" || continue
    grep -Eiq "$match" "$node/device/uevent" || continue
    udevadm trigger --settle --action=change "$node"
done
