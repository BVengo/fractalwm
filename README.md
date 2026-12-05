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
| Ctrl+Alt+H | Place the next window to the right of the focused window |
| Ctrl+Alt+V | Place the next window below the focused window |
| Ctrl+Alt+Enter | Launch another instance of the configured application |
| Ctrl+Alt+Arrow keys | Focus the nearest tile in that direction |


Focus navigation follows the tile geometry, preferring windows aligned with the
current tile. It stops at the layout's edges. If no window is focused, an arrow
shortcut selects the first visible tile.

### Build requirements

Use stable Rust and development libraries for Wayland, xkbcommon and EGL, plus
an OpenGL ES capable graphics stack. On Arch/EndeavourOS:

```sh
sudo pacman -S --needed wayland libxkbcommon libglvnd alacritty
```

On Debian/Ubuntu, the build dependencies are:

```sh
sudo apt-get install libwayland-dev libxkbcommon-dev libegl1-mesa-dev
```

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md) for checks.
