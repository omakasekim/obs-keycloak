#!/usr/bin/env python3
"""A window with a field for a password and a field for anything else, for the tests of the helper on Linux.

It reads from its input which of the two is to have the keyboard ("password" or "plain", one to a line), and
answers with the same word once the field has it. It ends when its input does.
"""
import sys
import threading

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402


def say(word):
    print(word, flush=True)
    return False


def main():
    window = Gtk.Window(title="KeyCloak test")
    window.set_default_size(480, 160)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
    plain = Gtk.Entry()
    password = Gtk.Entry(visibility=False, input_purpose=Gtk.InputPurpose.PASSWORD)
    box.add(plain)
    box.add(password)
    window.add(box)
    window.connect("destroy", Gtk.main_quit)
    window.show_all()
    fields = {"plain": plain, "password": password}

    def obey(word):
        field = fields.get(word)
        if field is None:
            return say(f"unknown: {word}")
        window.present_with_time(Gdk.CURRENT_TIME)
        field.grab_focus()
        # Once more round the loop: by then GTK has told everybody who wants to know.
        GLib.timeout_add(20, say, word if field.is_focus() and window.is_active() else f"no keyboard for {word}")
        return False

    def read():
        for line in sys.stdin:
            GLib.idle_add(obey, line.strip())
        GLib.idle_add(Gtk.main_quit)

    threading.Thread(target=read, daemon=True).start()
    # The window has the keyboard once the desktop has given it: only then can a field have it.
    def ready():
        if window.is_active():
            return say("ready")
        window.present_with_time(Gdk.CURRENT_TIME)
        return True

    GLib.timeout_add(50, ready)
    Gtk.main()


main()
