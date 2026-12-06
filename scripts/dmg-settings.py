# dmgbuild settings for the Penmail DMG (scripts/make-dmg.sh passes -D app=… -D root=…).
# A 640x400 content area over bundle/dmg/background.png (+ @2x, folded into one HiDPI .tiff):
# Penmail.app on the left, an Applications link on the right, matching scripts/dmg-background.py.
# APFS with lzfse (ULFO), as Sparkle recommends for disk-image updates.
import os

app = defines["app"]  # noqa: F821
root = defines["root"]  # noqa: F821
name = os.path.basename(app)

format = "ULFO"
filesystem = "APFS"
files = [app]
symlinks = {"Applications": "/Applications"}
# No hide_extensions: it sets com.apple.FinderInfo on the bundle, which `codesign --strict` rejects.
badge_icon = None
background = os.path.join(root, "bundle", "dmg", "background.png")
# Finder's window bounds include the 32 pt title bar, so 432 tall leaves exactly 400 for the background.
window_rect = ((200, 160), (640, 432))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
icon_size = 112
text_size = 13
icon_locations = {name: (160, 200), "Applications": (480, 200)}
