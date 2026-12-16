use std::{collections::BTreeMap, env, fs, io, path::PathBuf};

#[derive(Debug, Default)]
pub struct Settings {
    values: BTreeMap<String, String>,
    from_file: bool,
    destination: Option<PathBuf>,
}

impl Settings {
    pub fn preview(theme: &str) -> Self {
        Self::parse(&format!(
            "Theme={theme}\nTitleBarFontSize=12\nFontName=Microsoft YaHei UI\nBottomCapsuleStyle=Rounded"
        ))
    }

    pub fn read() -> Self {
        if env::args_os().nth(1).is_some_and(|a| a.to_string_lossy().starts_with("--render-")) {
            return Self::preview(crate::glass::THEME);
        }
        let Some((native, legacy)) = paths() else {
            return Self::default();
        };
        let mut settings = fs::read_to_string(&native)
            .or_else(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    fs::read_to_string(legacy)
                } else {
                    Err(err)
                }
            })
            .map_or_else(|_| Self::default(), |text| Self::parse(&text));
        settings.destination = Some(native);
        settings
    }

    fn parse(text: &str) -> Self {
        let values = text
            .trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|line| {
                let (key, value) = line.split_once('=')?;
                let key = key.trim();
                (!key.is_empty()).then(|| (key.to_owned(), value.trim().to_owned()))
            })
            .collect();
        Self {
            values,
            from_file: true,
            destination: None,
        }
    }

    pub fn string(&self, key: &str, default: &'static str) -> &str {
        self.values
            .get(key)
            .filter(|value| !value.is_empty())
            .map_or(default, String::as_str)
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        match self.string(key, "") {
            value if value.eq_ignore_ascii_case("true") => true,
            value if value.eq_ignore_ascii_case("false") => false,
            _ => default,
        }
    }

    pub fn refresh(&self) -> u64 {
        self.string("RefreshSeconds", "")
            .parse::<i64>()
            .map_or(15, |value| value.clamp(5, 3600) as u64)
    }

    pub fn onboarding_completed(&self) -> bool {
        self.flag("OnboardingCompleted", self.from_file)
    }

    pub fn opacity(&self) -> u8 {
        self.string("OverlayOpacityPercent", "100")
            .parse::<u8>()
            .unwrap_or(100)
            .clamp(35, 100)
    }

    pub fn transparent_background(&self) -> Option<u32> {
        (self.string("BottomCapsuleStyle", "Rounded") == "TextOnly").then(|| {
            if self.string("Theme", "RainbowText") == "RainbowText" {
                0xf8f5f2
            } else {
                self.colors().0
            }
        })
    }

    pub fn gradient_end(&self) -> Option<u32> {
        match self.string("Theme", "RainbowText") {
            "OrangeGradient" => Some(0x3266ae),
            "PinkGradient" => Some(0x845374),
            "FrostedGlass" => Some(0xe8e0d8),
            "NeonBlue" => Some(0x64341d),
            _ => None,
        }
    }

    pub fn font_size(&self) -> f32 {
        let size = self
            .string("TitleBarFontSize", "")
            .parse::<f32>()
            .ok()
            .filter(|size| size.is_finite())
            .unwrap_or(12.0);
        if !self.values.contains_key("FontSizeSettingsVersion") && (size - 8.5).abs() < 0.01 {
            return 12.0;
        }
        size.clamp(6.0, 18.0)
    }

    pub fn colors(&self) -> (u32, u32) {
        if let Some(glass) = crate::glass::Material::current(self.string("Theme", "RainbowText")) {
            let (base, _, ink, _, _) = glass.palette();
            return (base, ink);
        }
        match self.string("Theme", "RainbowText") {
            "DarkCard" => (0x282521, 0xf3f0ec),
            "NeonBlue" => (0x372918, 0xffe27a),
            "OrangeGradient" => (0x194166, 0xd6f4ff),
            "PinkGradient" => (0x442446, 0xecc9ff),
            "LightCard" | "FrostedGlass" => (0xf8f5f2, 0x392e24),
            "Custom" => {
                let argb = self
                    .string("CustomBackgroundArgb", "-15178837")
                    .parse::<i32>()
                    .unwrap_or(-15178837) as u32;
                let rgb = (argb & 0xff00) | ((argb & 0xff) << 16) | ((argb >> 16) & 0xff);
                let light = (rgb & 0xff) * 3 + ((rgb >> 8) & 0xff) * 6 + ((rgb >> 16) & 0xff);
                (rgb, if light > 1500 { 0x251c15 } else { 0xffffff })
            }
            _ => (0x2d2420, 0xfbf5ee),
        }
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        let previous = self.values.insert(key.to_owned(), value.to_string());
        if self.save().is_err() {
            if let Some(previous) = previous {
                self.values.insert(key.to_owned(), previous);
            } else {
                self.values.remove(key);
            }
        }
    }

    fn save(&mut self) -> io::Result<()> {
        // Only read() can grant a writable destination. Preview and parsed fixtures
        // never resolve LOCALAPPDATA during mutation, even on a worker thread.
        let Some(path) = &self.destination else { return Ok(()) };
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory)?;
        if !self.values.contains_key("OnboardingCompleted") {
            self.values
                .insert("OnboardingCompleted".to_owned(), self.from_file.to_string());
        }
        let text = self
            .values
            .iter()
            .map(|(key, value)| format!("{key}={value}\r\n"))
            .collect::<String>();
        let pending = directory.join(format!("settings-{}.tmp", std::process::id()));
        fs::write(&pending, text)?;
        if let Err(error) = fs::rename(&pending, path) {
            let _ = fs::remove_file(pending);
            return Err(error);
        }
        self.from_file = true;
        Ok(())
    }
}

fn paths() -> Option<(PathBuf, PathBuf)> {
    let root = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    #[cfg(test)]
    if !(root.parent() == Some(env::temp_dir().as_path())
        && root.file_name()?.to_str()?.starts_with("codex-glass-test-")
        && env::var_os("OVERLAY_GLASS_SETTINGS_FIXTURE").is_some())
        && !root.ends_with("owned-glass-settings")
    {
        return None;
    }
    Some((
        root.join("CodexUsageOverlayNative/settings.ini"),
        root.join("Programs/Codex Usage Overlay/settings.ini"),
    ))
}

#[test]
fn existing_settings_preserve_bom_old_fonts_and_invalid_values() {
    let settings = Settings::parse(
        "\u{feff}RefreshSeconds=-13\nTitleBarFontSize=8.5\nContextStripEnabled=True\nFuture=value",
    );
    assert_eq!(settings.refresh(), 5);
    assert_eq!(settings.font_size(), 12.0);
    assert!(settings.flag("ContextStripEnabled", false));
    assert_eq!(settings.string("Future", ""), "value");
}

#[test]
fn preview_changes_are_memory_only() {
    let mut cfg = Settings::preview("LiquidGlass");
    cfg.set("GlassMode", "Crystal");
    assert_eq!(cfg.string("GlassMode", ""), "Crystal");
    assert!(cfg.destination.is_none());
    assert_ne!(Settings::read().string("GlassMode", ""), "Crystal");
}
