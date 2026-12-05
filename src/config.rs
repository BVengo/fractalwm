//! Startup configuration, independent of the Wayland connection.
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SplitRight,
    SplitBelow,
    Launch,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    TabNew,
    TabNext,
    TabPrevious,
}

const DEFAULT_BINDINGS: &[(&str, Action, &str)] = &[
    ("split_right", Action::SplitRight, "Ctrl+Alt+H"),
    ("split_below", Action::SplitBelow, "Ctrl+Alt+V"),
    ("launch", Action::Launch, "Ctrl+Alt+Return"),
    ("focus_left", Action::FocusLeft, "Ctrl+Alt+Left"),
    ("focus_right", Action::FocusRight, "Ctrl+Alt+Right"),
    ("focus_up", Action::FocusUp, "Ctrl+Alt+Up"),
    ("focus_down", Action::FocusDown, "Ctrl+Alt+Down"),
    ("tab_new", Action::TabNew, "Ctrl+Alt+T"),
    ("tab_next", Action::TabNext, "Ctrl+Alt+Page_Down"),
    ("tab_previous", Action::TabPrevious, "Ctrl+Alt+Page_Up"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    ctrl: bool,
    alt: bool,
    shift: bool,
    logo: bool,
    key: Keysym,
}

impl Binding {
    fn parse(shortcut: &str) -> Result<Self, String> {
        let mut parts: Vec<_> = shortcut.split('+').map(str::trim).collect();
        let name = parts
            .pop()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "a shortcut must end in an XKB key name".to_owned())?;
        // xkbcommon uses CString internally, so reject embedded NUL before calling it.
        if name.contains('\0') {
            return Err("key names cannot contain NUL".into());
        }
        let key = normalize_key(xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE));
        if key == Keysym::NoSymbol {
            return Err(format!("unknown XKB key name {name:?}"));
        }
        let mut binding = Self {
            ctrl: false,
            alt: false,
            shift: false,
            logo: false,
            key,
        };
        for modifier in parts {
            let flag = match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut binding.ctrl,
                "alt" => &mut binding.alt,
                "shift" => &mut binding.shift,
                "super" | "logo" => &mut binding.logo,
                _ => return Err(format!("unknown modifier {modifier:?}")),
            };
            if *flag {
                return Err(format!("repeated modifier {modifier:?}"));
            }
            *flag = true;
        }
        Ok(binding)
    }

    fn matches(self, modifiers: &ModifiersState, key: Keysym) -> bool {
        self.ctrl == modifiers.ctrl
            && self.alt == modifiers.alt
            && self.shift == modifiers.shift
            && self.logo == modifiers.logo
            && !modifiers.iso_level3_shift
            && !modifiers.iso_level5_shift
            && self.key == normalize_key(key)
    }
}

fn normalize_key(key: Keysym) -> Keysym {
    // XKB reports Shift+Tab as ISO_Left_Tab rather than Tab on common keymaps.
    if key == Keysym::ISO_Left_Tab {
        return Keysym::Tab;
    }
    if let Some(character) = key.key_char().filter(|character| character.is_alphabetic()) {
        let mut lowercase = character.to_lowercase();
        if let Some(character) = lowercase.next()
            && lowercase.next().is_none()
        {
            return Keysym::from_char(character);
        }
    }
    key
}

#[derive(Clone, Debug)]
pub struct Keybindings(Vec<(Action, Binding)>);

impl Keybindings {
    fn compile(mut overrides: BTreeMap<String, String>) -> Result<Self, String> {
        let mut bindings = Vec::new();
        for &(name, action, default) in DEFAULT_BINDINGS {
            let shortcut = overrides.remove(name).unwrap_or_else(|| default.to_owned());
            if shortcut.is_empty() {
                continue;
            }
            let binding = Binding::parse(&shortcut)
                .map_err(|error| format!("keybindings.{name}: {error}"))?;
            if let Some((existing, _)) =
                bindings.iter().find(|(_, candidate)| *candidate == binding)
            {
                return Err(format!(
                    "keybindings.{name}: shortcut {shortcut:?} conflicts with {existing:?}"
                ));
            }
            bindings.push((action, binding));
        }
        if let Some(name) = overrides.keys().next() {
            return Err(format!("unknown keybinding action {name:?}"));
        }
        Ok(Self(bindings))
    }

    pub fn action(&self, modifiers: &ModifiersState, key: Keysym) -> Option<Action> {
        self.0
            .iter()
            .find(|(_, binding)| binding.matches(modifiers, key))
            .map(|(action, _)| *action)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub gap: i32,
    pub margin: i32,
    pub background: [f32; 4],
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            gap: 16,
            margin: 16,
            background: [0.1, 0.1, 0.1, 1.0],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub appearance: Appearance,
    pub keybindings: Keybindings,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    appearance: Appearance,
    keybindings: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            keybindings: Keybindings::compile(BTreeMap::new()).expect("valid default bindings"),
        }
    }
}

impl Config {
    pub fn load(explicit: Option<&Path>) -> Result<Self, String> {
        let path = match explicit {
            Some(path) => path.to_path_buf(),
            None => match default_path(
                std::env::var_os("XDG_CONFIG_HOME"),
                std::env::var_os("HOME"),
            ) {
                Some(path) => path,
                None => return Ok(Self::default()),
            },
        };
        Self::load_path(&path, explicit.is_some())
    }

    fn load_path(path: &Path, required: bool) -> Result<Self, String> {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("could not read config {}: {error}", path.display())),
        };
        Self::parse(&source).map_err(|error| format!("invalid config {}: {error}", path.display()))
    }

    fn parse(source: &str) -> Result<Self, String> {
        let raw: RawConfig = toml::from_str(source).map_err(|error| error.to_string())?;
        if raw.appearance.gap < 0 || raw.appearance.margin < 0 {
            return Err("appearance.gap and appearance.margin must be nonnegative".into());
        }
        if raw
            .appearance
            .background
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err(
                "appearance.background must contain four finite values between 0 and 1".into(),
            );
        }
        Ok(Self {
            appearance: raw.appearance,
            keybindings: Keybindings::compile(raw.keybindings)?,
        })
    }
}

fn default_path(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg.map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            home.filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
        .map(|base| base.join("fractalwm/config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers() -> ModifiersState {
        ModifiersState {
            ctrl: true,
            alt: true,
            ..Default::default()
        }
    }

    #[test]
    fn shipped_configuration_is_valid() {
        Config::parse(include_str!("../config.example.toml")).unwrap();
    }

    #[test]
    fn shifted_tab_matches_xkb_symbol_and_requires_shift() {
        let config = Config::parse("[keybindings]\ntab_previous = 'Ctrl+Alt+Shift+Tab'").unwrap();
        let shifted = ModifiersState {
            shift: true,
            ..modifiers()
        };
        assert_eq!(
            config.keybindings.action(&shifted, Keysym::ISO_Left_Tab),
            Some(Action::TabPrevious)
        );
        assert_eq!(
            config.keybindings.action(&shifted, Keysym::Tab),
            Some(Action::TabPrevious)
        );
        assert_eq!(config.keybindings.action(&modifiers(), Keysym::Tab), None);
        assert_eq!(
            config
                .keybindings
                .action(&modifiers(), Keysym::ISO_Left_Tab),
            None
        );
    }

    #[test]
    fn partial_configuration_preserves_defaults_and_matches_shortcuts() {
        let config = Config::parse(
            "[appearance]\ngap = 8\n[keybindings]\nlaunch = 'Super+Return'\nfocus_left = ''",
        )
        .unwrap();
        assert_eq!(config.appearance.gap, 8);
        assert_eq!(config.appearance.margin, 16);
        assert_eq!(
            config.keybindings.action(&modifiers(), Keysym::H),
            Some(Action::SplitRight)
        );
        assert_eq!(config.keybindings.action(&modifiers(), Keysym::Left), None);
        assert_eq!(
            config.keybindings.action(&modifiers(), Keysym::Return),
            None
        );
        let logo = ModifiersState {
            logo: true,
            ..Default::default()
        };
        assert_eq!(
            config.keybindings.action(&logo, Keysym::Return),
            Some(Action::Launch)
        );
        let shifted = ModifiersState {
            shift: true,
            ..modifiers()
        };
        assert_eq!(config.keybindings.action(&shifted, Keysym::H), None);
    }

    #[test]
    fn rejects_typos_invalid_values_and_conflicting_bindings() {
        for source in [
            "[apperance]",
            "[appearance]\ngapp = 3",
            "[appearance]\ngap = -1",
            "[appearance]\nbackground = [0.0, 0.0, 0.0, 2.0]",
            "[appearance]\nbackground = [nan, 0.0, 0.0, 1.0]",
            "[keybindings]\nunknown = 'Alt+X'",
            "[keybindings]\nlaunch = 'Ctrl+Alt+h'",
            "[keybindings]\nlaunch = 'Ctrl+Bogus+Return'",
            "[keybindings]\nlaunch = 'Ctrl+Ctrl+X'",
            "[keybindings]\nlaunch = 'Ctrl+NotARealKey'",
            "[keybindings]\nlaunch = 'Ctrl+'",
            "[keybindings]\nlaunch = \"Ctrl+\\u0000\"",
        ] {
            assert!(Config::parse(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn resolves_xdg_directory_and_home_fallback() {
        assert_eq!(
            default_path(Some("/tmp/custom".into()), Some("/home/test".into())),
            Some(PathBuf::from("/tmp/custom/fractalwm/config.toml"))
        );
        assert_eq!(
            default_path(Some("relative".into()), Some("/home/test".into())),
            Some(PathBuf::from("/home/test/.config/fractalwm/config.toml"))
        );
        assert_eq!(default_path(None, None), None);
    }

    #[test]
    fn missing_default_file_uses_defaults() {
        let config =
            Config::load_path(Path::new("/nonexistent/fractalwm/config.toml"), false).unwrap();
        assert_eq!(config.appearance.gap, 16);
        assert_eq!(
            config.keybindings.action(&modifiers(), Keysym::Return),
            Some(Action::Launch)
        );
    }

    #[test]
    fn explicit_missing_file_is_an_error_with_path() {
        let path = Path::new("/nonexistent/fractalwm/config.toml");
        assert!(
            Config::load(Some(path))
                .unwrap_err()
                .contains(&path.display().to_string())
        );
    }
}
