# Fractal Window Manager

Name clearly TBD. A zoomable, hierarchical tiling window manager for Linux Wayland.

I saw a fantastic video [What happens when you make an operating system fractal?](https://www.youtube.com/watch?v=Kd9AbKawwhg) by Dan Fessler,
and the look and feel immediately clicked for me in a way that other Linux WMs currently do not. I have spent a lot of time playing with
Hyprland, Sway, Niri, you name it. Niri is what I presently use, but still feel that navigation is a bit difficult.

The original project [TrellisWM](https://trelliswm.app/) was initially just a proof of concept written in TypeScript, but Fessler
then started to create a real WM for Mac after the great reception to it. This is my attempt to bring it into Linux. I do not
claim any credit for the ideas here at this stage, I just really wanted to be able to use what was demoed for myself. Perhaps this
will come into its own as a unique Linux WM but, for now, that is not my goal.

## Running the prototype

Must be run on Wayland.
Open a nested compositor window and run the prototype:

```sh
cargo run --locked -- --config ./config.nested.toml
```

### Controls

The Meta profile in [config.example.toml](config.example.toml) uses Meta
(also called Super or Logo) for the shortcuts below. When running inside another
WM, use [config.nested.toml](config.nested.toml): it replaces Meta with Ctrl+Alt
for default shortcuts and mouse gestures. No configuration also uses Ctrl+Alt
while the compositor is a nested prototype. The outer WM can consume Meta before
FractalWM receives it, so the nested profile avoids those conflicts.

| Shortcut | Action |
| --- | --- |
| Meta+Enter | Launch another instance of the configured application |
| Meta+Arrow keys | Focus the nearest tile in that direction |
| Meta+Page Down / Page Up | Switch to the next / previous tab |
| Meta+R | Reload configuration |
| Meta+Shift+Arrow keys | Grow the focused tile toward a split boundary |
| Meta+F | Toggle fullscreen for the focused window |
| Meta+= / - | Step into the region under the pointer / out to its parent |
| Meta+Home | Frame the focused panel |
| Meta+Space | Show the complete layout |
| Meta+[ / ] | Go back / forward through views |
| Meta+mouse wheel | Zoom in toward the pointer / out |
| Meta+right drag | Select a region and frame its panels |
| Meta+H / J / K / L | Move the focused panel beside its directional neighbor |
| Left drag a window title bar or border | Move the window to another tile |
| Meta+left drag inside a window | Move a window using its content area |
| Left click / drag a tab | Select / move that tab and its contents |
| Escape during a drag | Cancel the move or region selection |


Focus navigation follows the tile geometry, preferring windows aligned with the
current tile. It stops at the layout's edges. If no window is focused, an arrow
shortcut selects the first visible tile.

Zooming steps through the recursive hierarchy toward the panel under the pointer,
with keyboard focus as a fallback. Framing a panel or a group makes it fill the
available layout area while keeping the underlying arrangement intact. Zoom out
to reveal its parent, or show everything to return to the complete desktop. View
history remembers up to 64 transitions. These views currently reflow real clients
immediately; animated camera scaling and free panning remain future work.

Hold Meta (Ctrl+Alt in the nested profile) and drag with the **right mouse button**
to draw a selection rectangle. Panels whose centers fall inside it fill the view on release, keeping
their split relationships and proportions. The rectangle has a visible preview;
Escape cancels it, and an empty selection leaves the view unchanged. New windows
opened in a framed view join that view. Closing or moving windows preserves the
remaining view using window identities rather than tree positions.

Keyboard panel moves use the visible directional neighbor and stop at the edges.
To dock beside the entire current region, drag a panel or tab into the outer
24 pixels of the compositor output. The preview names the view edge being used;
dragging a tab carries its complete nested layout.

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
including nested splits. Tabs use the actual window title, preserve case and
Unicode, and size to their titles from the left edge. Long titles are ellipsized
and tabs shrink when their bar fills.

Split resizing changes the nearest boundary in the chosen direction by five
percentage points, with limits to keep both sides usable. Fullscreen fills the
output and preserves the layout underneath; toggling it off restores that layout.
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
region. Keyboard panel movement uses Meta+H/J/K/L (left/down/up/right), or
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

Appearance settings include independent margins and gaps, border thickness,
passive/hovered/active border colors, and tab height, padding, and colors. Colors
use RGBA components from 0 to 1. See [config.example.toml](config.example.toml)
for every option. Meta+R applies appearance and shortcut changes together;
a rejected reload keeps the previous settings.

### Build requirements

Use stable Rust and development libraries for Wayland, xkbcommon and EGL, plus
an OpenGL ES capable graphics stack and an installed sans-serif font. On Arch/EndeavourOS:

```sh
sudo pacman -S --needed wayland libxkbcommon libglvnd alacritty ttf-dejavu
```

On Debian/Ubuntu, the build dependencies are:

```sh
sudo apt-get install libwayland-dev libxkbcommon-dev libegl1-mesa-dev fonts-dejavu-core
```

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md) for checks.
