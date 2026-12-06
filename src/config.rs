//! Startup and runtime configuration, independent of the Wayland connection.
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

pub use fractal_core::desktop::shortcuts::Action;
#[cfg(test)]
use fractal_core::desktop::shortcuts::DEFAULT_BINDINGS;

/// Native sessions select Meta; nested sessions select Ctrl+Alt.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub enum InputModifier {
    #[serde(alias = "Super", alias = "Logo")]
    Meta,
    #[default]
    #[serde(rename = "Ctrl+Alt")]
    CtrlAlt,
}

impl InputModifier {
    fn prefix(self) -> &'static str {
        match self {
            Self::Meta => "Meta",
            Self::CtrlAlt => "Ctrl+Alt",
        }
    }

    pub fn matches(self, modifiers: &ModifiersState) -> bool {
        !modifiers.shift
            && !modifiers.iso_level3_shift
            && !modifiers.iso_level5_shift
            && match self {
                Self::Meta => modifiers.logo && !modifiers.ctrl && !modifiers.alt,
                Self::CtrlAlt => modifiers.ctrl && modifiers.alt && !modifiers.logo,
            }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputSettings {
    pub modifier: InputModifier,
}

/// The fixed split used whenever a new application window opens.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NewWindowPlacement {
    /// Place the new window to the right of the focused tile.
    #[default]
    Horizontal,
    /// Place the new window below the focused tile.
    Vertical,
}

impl NewWindowPlacement {
    pub fn direction(self) -> fractal_core::SplitDirection {
        match self {
            Self::Horizontal => fractal_core::SplitDirection::Right,
            Self::Vertical => fractal_core::SplitDirection::Below,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutSettings {
    pub new_window: NewWindowPlacement,
}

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
                "super" | "logo" | "meta" => &mut binding.logo,
                _ => return Err(format!("unknown modifier {modifier:?}")),
            };
            if *flag {
                return Err(format!("repeated modifier {modifier:?}"));
            }
            *flag = true;
        }
        Ok(binding)
    }

    fn label(self) -> String {
        let mut parts = Vec::new();
        for (enabled, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.logo, "Meta"),
            (self.shift, "Shift"),
        ] {
            if enabled {
                parts.push(name.to_owned());
            }
        }
        let name = match self.key {
            Keysym::Return => "Enter".into(),
            Keysym::Page_Down => "Page Down".into(),
            Keysym::Page_Up => "Page Up".into(),
            Keysym::space => "Space".into(),
            Keysym::plus => "Plus".into(),
            Keysym::KP_Add => "Keypad Plus".into(),
            Keysym::KP_Subtract => "Keypad Minus".into(),
            _ => self
                .key
                .key_char()
                .filter(|c| !c.is_control())
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_else(|| xkb::keysym_get_name(self.key).replace('_', " ")),
        };
        parts.push(name);
        parts.join("+")
    }

    fn chord(self) -> fractal_core::desktop::KeyChord {
        fractal_core::desktop::KeyChord {
            ctrl: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            logo: self.logo,
            extra: false,
            key: self.key.raw(),
        }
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
pub struct Keybindings(
    Vec<(Action, Binding)>,
    BTreeMap<String, String>,
    InputModifier,
);

impl Keybindings {
    fn compile(
        mut overrides: BTreeMap<String, String>,
        modifier: InputModifier,
    ) -> Result<Self, String> {
        for removed in ["split_right", "split_below", "tab_new"] {
            if overrides.contains_key(removed) {
                return Err(format!(
                    "keybindings.{removed} was removed: configure [layout] new_window = \"horizontal\" or \"vertical\" for new windows; drag windows and tabs to organize existing layouts"
                ));
            }
        }
        let original_overrides = overrides.clone();
        let mut bindings = Vec::new();
        for (name, action, default) in
            crate::policy::behavior::query(fractal_core::desktop::DefaultBindings {})
        {
            let shortcut = overrides
                .remove(&name)
                .unwrap_or_else(|| default.replacen("Ctrl+Alt", modifier.prefix(), 1));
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
        Ok(Self(bindings, original_overrides, modifier))
    }

    /// Describe the same compiled bindings and alias precedence used for dispatch.
    pub fn entries(&self) -> Vec<(String, &'static str)> {
        self.live_bindings()
            .iter()
            .map(|(action, binding)| {
                let mut labels = vec![binding.label()];
                let aliases: &[Keysym] = match (action, binding.key) {
                    (Action::ZoomIn, Keysym::equal | Keysym::plus) => {
                        &[Keysym::plus, Keysym::KP_Add]
                    }
                    (Action::ZoomOut, Keysym::minus) => &[Keysym::KP_Subtract],
                    _ => &[],
                };
                for &key in aliases {
                    let alias = Binding {
                        key,
                        shift: binding.shift || key == Keysym::plus,
                        ..*binding
                    };
                    let modifiers = ModifiersState {
                        ctrl: alias.ctrl,
                        alt: alias.alt,
                        shift: alias.shift,
                        logo: alias.logo,
                        ..Default::default()
                    };
                    let label = alias.label();
                    if self.action(&modifiers, key) == Some(*action) && !labels.contains(&label) {
                        labels.push(label);
                    }
                }
                (labels.join(" / "), action.description())
            })
            .collect()
    }

    fn live_bindings(&self) -> Vec<(Action, Binding)> {
        Self::compile(self.1.clone(), self.2)
            .map(|bindings| bindings.0)
            .unwrap_or_else(|_| self.0.clone())
    }

    pub fn action(&self, modifiers: &ModifiersState, key: Keysym) -> Option<Action> {
        let bindings = self
            .live_bindings()
            .into_iter()
            .map(|(action, binding)| (action, binding.chord()))
            .collect();
        crate::policy::behavior::query(fractal_core::desktop::Shortcut {
            bindings,
            key: fractal_core::desktop::KeyChord {
                ctrl: modifiers.ctrl,
                alt: modifiers.alt,
                shift: modifiers.shift,
                logo: modifiers.logo,
                extra: modifiers.iso_level3_shift || modifiers.iso_level5_shift,
                key: normalize_key(key).raw(),
            },
        })
    }
}

pub use fractal_core::desktop::appearance::{Appearance, ColorScheme};

#[derive(Clone, Debug)]
pub struct Config {
    source: Option<ConfigSource>,
    default_modifier: InputModifier,
    pub appearance: Appearance,
    appearance_overrides: serde_json::Value,
    pub layout: LayoutSettings,
    pub keybindings: Keybindings,
    pub input: InputSettings,
}

#[derive(Clone, Debug)]
struct ConfigSource {
    path: PathBuf,
    required: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    appearance: BTreeMap<String, toml::Value>,
    layout: LayoutSettings,
    keybindings: BTreeMap<String, String>,
    input: RawInputSettings,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawInputSettings {
    modifier: Option<InputModifier>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source: None,
            default_modifier: InputModifier::default(),
            appearance: Appearance::default(),
            appearance_overrides: serde_json::json!({}),
            layout: LayoutSettings::default(),
            input: InputSettings::default(),
            keybindings: Keybindings::compile(BTreeMap::new(), InputModifier::default())
                .expect("valid default bindings"),
        }
    }
}

impl Config {
    pub fn load(explicit: Option<&Path>) -> Result<Self, String> {
        Self::load_with_modifier(explicit, InputModifier::CtrlAlt)
    }

    pub fn load_with_modifier(
        explicit: Option<&Path>,
        modifier: InputModifier,
    ) -> Result<Self, String> {
        let path = match explicit {
            Some(path) => path.to_path_buf(),
            None => match default_path(
                std::env::var_os("XDG_CONFIG_HOME"),
                std::env::var_os("HOME"),
            ) {
                Some(path) => path,
                None => return Self::defaults(modifier),
            },
        };
        let path = std::path::absolute(path)
            .map_err(|error| format!("could not resolve config path: {error}"))?;
        Self::read_source(
            ConfigSource {
                path,
                required: explicit.is_some(),
            },
            modifier,
        )
    }

    /// Read the same configuration location chosen at startup. A failed reload
    /// leaves this configuration intact; callers apply only a successful result.
    /// A missing default file resets settings to defaults and remains reloadable.
    pub(crate) fn live_appearance(&self) -> Result<Appearance, String> {
        crate::policy::behavior::query(fractal_core::desktop::AppearancePolicy {
            overrides: self.appearance_overrides.clone(),
        })
    }

    pub fn reload(&self) -> Result<Self, String> {
        match &self.source {
            Some(source) => Self::read_source(source.clone(), self.default_modifier),
            None => Self::defaults(self.default_modifier),
        }
    }

    #[cfg(test)]
    fn load_path(path: &Path, required: bool) -> Result<Self, String> {
        let path = std::path::absolute(path)
            .map_err(|error| format!("could not resolve config {}: {error}", path.display()))?;
        Self::read_source(ConfigSource { path, required }, InputModifier::CtrlAlt)
    }

    fn defaults(modifier: InputModifier) -> Result<Self, String> {
        Ok(Self {
            default_modifier: modifier,
            input: InputSettings { modifier },
            keybindings: Keybindings::compile(BTreeMap::new(), modifier)?,
            ..Self::default()
        })
    }

    fn read_source(source: ConfigSource, modifier: InputModifier) -> Result<Self, String> {
        let path = &source.path;
        let mut config = match std::fs::read_to_string(path) {
            Ok(contents) => Self::parse_with_modifier(&contents, modifier)
                .map_err(|error| format!("invalid config {}: {error}", path.display()))?,
            Err(error) if !source.required && error.kind() == std::io::ErrorKind::NotFound => {
                Self::defaults(modifier)?
            }
            Err(error) => return Err(format!("could not read config {}: {error}", path.display())),
        };
        config.default_modifier = modifier;
        config.source = Some(source);
        Ok(config)
    }

    #[cfg(test)]
    fn parse(source: &str) -> Result<Self, String> {
        Self::parse_with_modifier(source, InputModifier::CtrlAlt)
    }

    fn parse_with_modifier(source: &str, default_modifier: InputModifier) -> Result<Self, String> {
        let raw: RawConfig = toml::from_str(source).map_err(|error| error.to_string())?;
        let input = InputSettings {
            modifier: raw.input.modifier.unwrap_or(default_modifier),
        };
        let appearance_overrides =
            serde_json::to_value(raw.appearance).map_err(|error| error.to_string())?;
        let appearance = crate::policy::behavior::query(fractal_core::desktop::AppearancePolicy {
            overrides: appearance_overrides.clone(),
        })?;
        Ok(Self {
            source: None,
            default_modifier,
            appearance,
            appearance_overrides,
            layout: raw.layout,
            keybindings: Keybindings::compile(raw.keybindings, input.modifier)?,
            input,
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

    struct TemporaryConfig {
        directory: PathBuf,
        path: PathBuf,
    }

    impl TemporaryConfig {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let directory = std::env::temp_dir().join(format!(
                "fractalwm-config-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                COUNTER.fetch_add(1, Ordering::Relaxed),
            ));
            std::fs::create_dir(&directory).unwrap();
            Self {
                path: directory.join("config.toml"),
                directory,
            }
        }

        fn write(&self, contents: &str) {
            std::fs::write(&self.path, contents).unwrap();
        }
    }

    impl Drop for TemporaryConfig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_dir(&self.directory);
        }
    }

    #[test]
    fn close_shortcut_follows_profile_and_supports_overrides() {
        for (profile, base) in [
            (
                "Meta",
                ModifiersState {
                    logo: true,
                    ..Default::default()
                },
            ),
            ("Ctrl+Alt", modifiers()),
        ] {
            let config = Config::parse(&format!("[input]\nmodifier = '{profile}'")).unwrap();
            let shifted = ModifiersState {
                shift: true,
                ..base
            };
            assert_eq!(
                config.keybindings.action(&shifted, Keysym::Q),
                Some(Action::Close)
            );
            assert_eq!(config.keybindings.action(&base, Keysym::q), None);
            assert!(
                config
                    .keybindings
                    .entries()
                    .contains(&(format!("{profile}+Shift+Q"), Action::Close.description()))
            );
            let disabled = Config::parse(&format!(
                "[input]\nmodifier = '{profile}'\n[keybindings]\nclose = ''"
            ))
            .unwrap();
            assert_eq!(disabled.keybindings.action(&shifted, Keysym::Q), None);
        }
        let remapped = Config::parse("[keybindings]\nclose = 'Alt+F4'").unwrap();
        assert_eq!(
            remapped.keybindings.action(
                &ModifiersState {
                    alt: true,
                    ..Default::default()
                },
                Keysym::F4
            ),
            Some(Action::Close)
        );
        assert_eq!(
            remapped.keybindings.action(
                &ModifiersState {
                    shift: true,
                    ..modifiers()
                },
                Keysym::Q
            ),
            None
        );
    }

    #[test]
    fn reload_updates_settings_and_invalid_reload_preserves_current_config() {
        let file = TemporaryConfig::new();
        file.write("[appearance]\ngap = 8");
        let config = Config::load(Some(&file.path)).unwrap();
        file.write("[appearance]\ngap = 4\n[keybindings]\nreload_config = 'Super+R'");
        let updated = config.reload().unwrap();
        assert_eq!(config.appearance.gap, 8);
        assert_eq!(updated.appearance.gap, 4);
        let logo = ModifiersState {
            logo: true,
            ..Default::default()
        };
        assert_eq!(
            updated.keybindings.action(&logo, Keysym::R),
            Some(Action::ReloadConfig)
        );
        assert_eq!(updated.keybindings.action(&modifiers(), Keysym::R), None);

        file.write("[appearance]\ngap = -1");
        assert!(
            updated
                .reload()
                .unwrap_err()
                .contains(&file.path.display().to_string())
        );
        assert_eq!(updated.appearance.gap, 4);
        assert_eq!(
            updated.keybindings.action(&logo, Keysym::R),
            Some(Action::ReloadConfig)
        );
        std::fs::remove_file(&file.path).unwrap();
        assert!(updated.reload().is_err());
    }

    #[test]
    fn reload_retains_missing_default_path_and_resets_deleted_default_to_defaults() {
        let file = TemporaryConfig::new();
        let config = Config::load_path(&file.path, false).unwrap();
        file.write("[appearance]\nmargin = 3");
        let updated = config.reload().unwrap();
        assert_eq!(updated.appearance.margin, 3);
        std::fs::remove_file(&file.path).unwrap();
        let reset = updated.reload().unwrap();
        assert_eq!(reset.appearance.margin, 16);
        file.write("[appearance]\nmargin = 6");
        assert_eq!(reset.reload().unwrap().appearance.margin, 6);
    }

    #[test]
    fn relative_startup_path_is_anchored_for_reloading() {
        let config = Config::load(Some(Path::new("./config.example.toml"))).unwrap();
        let source = config.source.as_ref().unwrap();
        assert!(source.path.is_absolute());
        assert!(source.required);
        assert_eq!(
            config.reload().unwrap().appearance.margin,
            config.appearance.margin
        );
    }

    #[test]
    fn placement_is_fixed_configured_and_reloadable() {
        assert_eq!(
            Config::default().layout.new_window,
            NewWindowPlacement::Horizontal
        );
        assert_eq!(
            Config::parse("").unwrap().layout.new_window.direction(),
            fractal_core::SplitDirection::Right
        );
        let file = TemporaryConfig::new();
        file.write("[layout]\nnew_window = 'vertical'");
        let config = Config::load(Some(&file.path)).unwrap();
        assert_eq!(
            config.layout.new_window.direction(),
            fractal_core::SplitDirection::Below
        );
        file.write("[layout]\nnew_window = 'horizontal'");
        let updated = config.reload().unwrap();
        assert_eq!(updated.layout.new_window, NewWindowPlacement::Horizontal);
        assert_eq!(config.layout.new_window, NewWindowPlacement::Vertical);
        file.write("[layout]\nnew_window = 'tabs'");
        assert!(updated.reload().is_err());
        assert_eq!(updated.layout.new_window, NewWindowPlacement::Horizontal);
        for key in [Keysym::V, Keysym::T] {
            assert_eq!(updated.keybindings.action(&modifiers(), key), None);
        }
    }

    #[test]
    fn invalid_placement_and_removed_mode_shortcuts_have_clear_errors() {
        for source in [
            "[layout]\nnew_window = 'tab'",
            "[layout]\nnew_window = 'Horizontal'",
            "[layout]\nnew_window = 1",
            "[layout]\nnew_windows = 'vertical'",
        ] {
            assert!(Config::parse(source).is_err(), "accepted {source}");
        }
        for removed in ["split_right", "split_below", "tab_new"] {
            for binding in ["Ctrl+Alt+T", ""] {
                let error =
                    Config::parse(&format!("[keybindings]\n{removed} = '{binding}'")).unwrap_err();
                assert!(error.contains(removed));
                assert!(error.contains("was removed"));
                assert!(error.contains("[layout] new_window"));
                assert!(error.contains("drag windows and tabs"));
            }
        }
    }

    #[test]
    fn modifier_profiles_switch_default_keys_and_gestures_but_keep_literal_overrides() {
        let meta =
            Config::parse("[input]\nmodifier = 'Meta'\n[keybindings]\nlaunch = 'Ctrl+Alt+Return'")
                .unwrap();
        let logo = ModifiersState {
            logo: true,
            ..Default::default()
        };
        assert!(meta.input.modifier.matches(&logo));
        assert!(!meta.input.modifier.matches(&modifiers()));
        assert_eq!(
            meta.keybindings.action(&logo, Keysym::Left),
            Some(Action::FocusLeft)
        );
        assert_eq!(
            meta.keybindings.action(&logo, Keysym::H),
            Some(Action::MoveLeft)
        );
        assert_eq!(meta.keybindings.action(&logo, Keysym::Return), None);
        assert_eq!(
            meta.keybindings.action(&modifiers(), Keysym::Return),
            Some(Action::Launch)
        );
        for alias in ["Meta", "Super", "Logo"] {
            assert_eq!(
                Binding::parse(&format!("{alias}+Left")).unwrap(),
                Binding::parse("Super+Left").unwrap()
            );
        }
        for extra in [
            ModifiersState {
                shift: true,
                ..logo
            },
            ModifiersState { alt: true, ..logo },
            ModifiersState {
                iso_level3_shift: true,
                ..logo
            },
        ] {
            assert!(!meta.input.modifier.matches(&extra));
        }
        let nested = Config::parse(include_str!("../config.nested.toml")).unwrap();
        assert!(nested.input.modifier.matches(&modifiers()));
        assert_eq!(
            nested.keybindings.action(&modifiers(), Keysym::L),
            Some(Action::MoveRight)
        );
        assert!(
            nested
                .keybindings
                .0
                .iter()
                .all(|(_, binding)| !binding.logo)
        );
    }

    #[test]
    fn zoom_accepts_shifted_plus_and_keypad_without_stealing_explicit_shortcuts() {
        for (profile, base) in [
            ("Ctrl+Alt", modifiers()),
            (
                "Meta",
                ModifiersState {
                    logo: true,
                    ..Default::default()
                },
            ),
        ] {
            let config = Config::parse(&format!("[input]\nmodifier = '{profile}'")).unwrap();
            let shifted = ModifiersState {
                shift: true,
                ..base
            };
            assert_eq!(
                config.keybindings.action(&base, Keysym::equal),
                Some(Action::ZoomIn)
            );
            assert_eq!(
                config.keybindings.action(&shifted, Keysym::plus),
                Some(Action::ZoomIn)
            );
            assert_eq!(
                config.keybindings.action(&base, Keysym::KP_Add),
                Some(Action::ZoomIn)
            );
            assert_eq!(
                config.keybindings.action(&base, Keysym::KP_Subtract),
                Some(Action::ZoomOut)
            );
            let remap = Config::parse(&format!(
                "[input]\nmodifier = '{profile}'\n[keybindings]\nlaunch = '{profile}+Shift+plus'"
            ))
            .unwrap();
            assert_eq!(
                remap.keybindings.action(&shifted, Keysym::plus),
                Some(Action::Launch)
            );
            let disabled = Config::parse(&format!(
                "[input]\nmodifier = '{profile}'\n[keybindings]\nzoom_in = ''"
            ))
            .unwrap();
            assert_eq!(disabled.keybindings.action(&shifted, Keysym::plus), None);
        }
    }

    #[test]
    fn modifier_reload_is_validated_together_with_shortcuts() {
        let file = TemporaryConfig::new();
        file.write("[input]\nmodifier = 'Meta'");
        let config = Config::load(Some(&file.path)).unwrap();
        file.write("[input]\nmodifier = 'Ctrl+Alt'");
        let nested = config.reload().unwrap();
        assert_eq!(nested.input.modifier, InputModifier::CtrlAlt);
        assert_eq!(
            nested.keybindings.action(&modifiers(), Keysym::H),
            Some(Action::MoveLeft)
        );
        file.write("[input]\nmodifier = 'Typo'");
        assert!(nested.reload().is_err());
        assert_eq!(nested.input.modifier, InputModifier::CtrlAlt);
    }

    #[test]
    fn help_lists_live_remaps_omits_disabled_and_respects_alias_precedence() {
        let file = TemporaryConfig::new();
        file.write("[input]\nmodifier = 'Meta'\n[keybindings]\nlaunch = 'Alt+Return'\nfocus_left = ''\nview_back = 'Meta+Shift+plus'");
        let config = Config::load(Some(&file.path)).unwrap();
        let entries = config.keybindings.entries();
        assert!(entries.contains(&("Alt+Enter".into(), Action::Launch.description())));
        assert!(
            !entries
                .iter()
                .any(|(_, description)| *description == Action::FocusLeft.description())
        );
        assert!(entries.contains(&("Meta+/".into(), Action::ShowKeybindings.description())));
        let zoom = entries
            .iter()
            .find(|(_, description)| *description == Action::ZoomIn.description())
            .unwrap();
        assert!(
            !zoom.0.contains("Shift"),
            "explicit binding shadows shifted plus alias"
        );
        assert!(zoom.0.contains("Keypad Plus"));
        file.write("[keybindings]\nlaunch = 'Ctrl+Y'\nshow_keybindings = 'Alt+F1'\nzoom_in = ''");
        let updated = config.reload().unwrap();
        let entries = updated.keybindings.entries();
        assert!(entries.contains(&("Ctrl+Y".into(), Action::Launch.description())));
        assert!(entries.contains(&("Alt+F1".into(), Action::ShowKeybindings.description())));
        assert!(
            !entries
                .iter()
                .any(|(_, description)| *description == Action::ZoomIn.description())
        );
        assert!(!entries.iter().any(|(binding, _)| binding == "Alt+Enter"));
        assert!(Config::parse("[keybindings]\nlaunch = 'Ctrl+Alt+slash'").is_err());
    }

    #[test]
    fn native_modifier_default_survives_missing_partial_and_deleted_configuration() {
        let file = TemporaryConfig::new();
        let source = ConfigSource {
            path: file.path.clone(),
            required: false,
        };
        let missing = Config::read_source(source, InputModifier::Meta).unwrap();
        assert_eq!(missing.input.modifier, InputModifier::Meta);
        file.write("[appearance]\ngap = 4\n[input]\n");
        let partial = missing.reload().unwrap();
        assert_eq!(partial.input.modifier, InputModifier::Meta);
        file.write("[input]\nmodifier = 'Ctrl+Alt'\n");
        assert_eq!(
            partial.reload().unwrap().input.modifier,
            InputModifier::CtrlAlt
        );
        std::fs::remove_file(&file.path).unwrap();
        assert_eq!(
            partial.reload().unwrap().input.modifier,
            InputModifier::Meta
        );
    }

    #[test]
    fn native_defaults_cover_session_commands_without_ctrl_alt() {
        let config = Config::parse_with_modifier("", InputModifier::Meta).unwrap();
        assert!(
            config
                .keybindings
                .0
                .iter()
                .all(|(_, binding)| !(binding.ctrl && binding.alt))
        );
        let meta = ModifiersState {
            logo: true,
            ..Default::default()
        };
        let shifted = ModifiersState {
            shift: true,
            ..meta
        };
        assert_eq!(
            config.keybindings.action(&shifted, Keysym::R),
            Some(Action::Restart)
        );
        assert_eq!(
            config.keybindings.action(&shifted, Keysym::E),
            Some(Action::Quit)
        );
        assert_eq!(
            config.keybindings.action(&shifted, Keysym::B),
            Some(Action::ReloadBehavior)
        );
        for (index, key) in [
            Keysym::F1,
            Keysym::F2,
            Keysym::F3,
            Keysym::F4,
            Keysym::F5,
            Keysym::F6,
            Keysym::F7,
            Keysym::F8,
            Keysym::F9,
            Keysym::F10,
            Keysym::F11,
            Keysym::F12,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                config.keybindings.action(&meta, key),
                Some(Action::SwitchVt(index as u8 + 1))
            );
        }
        let entries = config.keybindings.entries();
        for (_, action, default) in DEFAULT_BINDINGS {
            if default.is_empty() {
                continue;
            }
            assert!(
                entries
                    .iter()
                    .any(|(_, description)| *description == action.description())
            );
        }
        let remapped = Config::parse_with_modifier("[keybindings]\nrestart = 'Alt+F5'\nquit = ''\nswitch_vt_1 = 'Meta+F12'\nswitch_vt_12 = ''", InputModifier::Meta).unwrap();
        assert_eq!(
            remapped.keybindings.action(&meta, Keysym::F12),
            Some(Action::SwitchVt(1))
        );
        assert_eq!(remapped.keybindings.action(&shifted, Keysym::E), None);
        assert!(
            remapped
                .keybindings
                .entries()
                .contains(&("Alt+F5".into(), Action::Restart.description()))
        );
    }

    #[test]
    fn desktop_color_scheme_is_validated_and_reloadable() {
        let file = TemporaryConfig::new();
        file.write("[appearance]\ncolor_scheme = 'dark'");
        let config = Config::load(Some(&file.path)).unwrap();
        assert_eq!(config.appearance.color_scheme, ColorScheme::Dark);
        file.write("[appearance]\ncolor_scheme = 'light'");
        let updated = config.reload().unwrap();
        assert_eq!(updated.appearance.color_scheme, ColorScheme::Light);
        file.write("[appearance]\ncolor_scheme = 'unknown'");
        assert!(updated.reload().is_err());
        assert_eq!(updated.appearance.color_scheme, ColorScheme::Light);
    }

    #[test]
    fn shipped_configuration_is_valid() {
        Config::parse(include_str!("../config.example.toml")).unwrap();
    }

    #[test]
    fn fullscreen_binding_can_be_remapped_or_disabled() {
        let default = Config::default();
        assert_eq!(
            default.keybindings.action(&modifiers(), Keysym::F),
            Some(Action::Fullscreen)
        );
        let remapped = Config::parse("[keybindings]\nfullscreen = 'Super+F'").unwrap();
        assert_eq!(remapped.keybindings.action(&modifiers(), Keysym::F), None);
        assert_eq!(
            remapped.keybindings.action(
                &ModifiersState {
                    logo: true,
                    ..Default::default()
                },
                Keysym::F
            ),
            Some(Action::Fullscreen)
        );
        let disabled = Config::parse("[keybindings]\nfullscreen = ''").unwrap();
        assert_eq!(disabled.keybindings.action(&modifiers(), Keysym::F), None);
    }

    #[test]
    fn appearance_overrides_keep_unspecified_values_and_validate_each_color() {
        let config = Config::parse("[appearance]\nborder_width = 0\ntab_height = 42\ntab_padding = 12\nborder_active = [0.2, 0.3, 0.4, 0.5]").unwrap();
        assert_eq!(config.appearance.border_width, 0);
        assert_eq!(config.appearance.tab_height, 42);
        assert_eq!(config.appearance.tab_padding, 12);
        assert_eq!(config.appearance.border_active, [0.2, 0.3, 0.4, 0.5]);
        assert_eq!(
            config.appearance.border_passive,
            Appearance::default().border_passive
        );
        for color in [
            "background",
            "border_passive",
            "border_selected",
            "border_active",
            "tab_background",
            "tab_selected",
            "tab_active",
            "tab_text",
            "tab_active_text",
        ] {
            let source = format!("[appearance]\n{color} = [0.0, 0.0, nan, 1.0]");
            assert!(Config::parse(&source).unwrap_err().contains(color));
        }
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
            config.keybindings.action(&modifiers(), Keysym::F),
            Some(Action::Fullscreen)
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
        assert_eq!(config.keybindings.action(&shifted, Keysym::F), None);
    }

    #[test]
    fn rejects_typos_invalid_values_and_conflicting_bindings() {
        for source in [
            "[apperance]",
            "[appearance]\ngapp = 3",
            "[appearance]\ngap = -1",
            "[appearance]\nborder_width = -1",
            "[appearance]\ntab_padding = -1",
            "[appearance]\ntab_height = -1",
            "[appearance]\nborder_active = [0.0, inf, 0.0, 1.0]",
            "[appearance]\ntab_text = [0.0, 0.0, 0.0, -0.1]",
            "[appearance]\nbackground = [0.0, 0.0, 0.0, 2.0]",
            "[appearance]\nbackground = [nan, 0.0, 0.0, 1.0]",
            "[keybindings]\nunknown = 'Alt+X'",
            "[keybindings]\nlaunch = 'Ctrl+Alt+f'",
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
