# dmgbuild settings for the Penmail DMG (scripts/make-dmg.sh passes -D app=… -D root=…).
# A 640x400 window over bundle/dmg/background.png: Penmail.app on the left, an Applications
# link on the right, matching scripts/dmg-background.py. APFS with lzfse (ULFO), as Sparkle
# recommends for disk-image updates.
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
window_rect = ((200, 160), (640, 400))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
icon_size = 128
text_size = 13
icon_locations = {name: (160, 196), "Applications": (480, 196)}
