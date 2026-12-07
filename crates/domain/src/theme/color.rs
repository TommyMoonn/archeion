use std::fmt;

/// An sRGB color with straight (non-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const BLACK: Self = Self::opaque(0x000000);
    pub const WHITE: Self = Self::opaque(0xFFFFFF);

    pub const fn opaque(rgb: u32) -> Self {
        Self {
            red: (rgb >> 16) as u8,
            green: (rgb >> 8) as u8,
            blue: rgb as u8,
            alpha: 0xFF,
        }
    }

    /// Parses `#RRGGBB` or `#RRGGBBAA`, case-insensitively.
    pub fn parse_hex(value: &str) -> Option<Self> {
        let digits = value.strip_prefix('#')?;
        if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |index: usize| u8::from_str_radix(&digits[index..index + 2], 16).ok();
        Some(Self {
            red: channel(0)?,
            green: channel(2)?,
            blue: channel(4)?,
            alpha: if digits.len() == 8 { channel(6)? } else { 0xFF },
        })
    }

    pub fn is_opaque(self) -> bool {
        self.alpha == 0xFF
    }

    /// This color with its alpha multiplied by `opacity` (clamped to 0–1).
    pub fn with_opacity(self, opacity: f32) -> Self {
        Self {
            alpha: unit_to_channel(f32::from(self.alpha) / 255.0 * opacity.clamp(0.0, 1.0)),
            ..self
        }
    }

    /// Linear interpolation of the sRGB channels and alpha towards `other`.
    pub fn mix(self, other: Self, weight: f32) -> Self {
        let weight = weight.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| {
            unit_to_channel((f32::from(from) * (1.0 - weight) + f32::from(to) * weight) / 255.0)
        };
        Self {
            red: channel(self.red, other.red),
            green: channel(self.green, other.green),
            blue: channel(self.blue, other.blue),
            alpha: channel(self.alpha, other.alpha),
        }
    }

    /// This color painted over `backdrop`, which is made opaque first by
    /// painting it over black.
    pub fn over(self, backdrop: Self) -> Self {
        let backdrop = if backdrop.is_opaque() {
            backdrop
        } else {
            backdrop.over(Self::BLACK)
        };
        let alpha = f32::from(self.alpha) / 255.0;
        let channel = |top: u8, bottom: u8| {
            unit_to_channel((f32::from(top) * alpha + f32::from(bottom) * (1.0 - alpha)) / 255.0)
        };
        Self {
            red: channel(self.red, backdrop.red),
            green: channel(self.green, backdrop.green),
            blue: channel(self.blue, backdrop.blue),
            alpha: 0xFF,
        }
    }

    /// WCAG 2.2 relative luminance of the opaque color.
    pub fn relative_luminance(self) -> f64 {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
    }

    /// WCAG 2.2 contrast ratio between two opaque colors.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let (first, second) = (self.relative_luminance(), other.relative_luminance());
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "#{:02X}{:02X}{:02X}",
            self.red, self.green, self.blue
        )?;
        if !self.is_opaque() {
            write!(formatter, "{:02X}", self.alpha)?;
        }
        Ok(())
    }
}

fn unit_to_channel(value: f32) -> u8 {
    // The clamp keeps the rounded value inside 0..=255.
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}
