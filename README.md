# Fractal Window Manager

Name clearly TBD. A zoomable, hierarchical tiling window manager for Linux Wayland.

I saw a fantastic video [What happens when you make an operating system fractal?](https://www.youtube.com/watch?v=Kd9AbKawwhg) by Dan Fessler,
and the look and feel immediately clicked for me in a way that other Linux WMs currently do not. I have spent a lot of time playing with
Hyprland, Sway, Niri, you name it. Niri is what I presently use, but still feel that navigation is a bit difficult.

The original project [TrellisWM](https://trelliswm.app/) was initially just a proof of concept written in TypeScript, but Fessler
then started to create a real WM for Mac after the great reception to it. This is my attempt to bring it into Linux. I do not
claim any credit for the ideas here at this stage, I just really wanted to be able to use what was demoed for myself. Perhaps this
will come into its own as a unique Linux WM but, for now, that is not my goal.

## Running

Must be run on Wayland.
Open a nested compositor window and run the prototype:

```sh
cargo run --locked -- --config ./config.nested.toml
```

For a native desktop on a local VT, outside Niri or another compositor:

```sh
cargo run --locked -- --backend native --config ./config.example.toml
```

The native backend currently drives one connected output on one GPU. It uses
libseat for device access and VT switching, and libinput for input. Select a GPU
with `FRACTALWM_DRM_DEVICE=/dev/dri/cardN` if necessary. Meta+F1 through F12
switch VTs; Meta+Shift+E exits; Meta+Shift+R restarts the compositor (closing
application windows). All three are configurable and listed in Meta+/ help. This is an experimental development session;
multi-monitor hotplug, screen locking, screen sharing portals, and XWayland are not yet
implemented. Native display operation needs testing on your hardware.

### Develop inside FractalWM

Install the compositor and a development launcher linked to this checkout:

```sh
python3 scripts/install-dev.py
```

From a local VT, launch the native development session. For nested testing, use
the second command instead:

```sh
~/.local/bin/fractalwm-dev --backend native
~/.local/bin/fractalwm-dev --backend nested --config ./config.nested.toml
```

To add **FractalWM (Development)** to your display manager's session menu:

```sh
sudo install -Dm644 ~/.local/share/wayland-sessions/fractalwm-dev.desktop /usr/share/wayland-sessions/fractalwm-dev.desktop
```

You can run without installing using `cargo run --locked -- --backend native
--dev "$PWD" --config ./config.example.toml`. Put options before `--command`;
everything after its executable belongs to that application.

In development mode, saving Rust or manifest changes under `crates/` builds and
tests a replacement worker in the background.
Layout, focus, framing, docking, resizing, touchpad gesture recognition and routing,
shortcut defaults and command plans, camera pan/zoom and animations, view history,
selection rectangles, client sizing, appearance defaults, tab compaction, and
shortcut-help geometry reload without closing applications. Explicit configuration overrides take
precedence over live shortcut defaults.

**Meta+Shift+B** (**Ctrl+Alt+Shift+B** in nested mode) explicitly rebuilds and
reloads behavior, including when sources have not changed. This keeps application
connections and window state alive; it does not install or restart the host.
An on-screen panel shows rebuild progress, success, failure, and rollback.
Progress stays visible until completion; success disappears after 4.5 seconds,
while errors stay for 12 seconds. Outside `--dev` sessions, the shortcut explains
that live rebuilding is unavailable. Failed builds keep the current behavior;
see `target/fractalwm-dev/build.log` for details.

Failed compilation or tests keep the current worker. A replacement must pass the
versioned snapshot protocol, layout validation, and each desktop operation's
result contract. A crashed, unresponsive, or invalid worker rolls back to the
preceding worker or the host's built-in behavior. The host retains layout,
view history, gesture progress, focus, and application connections between calls;
a worker replacement does not reset them. Build output is in
`target/fractalwm-dev/build.log`.

The host retains Wayland objects, graphics buffers, device access, event adapters,
configuration file I/O, and the application of worker decisions. Changes to these
host facilities or to incompatible protocol/state schemas still need a one-time
host rebuild/install and restart, which closes applications. For that explicit
operation, run `python3 scripts/install-dev.py`, then use **Meta+Shift+R**.
An optional `rebuild_host` binding can run it from a development session; it has
no default shortcut. Its output is in `target/fractalwm-dev/host-build.log`.
New feature behavior should be implemented in the worker using the existing host
operations; see [CONTRIBUTING.md](CONTRIBUTING.md). Builds and tests do not guarantee
that a behavioral change is correct, but failed replacements preserve the session.

Without a configuration file, native mode uses Meta and nested mode uses Ctrl+Alt.
An explicit `[input] modifier` overrides that choice in either mode. Configuration
still reloads with the active profile's R shortcut.

### Controls

The Meta profile in [config.example.toml](config.example.toml) uses Meta
(also called Super or Logo) for the shortcuts below. When running inside another
WM, use [config.nested.toml](config.nested.toml): it replaces Meta with Ctrl+Alt
for default shortcuts and mouse gestures. No configuration also uses Ctrl+Alt
while the compositor is a nested prototype. The outer WM can consume Meta before
FractalWM receives it, so the nested profile avoids those conflicts.

| Shortcut | Action |
| --- | --- |
| Meta+/ | Show active keyboard shortcuts and descriptions |
| Meta+Enter | Launch another instance of the configured application |
| Meta+Shift+Q | Close the focused window |
| Meta+Arrow keys | Focus the nearest tile in that direction |
| Meta+Page Down / Page Up | Switch to the next / previous tab |
| Meta+R | Reload configuration |
| Meta+Shift+Arrow keys | Move the nearest horizontal or vertical split seam |
| Meta+F | Toggle fullscreen for the focused window |
| Meta+Plus / Minus (also =) | Step into the focused panel’s region / out to its parent |
| Meta+Home | Frame the focused panel / restore the previous view |
| Meta+Space | Toggle overview / restore the previous view |
| Meta+[ / ] | Go back / forward through views |
| Meta+mouse wheel | Zoom in toward the pointer / out |
| Meta+right drag | Select a region and preview its closest spatial frame |
| Meta+middle drag | Pan the camera |
| Meta+Shift+middle drag | Scale around the press point |
| Meta+H / J / K / L | Reorder left/down/up/right, carrying the panel size |
| Left drag the gap between panels | Resize that split; Escape restores its starting size |
| Left drag a window title bar or border | Move the window to another tile |
| Meta+left drag inside a window | Move a window using its content area |
| Left click / drag a tab | Select / move that tab and its contents |
| Left drag empty tab-bar space | Move the complete group |
| Double click a tab or compact tile | Frame it / restore the previous view |
| Escape during a drag | Cancel the move or region selection |

The shortcut modal (Meta+/, or Ctrl+Alt+/ in the nested profile) lists the current
compiled bindings, including custom remaps and active zoom aliases. Disabled
bindings are omitted. Only configurable keyboard bindings appear in this helper;
built-in pointer and touch gestures are described below. Descriptions appear on the left, with right-aligned key
pills on the right; alternate shortcuts are stacked within their action. Scroll or use Up/Down to see more; Escape or the help
shortcut closes it. Keyboard and pointer actions are blocked while it is open.
Set `show_keybindings` in `[keybindings]` to remap or disable the help shortcut.

Focus navigation follows the tile geometry, preferring windows aligned with the
current tile. It stops at the layout's edges. If no window is focused, an arrow
shortcut selects the first visible tile.

Keyboard zoom steps through the recursive hierarchy toward the focused panel;
the pointer position does not affect it. Plus (Shift+= on many keyboards), equals,
and keypad + zoom in; minus and keypad - zoom out. Meta+wheel zooms toward the
panel under the pointer. Framing a panel or a group makes it fill the
available layout area while keeping the underlying arrangement intact. Zoom out
to reveal its parent, or show everything to return to the complete desktop. View
history remembers up to 64 transitions. Camera transitions animate the existing layout.
Content scales during motion rather than receiving a new size every frame. Client
minimum and maximum sizes constrain content sizing; very small tiles show a compact
placeholder that remains draggable. Meta+middle drag pans, and adding Shift scales
around the press point. On a touchpad, swipe with two fingers to move focus in
that direction, including to windows outside the current zoomed view. Three-finger
swipes also move focus. Swipe up with four fingers for the overview of all windows;
swipe down with four fingers to restore the previous non-overview framing. Repeating
up in overview or down outside overview leaves the view in place. Pinch to zoom;
moving the pinch also pans the view. Hold Meta (Ctrl+Alt in the nested profile) and
scroll with two fingers to pan in either axis. Unmodified two-finger swipes are
reserved for focus navigation. Focus changes happen on finger lift-off (or a short
idle pause), with small movements ignored. Pinch and modified pan navigation snap
to a spatial frame when the gesture ends; Escape cancels an active gesture.
Native swipe and pinch gestures require the libinput backend; two-finger focus
navigation and modified scrolling also work in the nested backend when the host
supplies finger scroll events.

Hold Meta (Ctrl+Alt in the nested profile) and drag with the **right mouse button**
to draw a selection rectangle. The closest matching panel, group, or contiguous
sibling range fills the view on release, keeping its spatial relationships and
proportions. The rectangle and chosen destination both have a visible preview;
Escape cancels the selection. New windows
opened in a framed view join that view. Closing or moving windows preserves the
remaining view using window identities rather than tree positions.

Mouse docking, placement, and proportions follow the [Trellis TypeScript
reference](https://github.com/DanFessler/trellis/tree/55bb3f2b0c81b61d8d902c6d0deb3c50402b14de/packages/core/src/model).
Keyboard moves reorder neighboring regions together with their weights, so panel
widths travel with columns and heights travel with rows. Moving back restores the
previous arrangement and sizes. When focus is inside a nested split or tab group,
the enclosing region on that axis moves as a unit, preserving its contents and
sizes. Movement stops at the current row or column edge; framed views skip hidden
siblings. Pixel rounding can account for a one-pixel difference.

Aligned splits form one weighted row or column. Docking at an aligned edge or
seam gives the incoming panel `1 / (existing siblings + 1)` of that group and
scales the existing shares proportionally. A cross-axis edge drop halves the
destination. Removing a panel transfers its share to the next sibling, or the
previous sibling at the end, without redistributing unrelated shares. Consequently,
re-docking can change a panel's size even when its order stays the same. A drop
onto the dragged panel itself has no effect.

Drop into a gap to insert between its neighboring regions; either side of an
aligned shared edge resolves to the same seam. To dock beside the entire framed
group, use the output's edge band, `max(gap, 8)` logical pixels wide. Panel edges
use a 28% band; centers combine as tabs. Targets settle for 150 milliseconds before
neighbours animate into the proposed layout. The lifted panel follows the pointer and shrinks to a compact card away
from its original slot. Release commits the current target immediately. Dragging
a tab carries its complete nested layout.

New windows always split the focused tile using the configured placement policy.
Horizontal placement puts the new window beside it; vertical placement puts the
new window below it. Move windows afterward by dragging their title bar or border,
or by holding Meta while dragging inside the content area.

Drag into the center of another tile to **combine as tabs**, or toward its left,
right, top, or bottom edge to **tile beside it**. A labeled drop preview shows the
operation before release. Drop on an existing tab bar to join that group. To take
a tab out of its group, drag it toward an edge of its content region. Escape or a
drop outside the layout cancels the move.

Tabs can contain split layouts, and tab switching wraps within the nearest
enclosing tab group. Inactive tabs are hidden and do not receive keyboard or
pointer input. Click a tab to select it; drag a tab to move its entire contents,
including nested splits. Tabs slide aside as the dragged tab crosses neighbouring
centres. Drops from another group insert at the pointed position. Dragging empty
bar space moves the complete group, and cancelling restores the prior selection.
Tabs use the actual window title, preserve case and
Unicode, and size to their titles from the left edge. Long titles are ellipsized
and tabs shrink when their bar fills.

Split resizing moves the nearest visible seam on the chosen axis by five
percentage points. Opposite arrows reverse the same seam. Divider dragging keeps
the grab offset and pushes neighbouring dividers when their panels reach their
minimum sizes, including through nested groups. Panels already pushed remain in
place when the pointer reverses. Only visible seams can be grabbed, and Escape
restores the complete layout from before the drag. Client size hints and compact
layout minimums keep small panels usable; cramped content scales into its tile.
Leaving the nested compositor cancels active gestures and clears held input.

Fullscreen fills the output and preserves the layout underneath; toggling it off restores that layout.
Focusing another window also leaves fullscreen.

Dragging works in the nested compositor window. A host desktop can intercept
modifier gestures before FractalWM receives them; title-bar, border, and tab
dragging need no modifiers.

### Configuration

Settings load from `~/.config/fractalwm/config.toml`, or
`$XDG_CONFIG_HOME/fractalwm/config.toml` when `XDG_CONFIG_HOME` is an absolute path.
A missing default file uses built-in defaults for nested testing. For development, use:

```sh
cargo run --locked -- --config ./config.nested.toml
```

Set the shared modifier in your own configuration:

```toml
[input]
modifier = "Meta" # or "Ctrl+Alt" for nested testing
```

This changes inherited keyboard shortcuts, content dragging, region selection,
and wheel zoom together. Meta+left drag moves a panel; Meta+right drag selects a
region. Keyboard panel reordering uses Meta+H/J/K/L (left/down/up/right), or
Ctrl+Alt+H/J/K/L in the nested profile. Explicit `[keybindings]` entries remain
literal and override the profile; `Meta`, `Super`, and `Logo` are aliases in
shortcut strings. Reload with the current profile's R shortcut to apply changes.

Configure placement once in the TOML file:

```toml
[layout]
new_window = "horizontal" # or "vertical"
```

Reloading placement affects future windows and preserves the current arrangement.
The former `split_right`, `split_below`, and `tab_new` shortcuts have been removed;
remove those entries from older configuration files and use `[layout]` instead.

Appearance settings include independent margins and gaps (both default to 16 logical pixels), border thickness,
and `corner_radius` (default 12, range 0–256; use 0 for square corners),
passive/hovered/active border colors, and tab height, padding, and colors. Colors
use RGBA components from 0 to 1. See [config.example.toml](config.example.toml)
for every option. Meta+R applies appearance and shortcut changes together;
a rejected reload keeps the previous settings.

### Build requirements

Use stable Rust and development libraries for Wayland, xkbcommon and EGL, plus
an OpenGL ES capable graphics stack and an installed sans-serif font. On Arch/EndeavourOS:

```sh
sudo pacman -S --needed wayland libxkbcommon libglvnd libdrm mesa libinput systemd-libs seatd alacritty ttf-dejavu
```

On Debian/Ubuntu, the build dependencies are:

```sh
sudo apt-get install libwayland-dev libxkbcommon-dev libegl1-mesa-dev libgbm-dev libdrm-dev libinput-dev libudev-dev libseat-dev fonts-dejavu-core
```

For a nested-only build, use `cargo run --no-default-features --locked --
--backend nested --config ./config.nested.toml`; the native build libraries are
then unnecessary.

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md) for checks.

### Native desktop appearance

Set `[appearance] color_scheme = "dark"` (default) or `"light"` in your
FractalWM config and press Meta+R to apply it. Native startup and reload publish
this preference through `org.gnome.desktop.interface` GSettings and select the
matching Adwaita GTK theme. Nested sessions leave the host preference alone.
These are persistent user desktop settings, shared with other GTK desktops.
Compositor tile colors remain independently configurable.

Install `gsettings-desktop-schemas`, `xdg-desktop-portal`, and
`xdg-desktop-portal-gtk`, and run inside a D-Bus user session. The development
installer includes `fractalwm-portals.conf` selecting the GTK Settings backend,
using the desktop-specific [portal configuration](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html).
Applications that follow the system color-scheme preference receive updates;
explicit application overrides still take precedence. Alacritty's
[`decorations_theme_variant`](https://alacritty.org/config-alacritty.html)
should be `"None"` (the default) to follow the system; its terminal color palette
is an application setting.

Native pointers use the installed Xcursor theme (`default`, with Adwaita as a
fallback). Set `XCURSOR_THEME` and `XCURSOR_SIZE` before launching FractalWM to
choose a different theme or size. Application cursor surfaces, hotspots, hidden
cursors, and animated theme frames are supported. Applications supporting
`xdg-decoration` are configured for server-side decorations and hide their own
titlebar. FractalWM currently draws titles for tab groups only; standalone windows
(including terminals) have a border without a titlebar.
