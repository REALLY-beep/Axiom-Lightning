//! Data-only appearance packages. CSS, scripts and URLs are never accepted.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Base {
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemePackage {
    pub version: u8,
    pub name: String,
    pub base: Base,
    pub background: String,
    pub panel: String,
    pub text: String,
    pub accent: String,
}

/// Ignore an unknown or damaged optional theme without discarding the session.
pub fn read_optional<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<ThemePackage>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value::<ThemePackage>(value)
        .ok()
        .filter(|p| p.valid()))
}

fn rgb(s: &str) -> Option<[f64; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([
        ((n >> 16) & 255) as f64,
        ((n >> 8) & 255) as f64,
        (n & 255) as f64,
    ])
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let [r, g, b] = rgb.map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl ThemePackage {
    pub fn valid(&self) -> bool {
        if self.version != 1
            || self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.name.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
        {
            return false;
        }
        let (Some(bg), Some(panel), Some(text), Some(accent)) = (
            rgb(&self.background),
            rgb(&self.panel),
            rgb(&self.text),
            rgb(&self.accent),
        ) else {
            return false;
        };
        let dark = matches!(self.base, Base::Dark);
        (luminance(bg) < 0.18) == dark
            && (luminance(panel) < 0.18) == dark
            && contrast(bg, text) >= 4.5
            && contrast(panel, text) >= 4.5
            && contrast(bg, accent) >= 4.5
            && contrast(panel, accent) >= 4.5
    }

    pub fn accent_ink(&self) -> &'static str {
        let color = rgb(&self.accent).unwrap_or([0.0; 3]);
        if contrast(color, [0.0; 3]) >= contrast(color, [255.0; 3]) {
            "#000000"
        } else {
            "#ffffff"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ThemePackage {
        ThemePackage {
            version: 1,
            name: "Graphite".into(),
            base: Base::Dark,
            background: "#151515".into(),
            panel: "#202020".into(),
            text: "#f3f3f1".into(),
            accent: "#FFD400".into(),
        }
    }

    #[test]
    fn validates_colors_and_contrast() {
        let mut p = sample();
        assert!(p.valid());
        assert_eq!(p.accent_ink(), "#000000");
        p.text = "#222222".into();
        assert!(!p.valid());
        p = sample();
        p.accent = "url(https://example.org)".into();
        assert!(!p.valid());
        p = sample();
        p.base = Base::Light;
        assert!(!p.valid());
    }

    #[test]
    fn rejects_unknown_fields() {
        let mut value = serde_json::to_value(sample()).unwrap();
        value["css"] = "body {}".into();
        assert!(serde_json::from_value::<ThemePackage>(value).is_err());
    }
}

#[cfg(test)]
mod session_tests {
    #[test]
    fn invalid_optional_theme_preserves_session() {
        let session: crate::profile::Session = serde_json::from_str(
            r#"{"layout":"rail","theme":"light","custom_theme":{"version":99,"unknown":true}}"#,
        )
        .unwrap();
        assert!(session.custom_theme.is_none());
        assert_eq!(session.layout, crate::profile::Layout::Rail);
        assert_eq!(session.theme, crate::profile::Theme::Light);
    }
}
