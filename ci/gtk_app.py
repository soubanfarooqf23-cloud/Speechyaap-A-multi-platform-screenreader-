"""Small GTK 3 form used by the Linux end-to-end test."""
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

win = Gtk.Window(title="Speechyaap Test Form")
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
label = Gtk.Label(label="Your name")
entry = Gtk.Entry()
entry.get_accessible().set_name("Your name")
check = Gtk.CheckButton(label="Subscribe to newsletter")
button = Gtk.Button(label="Submit form")
for w in (label, entry, check, button):
    box.pack_start(w, False, False, 0)
win.add(box)
win.connect("destroy", Gtk.main_quit)
win.show_all()
GLib.timeout_add(500, lambda: (entry.grab_focus(), False)[1])
GLib.timeout_add(30000, Gtk.main_quit)
Gtk.main()
