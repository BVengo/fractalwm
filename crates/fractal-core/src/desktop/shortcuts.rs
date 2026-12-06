//! Serializable commands and default shortcut policy.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ShowKeybindings,
    Launch,
    Close,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    TabNext,
    TabPrevious,
    ReloadConfig,
    Restart,
    RebuildHost,
    ReloadBehavior,
    Quit,
    SwitchVt(u8),
    ResizeLeft,
    ResizeRight,
    ResizeUp,
    ResizeDown,
    Fullscreen,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    FrameFocused,
    ViewBack,
    ViewForward,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
}

impl Action {
    pub fn description(self) -> &'static str {
        match self {
            Self::ShowKeybindings => "Show keyboard shortcuts",
            Self::Launch => "Launch an application",
            Self::Close => "Close the focused window",
            Self::FocusLeft => "Focus the tile to the left",
            Self::FocusRight => "Focus the tile to the right",
            Self::FocusUp => "Focus the tile above",
            Self::FocusDown => "Focus the tile below",
            Self::TabNext => "Switch to the next tab",
            Self::TabPrevious => "Switch to the previous tab",
            Self::ReloadConfig => "Reload configuration",
            Self::ReloadBehavior => "Rebuild/reload behavior (dev only; keeps windows)",
            Self::RebuildHost => "Rebuild/install and restart (dev only; closes windows)",
            Self::Restart => "Restart compositor (closes application windows)",
            Self::Quit => "Exit compositor session",
            Self::SwitchVt(_) => "Switch Linux virtual terminal (native only)",
            Self::ResizeLeft => "Move the nearest split seam left",
            Self::ResizeRight => "Move the nearest split seam right",
            Self::ResizeUp => "Move the nearest split seam up",
            Self::ResizeDown => "Move the nearest split seam down",
            Self::Fullscreen => "Toggle focused window fullscreen",
            Self::ZoomIn => "Frame a smaller region around focus",
            Self::ZoomOut => "Frame the parent region",
            Self::ZoomReset => "Toggle overview / restore view",
            Self::FrameFocused => "Frame the focused panel / restore view",
            Self::ViewBack => "Go back to the previous view",
            Self::ViewForward => "Go forward through views",
            Self::MoveLeft => "Reorder the focused panel left",
            Self::MoveRight => "Reorder the focused panel right",
            Self::MoveUp => "Reorder the focused panel up",
            Self::MoveDown => "Reorder the focused panel down",
        }
    }
}

pub const DEFAULT_BINDINGS: &[(&str, Action, &str)] = &[
    (
        "show_keybindings",
        Action::ShowKeybindings,
        "Ctrl+Alt+slash",
    ),
    ("launch", Action::Launch, "Ctrl+Alt+Return"),
    ("close", Action::Close, "Ctrl+Alt+Shift+Q"),
    ("focus_left", Action::FocusLeft, "Ctrl+Alt+Left"),
    ("focus_right", Action::FocusRight, "Ctrl+Alt+Right"),
    ("focus_up", Action::FocusUp, "Ctrl+Alt+Up"),
    ("focus_down", Action::FocusDown, "Ctrl+Alt+Down"),
    ("tab_next", Action::TabNext, "Ctrl+Alt+Page_Down"),
    ("tab_previous", Action::TabPrevious, "Ctrl+Alt+Page_Up"),
    ("reload_config", Action::ReloadConfig, "Ctrl+Alt+R"),
    ("restart", Action::Restart, "Ctrl+Alt+Shift+R"),
    (
        "reload_behavior",
        Action::ReloadBehavior,
        "Ctrl+Alt+Shift+B",
    ),
    ("rebuild_host", Action::RebuildHost, ""),
    ("quit", Action::Quit, "Ctrl+Alt+Shift+E"),
    ("switch_vt_1", Action::SwitchVt(1), "Ctrl+Alt+F1"),
    ("switch_vt_2", Action::SwitchVt(2), "Ctrl+Alt+F2"),
    ("switch_vt_3", Action::SwitchVt(3), "Ctrl+Alt+F3"),
    ("switch_vt_4", Action::SwitchVt(4), "Ctrl+Alt+F4"),
    ("switch_vt_5", Action::SwitchVt(5), "Ctrl+Alt+F5"),
    ("switch_vt_6", Action::SwitchVt(6), "Ctrl+Alt+F6"),
    ("switch_vt_7", Action::SwitchVt(7), "Ctrl+Alt+F7"),
    ("switch_vt_8", Action::SwitchVt(8), "Ctrl+Alt+F8"),
    ("switch_vt_9", Action::SwitchVt(9), "Ctrl+Alt+F9"),
    ("switch_vt_10", Action::SwitchVt(10), "Ctrl+Alt+F10"),
    ("switch_vt_11", Action::SwitchVt(11), "Ctrl+Alt+F11"),
    ("switch_vt_12", Action::SwitchVt(12), "Ctrl+Alt+F12"),
    ("resize_left", Action::ResizeLeft, "Ctrl+Alt+Shift+Left"),
    ("resize_right", Action::ResizeRight, "Ctrl+Alt+Shift+Right"),
    ("resize_up", Action::ResizeUp, "Ctrl+Alt+Shift+Up"),
    ("resize_down", Action::ResizeDown, "Ctrl+Alt+Shift+Down"),
    ("fullscreen", Action::Fullscreen, "Ctrl+Alt+F"),
    ("zoom_in", Action::ZoomIn, "Ctrl+Alt+equal"),
    ("zoom_out", Action::ZoomOut, "Ctrl+Alt+minus"),
    ("zoom_reset", Action::ZoomReset, "Ctrl+Alt+space"),
    ("frame_focused", Action::FrameFocused, "Ctrl+Alt+Home"),
    ("view_back", Action::ViewBack, "Ctrl+Alt+bracketleft"),
    ("view_forward", Action::ViewForward, "Ctrl+Alt+bracketright"),
    ("move_left", Action::MoveLeft, "Ctrl+Alt+H"),
    ("move_right", Action::MoveRight, "Ctrl+Alt+L"),
    ("move_up", Action::MoveUp, "Ctrl+Alt+K"),
    ("move_down", Action::MoveDown, "Ctrl+Alt+J"),
];

/// XKB parsing and normalization stay with the host keyboard adapter.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    pub extra: bool,
    pub key: u32,
}

pub fn action(bindings: &[(Action, KeyChord)], key: KeyChord) -> Option<Action> {
    bindings
        .iter()
        .find(|(_, binding)| *binding == key)
        .map(|(action, _)| *action)
        .or_else(|| {
            bindings.iter().find_map(|(action, binding)| {
                let mut alias = key;
                match (action, binding.key, key.key) {
                    (Action::ZoomIn, 0x3d | 0x2b, 0x2b) => {
                        alias.key = binding.key;
                        if !binding.shift {
                            alias.shift = false;
                        }
                    }
                    (Action::ZoomIn, 0x3d | 0x2b, 0xffab) | (Action::ZoomOut, 0x2d, 0xffad) => {
                        alias.key = binding.key;
                    }
                    _ => return None,
                }
                (*binding == alias).then_some(*action)
            })
        })
}
