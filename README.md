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
cargo run --locked
```

### Controls

| Shortcut | Action |
| --- | --- |
| Ctrl+Alt+Enter | Launch another instance of the configured application |
| Ctrl+Alt+Arrow keys | Focus the nearest tile in that direction |
| Ctrl+Alt+Page Down / Page Up | Switch to the next / previous tab |
| Ctrl+Alt+R | Reload configuration |
| Ctrl+Alt+Shift+Arrow keys | Grow the focused tile toward a split boundary |
| Ctrl+Alt+F | Toggle fullscreen for the focused window |
| Left drag a window title bar or border | Move the window to another tile |
| Ctrl+Alt+left drag inside a window | Move a window using its content area |
| Left click / drag a tab | Select / move that tab and its contents |
| Escape during a drag | Cancel the move |


Focus navigation follows the tile geometry, preferring windows aligned with the
current tile. It stops at the layout's edges. If no window is focused, an arrow
shortcut selects the first visible tile.

New windows always split the focused tile using the configured placement policy.
Horizontal placement puts the new window beside it; vertical placement puts the
new window below it. Move windows afterward by dragging their title bar or border,
or by holding Ctrl+Alt while dragging inside the content area.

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
A missing default file uses built-in defaults. For development, use the checked-in
[config.example.toml](config.example.toml):

```sh
cargo run --locked -- --config ./config.example.toml
```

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
for every option. Ctrl+Alt+R applies appearance and shortcut changes together;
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
