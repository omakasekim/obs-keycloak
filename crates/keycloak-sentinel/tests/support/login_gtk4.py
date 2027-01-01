#!/usr/bin/env python3
"""A window of GTK 4 that opens with the keyboard in its password field, for a test of the helper on Linux.

GTK 4 says that the field has the keyboard before it can answer what kind of field it is. This says "missing" if there is
no GTK 4 here, and "login" once the field has the keyboard. It ends when its input does.
"""
import subprocess
import sys
import threading

try:
    import gi

    gi.require_version("Gtk", "4.0")
    from gi.repository import GLib, Gtk
except (ImportError, ValueError):
    print("missing", flush=True)
    sys.exit()

TITLE = "KeyCloak test of GTK 4"


def main():
    Gtk.init()
    loop = GLib.MainLoop()
    window = Gtk.Window(title=TITLE)
    field = Gtk.PasswordEntry()
    window.set_child(field)
    window.present()
    field.grab_focus()

    def ready():
        focus = window.get_focus()
        if window.is_active() and focus is not None and focus.is_ancestor(field):
            print("login", flush=True)
            return False
        # A desktop without a window manager gives no window the keyboard by itself.
        subprocess.run(["xdotool", "search", "--onlyvisible", "--name", TITLE, "windowfocus"], check=False)
        return True

    def read():
        sys.stdin.read()
        GLib.idle_add(loop.quit)

    GLib.timeout_add(200, ready)
    threading.Thread(target=read, daemon=True).start()
    loop.run()


main()
