#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    #[default]
    Dark,
    Light,
}

impl ColorScheme {
    pub fn preference(self) -> &'static str {
        match self {
            Self::Dark => "prefer-dark",
            Self::Light => "prefer-light",
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub color_scheme: ColorScheme,
    pub gap: i32,
    pub margin: i32,
    pub background: [f32; 4],
    pub border_width: i32,
    pub corner_radius: i32,
    pub border_passive: [f32; 4],
    pub border_selected: [f32; 4],
    pub border_active: [f32; 4],
    pub tab_height: i32,
    pub tab_padding: i32,
    pub tab_background: [f32; 4],
    pub tab_selected: [f32; 4],
    pub tab_active: [f32; 4],
    pub tab_text: [f32; 4],
    pub tab_active_text: [f32; 4],
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            color_scheme: ColorScheme::default(),
            gap: 16,
            margin: 16,
            background: [0.1, 0.1, 0.1, 1.0],
            border_width: 2,
            corner_radius: 12,
            border_passive: [0.24, 0.27, 0.32, 1.0],
            border_selected: [0.53, 0.63, 0.76, 1.0],
            border_active: [0.36, 0.69, 0.95, 1.0],
            tab_height: 28,
            tab_padding: 8,
            tab_background: [0.15, 0.17, 0.21, 1.0],
            tab_selected: [0.27, 0.32, 0.40, 1.0],
            tab_active: [0.22, 0.36, 0.49, 1.0],
            tab_text: [0.72, 0.76, 0.83, 1.0],
            tab_active_text: [0.95, 0.97, 1.0, 1.0],
        }
    }
}

impl Appearance {
    pub fn valid(&self) -> bool {
        [
            self.gap,
            self.margin,
            self.border_width,
            self.tab_height,
            self.tab_padding,
        ]
        .iter()
        .all(|value| (0..=65536).contains(value))
            && (0..=256).contains(&self.corner_radius)
            && [
                self.background,
                self.border_passive,
                self.border_selected,
                self.border_active,
                self.tab_background,
                self.tab_selected,
                self.tab_active,
                self.tab_text,
                self.tab_active_text,
            ]
            .iter()
            .flatten()
            .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
    }
}
pub fn resolve(overrides: &serde_json::Value) -> Result<Appearance, String> {
    let mut defaults = serde_json::to_value(Appearance::default()).map_err(|e| e.to_string())?;
    for (name, value) in overrides
        .as_object()
        .ok_or("appearance settings must be a table")?
    {
        if defaults.get(name).is_none() {
            return Err(format!("unknown appearance field {name:?}"));
        }
        match name.as_str() {
            "corner_radius" => {
                if !value
                    .as_i64()
                    .is_some_and(|value| (0..=256).contains(&value))
                {
                    return Err("appearance.corner_radius must be between 0 and 256".into());
                }
            }
            "gap" | "margin" | "border_width" | "tab_height" | "tab_padding" => {
                if !value
                    .as_i64()
                    .is_some_and(|value| (0..=65536).contains(&value))
                {
                    return Err(format!(
                        "appearance.{name} must be nonnegative and at most 65536"
                    ));
                }
            }
            "color_scheme" => {}
            _ => {
                if !value.as_array().is_some_and(|color| {
                    color.len() == 4
                        && color.iter().all(|value| {
                            value.as_f64().is_some_and(|value| {
                                value.is_finite() && (0.0..=1.0).contains(&value)
                            })
                        })
                }) {
                    return Err(format!(
                        "appearance.{name} must contain four finite values between 0 and 1"
                    ));
                }
            }
        }
        defaults[name] = value.clone();
    }
    let result: Appearance = serde_json::from_value(defaults).map_err(|e| e.to_string())?;
    if !result.valid() {
        return Err("appearance geometry must be nonnegative and at most 65536; colors must contain four finite values between 0 and 1".into());
    }
    Ok(result)
}
