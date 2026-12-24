# GNOME Wayland window streaming

**Rubylight Windows** is optional. Enable it only if you want to share a single
application window. It gives the installed host the current workspace's window
titles, application IDs, process IDs, positions, sizes and focus state. It runs
inside GNOME Shell while enabled. It starts no service and changes no portal
permissions.

Copy `/usr/share/rubylight/gnome/windows@rubylight.local` into
`~/.local/share/gnome-shell/extensions/`. Sign out and back in, then turn on
**Rubylight Windows** in GNOME Extensions. Turn it off there to stop sharing
window metadata. End an existing stream separately.

The extension checks the caller against the signed-in user and the installed
`/usr/lib/rubylight/butterpollo` executable. Portable builds and sessions that
hide the caller's executable from Shell cannot use this feature. Select the window
again after restarting Shell. A missing window never switches capture to a monitor.

GNOME Shell restricts its [built-in window list](https://github.com/GNOME/gnome-shell/blob/main/js/misc/introspect.js)
to its portal services. The host uses Mutter's [version-dependent screen cast API](https://github.com/GNOME/mutter/blob/main/data/dbus-interfaces/org.gnome.Mutter.ScreenCast.xml)
to request the chosen window by ID.
