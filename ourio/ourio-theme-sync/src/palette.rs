//! Color primitives and Ourio terminal theme palette model.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ThemeSyncError;

/// An 8-bit sRGB color triple.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgb8 {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
}

impl Rgb8 {
    /// Constructs a new 8-bit RGB color.
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_theme_sync::palette::Rgb8;
    ///
    /// let ink = Rgb8::new(0x17, 0x19, 0x18);
    /// assert_eq!(ink.to_hex(), "#171918");
    /// ```
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parses a `#rgb`, `#rgba`, `#rrggbb`, or `#rrggbbaa` hex color (leading `#` optional).
    ///
    /// Alpha channels in `#rgba` / `#rrggbbaa` are validated as hex digits and discarded
    /// because terminal palettes and Zellij KDL themes use 24-bit RGB channels.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::Rgb8;
    ///
    /// let color = Rgb8::from_hex("#171918")?;
    /// assert_eq!(color, Rgb8::new(0x17, 0x19, 0x18));
    /// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::InvalidHexColor`] if the string is not valid hex of length
    /// 3, 4, 6, or 8.
    pub fn from_hex(input: &str) -> Result<Self, ThemeSyncError> {
        let trimmed = input.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        let bytes = hex.as_bytes();

        let err = || ThemeSyncError::InvalidHexColor {
            input: input.to_owned(),
        };

        match bytes {
            [r, g, b] => {
                let r = parse_nibble(*r).ok_or_else(err)?;
                let g = parse_nibble(*g).ok_or_else(err)?;
                let b = parse_nibble(*b).ok_or_else(err)?;
                Ok(Self::new((r << 4) | r, (g << 4) | g, (b << 4) | b))
            }
            [r, g, b, a] => {
                let r = parse_nibble(*r).ok_or_else(err)?;
                let g = parse_nibble(*g).ok_or_else(err)?;
                let b = parse_nibble(*b).ok_or_else(err)?;
                let _ = parse_nibble(*a).ok_or_else(err)?;
                Ok(Self::new((r << 4) | r, (g << 4) | g, (b << 4) | b))
            }
            [r1, r2, g1, g2, b1, b2] => {
                let r = parse_byte(*r1, *r2).ok_or_else(err)?;
                let g = parse_byte(*g1, *g2).ok_or_else(err)?;
                let b = parse_byte(*b1, *b2).ok_or_else(err)?;
                Ok(Self::new(r, g, b))
            }
            [r1, r2, g1, g2, b1, b2, a1, a2] => {
                let r = parse_byte(*r1, *r2).ok_or_else(err)?;
                let g = parse_byte(*g1, *g2).ok_or_else(err)?;
                let b = parse_byte(*b1, *b2).ok_or_else(err)?;
                let _ = parse_byte(*a1, *a2).ok_or_else(err)?;
                Ok(Self::new(r, g, b))
            }
            _ => Err(err()),
        }
    }

    /// Formats the color as an uppercase `#RRGGBB` string.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::Rgb8;
    ///
    /// assert_eq!(Rgb8::new(0xFA, 0xF9, 0xF6).to_hex(), "#FAF9F6");
    /// ```
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Formats the color as a Zellij KDL RGB triple (`r g b`).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::Rgb8;
    ///
    /// assert_eq!(Rgb8::new(23, 25, 24).to_zellij_rgb(), "23 25 24");
    /// ```
    #[must_use]
    pub fn to_zellij_rgb(self) -> String {
        format!("{} {} {}", self.r, self.g, self.b)
    }

    /// Linearly interpolates between `self` and `other` for `t` clamped to `0.0..=1.0`.
    ///
    /// Non-finite `t` values (`NaN`, `±inf`) return `self`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::Rgb8;
    ///
    /// let mid = Rgb8::new(0, 0, 0).lerp(Rgb8::new(200, 100, 50), 0.5);
    /// assert_eq!(mid, Rgb8::new(100, 50, 25));
    /// ```
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        if !t.is_finite() || t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return other;
        }
        let inv = 1.0 - t;
        let mix = |a: u8, b: u8| -> u8 {
            let af = f32::from(a);
            let bf = f32::from(b);
            (af * inv + bf * t).round().clamp(0.0, 255.0) as u8
        };
        Self::new(
            mix(self.r, other.r),
            mix(self.g, other.g),
            mix(self.b, other.b),
        )
    }
}

impl fmt::Display for Rgb8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

fn parse_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((parse_nibble(hi)? << 4) | parse_nibble(lo)?)
}

/// Complete terminal color palette synchronized across Ourio and Zellij.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OurioThemePalette {
    /// Safe theme identifier (ASCII letters, digits, `-`, or `_`).
    pub name: String,
    /// Primary terminal background color.
    pub bg: Rgb8,
    /// Primary terminal foreground color.
    pub fg: Rgb8,
    /// Cursor fill color.
    pub cursor: Rgb8,
    /// Selection background color.
    pub selection_bg: Rgb8,
    /// Selection foreground color.
    pub selection_fg: Rgb8,
    /// Primary UI accent color (mapped to Zellij `orange` highlight).
    pub accent: Rgb8,
    /// Active pane border color.
    pub border_active: Rgb8,
    /// Inactive pane border color.
    pub border_inactive: Rgb8,
    /// Standard 16-color ANSI table (`color0`..`color15`).
    pub ansi: [Rgb8; 16],
}

impl OurioThemePalette {
    /// Returns the default `moinstech-dark` palette matching OuroTheme's public design tokens.
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_theme_sync::palette::{OurioThemePalette, Rgb8};
    ///
    /// let p = OurioThemePalette::moinstech_dark();
    /// assert_eq!(p.name, "moinstech-dark");
    /// assert_eq!(p.bg, Rgb8::new(0x17, 0x19, 0x18));
    /// ```
    #[must_use]
    pub fn moinstech_dark() -> Self {
        let ink = Rgb8::new(0x17, 0x19, 0x18);
        let canvas = Rgb8::new(0xFA, 0xF9, 0xF6);
        let divider = Rgb8::new(0xD9, 0xDA, 0xD4);
        let accent = Rgb8::new(0xFF, 0xDD, 0x00);
        let raised = Rgb8::new(0x33, 0x31, 0x2D);

        Self {
            name: "moinstech-dark".to_owned(),
            bg: ink,
            fg: canvas,
            cursor: accent,
            selection_bg: raised,
            selection_fg: canvas,
            accent,
            border_active: accent,
            border_inactive: divider,
            ansi: [
                ink,                         // 0: black
                Rgb8::new(0xE7, 0x82, 0x84), // 1: red
                Rgb8::new(0x8F, 0xD6, 0x94), // 2: green
                Rgb8::new(0xFF, 0xD4, 0x79), // 3: yellow
                Rgb8::new(0x8C, 0xB4, 0xE8), // 4: blue
                Rgb8::new(0xC8, 0xA4, 0xD4), // 5: magenta
                Rgb8::new(0x80, 0xCB, 0xC4), // 6: cyan
                divider,                     // 7: white
                divider,                     // 8: bright black
                Rgb8::new(0xFF, 0x6B, 0x63), // 9: bright red
                Rgb8::new(0xA9, 0xE5, 0xAD), // 10: bright green
                Rgb8::new(0xFF, 0xE0, 0x9E), // 11: bright yellow
                Rgb8::new(0xA8, 0xCC, 0xF0), // 12: bright blue
                Rgb8::new(0xDF, 0xC2, 0xE8), // 13: bright magenta
                Rgb8::new(0x9E, 0xD9, 0xD1), // 14: bright cyan
                canvas,                      // 15: bright white
            ],
        }
    }

    /// Validates that the theme name is non-empty, at most 128 bytes, begins with `[A-Za-z_]`,
    /// contains only `[A-Za-z0-9_-]`, and is not a KDL keyword (`true`, `false`, `null`, `inf`,
    /// `nan`).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::OurioThemePalette;
    ///
    /// assert!(OurioThemePalette::moinstech_dark().validate().is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::InvalidThemeName`] if the name violates identifier, length
    /// (128-byte cap), or KDL keyword rules.
    pub fn validate(&self) -> Result<(), ThemeSyncError> {
        validate_theme_name(&self.name)
    }

    /// Computes a deterministic 64-bit FNV-1a fingerprint over the theme name and all RGB channels.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::palette::OurioThemePalette;
    ///
    /// let p = OurioThemePalette::moinstech_dark();
    /// assert_eq!(p.fingerprint(), p.fingerprint());
    /// ```
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0100_0000_01b3;

        let mut hash = OFFSET_BASIS;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(PRIME);
            }
        };

        feed(self.name.as_bytes());
        feed(&[0xff]);
        for c in [
            self.bg,
            self.fg,
            self.cursor,
            self.selection_bg,
            self.selection_fg,
            self.accent,
            self.border_active,
            self.border_inactive,
        ] {
            feed(&[c.r, c.g, c.b]);
        }
        for c in self.ansi {
            feed(&[c.r, c.g, c.b]);
        }
        hash
    }
}

/// Validates a theme identifier for safe KDL emission and filename construction.
///
/// Identifiers must be 1..=128 bytes, begin with `[A-Za-z_]`, contain only `[A-Za-z0-9_-]`,
/// and must not be a KDL keyword (`true`, `false`, `null`, `inf`, `nan`).
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::palette::validate_theme_name;
///
/// assert!(validate_theme_name("moinstech-dark").is_ok());
/// assert!(validate_theme_name("0invalid").is_err());
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidThemeName`] if `name` is empty, longer than 128 bytes,
/// does not start with `[A-Za-z_]`, contains any character outside `[A-Za-z0-9_-]`, or is a
/// reserved KDL keyword.
pub fn validate_theme_name(name: &str) -> Result<(), ThemeSyncError> {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return Err(ThemeSyncError::InvalidThemeName {
            name: name.to_owned(),
        });
    };

    if bytes.len() > 128
        || !(first.is_ascii_alphabetic() || first == b'_')
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
        || matches!(name, "true" | "false" | "null" | "inf" | "nan")
    {
        return Err(ThemeSyncError::InvalidThemeName {
            name: name.to_owned(),
        });
    }
    Ok(())
}
