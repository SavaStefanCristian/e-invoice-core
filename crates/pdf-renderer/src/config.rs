//! Validated JSON [`LayoutConfig`] and execution limits for sandboxed invoice rendering.
//!
//! Callers never supply raw Typst markup in v1. Every visual option in [`LayoutConfig`] is
//! strongly typed, validated before compilation, and exported to JSON Schema via `schemars`.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema, schema_for};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::RenderError;
use crate::logo::LogoAsset;

/// Default Typst compilation timeout (2,000 ms per `SPEC.md` §7).
pub const DEFAULT_COMPILE_TIMEOUT_MS: u64 = 2_000;

/// Default maximum rendered page count (50 pages per `SPEC.md` §7).
pub const DEFAULT_MAX_PAGES: usize = 50;

/// Maximum permitted number of custom footer lines (`SPEC.md` §7).
pub const MAX_FOOTER_LINES: usize = 4;

/// Maximum permitted Unicode scalar character length per custom footer line (`SPEC.md` §7).
pub const MAX_FOOTER_LINE_CHARS: usize = 160;

/// Built-in invoice layout template identifier (`SPEC.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum TemplateId {
    /// Traditional structured European B2B invoice layout (`classic-eu`).
    #[default]
    #[serde(rename = "classic-eu")]
    ClassicEu,
    /// Clean contemporary layout with accent bar and tinted summary card (`modern-minimal`).
    #[serde(rename = "modern-minimal")]
    ModernMinimal,
    /// Dense high-information-density B2B layout for multi-line invoices (`compact-b2b`).
    #[serde(rename = "compact-b2b")]
    CompactB2b,
}

impl TemplateId {
    /// Returns all supported built-in templates in deterministic order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::ClassicEu, Self::ModernMinimal, Self::CompactB2b]
    }

    /// Returns the canonical kebab-case identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClassicEu => "classic-eu",
            Self::ModernMinimal => "modern-minimal",
            Self::CompactB2b => "compact-b2b",
        }
    }
}

impl fmt::Display for TemplateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Supported EU invoice presentation locale (`SPEC.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum Locale {
    /// English (`en`).
    #[default]
    #[serde(rename = "en")]
    En,
    /// German (`de`).
    #[serde(rename = "de")]
    De,
    /// French (`fr`).
    #[serde(rename = "fr")]
    Fr,
    /// Dutch (`nl`).
    #[serde(rename = "nl")]
    Nl,
    /// Romanian (`ro`).
    #[serde(rename = "ro")]
    Ro,
    /// Spanish (`es`).
    #[serde(rename = "es")]
    Es,
}

impl Locale {
    /// Returns all supported locales in deterministic order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::En, Self::De, Self::Fr, Self::Nl, Self::Ro, Self::Es]
    }

    /// Returns the canonical ISO 639-1 two-letter language code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Nl => "nl",
            Self::Ro => "ro",
            Self::Es => "es",
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Bundled permissive-licensed font family selector (`SPEC.md` §7).
///
/// Every variant maps exclusively to static Regular + Bold TrueType faces bundled inside
/// `crates/pdf-renderer/assets/fonts/` with full Latin Extended and currency glyph coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum FontFamily {
    /// Inter (SIL OFL 1.1).
    #[default]
    #[serde(rename = "Inter")]
    Inter,
    /// IBM Plex Sans — full Latin Extended build (SIL OFL 1.1).
    #[serde(rename = "IBMPlexSans")]
    IBMPlexSans,
    /// Liberation Sans (SIL OFL 1.1).
    #[serde(rename = "LiberationSans")]
    LiberationSans,
}

impl FontFamily {
    /// Returns all bundled font families in deterministic order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::Inter, Self::IBMPlexSans, Self::LiberationSans]
    }

    /// Returns the exact Typst font family name embedded in the bundled TrueType metadata.
    #[must_use]
    pub const fn typst_family_name(self) -> &'static str {
        match self {
            Self::Inter => "Inter",
            Self::IBMPlexSans => "IBM Plex Sans",
            Self::LiberationSans => "Liberation Sans",
        }
    }
}

impl fmt::Display for FontFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.typst_family_name())
    }
}

/// Validated `#RRGGBB` sRGB hexadecimal color string (`SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HexColor(String);

impl HexColor {
    /// Parses and validates an exact `#RRGGBB` hexadecimal color string (normalized to uppercase).
    pub fn new(raw: impl AsRef<str>) -> Result<Self, RenderError> {
        let s = raw.as_ref();
        let bytes = s.as_bytes();
        if bytes.len() != 7
            || bytes.first() != Some(&b'#')
            || !bytes
                .get(1..)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(RenderError::InvalidLayoutConfig {
                field: "color",
                reason: format!("expected `#RRGGBB` 6-digit hex color, got `{s}`"),
            });
        }
        Ok(Self(s.to_ascii_uppercase()))
    }

    /// Returns the validated `#RRGGBB` string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HexColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for HexColor {
    type Err = RenderError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl Serialize for HexColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HexColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HexColorVisitor;

        impl Visitor<'_> for HexColorVisitor {
            type Value = HexColor;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a validated `#RRGGBB` hexadecimal color string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                HexColor::new(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(HexColorVisitor)
    }
}

impl JsonSchema for HexColor {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("HexColor")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^#[0-9A-Fa-f]{6}$",
            "description": "Validated sRGB hexadecimal color in `#RRGGBB` format."
        })
    }
}

/// Supported paper page size (`SPEC.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum PageSize {
    /// ISO 216 A4 (`210mm x 297mm`, default).
    #[default]
    #[serde(rename = "A4")]
    A4,
    /// US Letter (`8.5in x 11in`).
    #[serde(rename = "Letter")]
    Letter,
}

impl PageSize {
    /// Returns the Typst paper name string passed to `#set page(paper: ...)`.
    #[must_use]
    pub const fn typst_paper_name(self) -> &'static str {
        match self {
            Self::A4 => "a4",
            Self::Letter => "us-letter",
        }
    }
}

/// Optional line-item table column visibility toggles (`SPEC.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowColumns {
    /// Display the seller item identifier / SKU (`BT-155`).
    #[serde(default = "default_true")]
    pub sku: bool,
    /// Display the UNECE unit of measure code (`BT-130`).
    #[serde(default = "default_true")]
    pub unit: bool,
    /// Display the line VAT category and rate (`BT-151`, `BT-152`).
    #[serde(default = "default_true")]
    pub vat_rate: bool,
    /// Display line-level allowance/charge adjustments (`BG-27`, `BG-28`).
    #[serde(default = "default_true")]
    pub discount: bool,
}

impl Default for ShowColumns {
    fn default() -> Self {
        Self {
            sku: true,
            unit: true,
            vat_rate: true,
            discount: true,
        }
    }
}

const fn default_true() -> bool {
    true
}

fn default_primary_color() -> HexColor {
    HexColor("#1E293B".to_owned())
}

fn default_accent_color() -> HexColor {
    HexColor("#0F766E".to_owned())
}

/// Validated structured layout configuration compiled into strictly escaped Typst markup (`SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutConfig {
    /// Built-in invoice layout template.
    #[serde(default)]
    pub template_id: TemplateId,

    /// Presentation locale for labels, dates, and decimal formatting.
    #[serde(default)]
    pub locale: Locale,

    /// Primary structural color (`#RRGGBB`).
    #[serde(default = "default_primary_color")]
    pub primary_color: HexColor,

    /// Secondary accent color (`#RRGGBB`).
    #[serde(default = "default_accent_color")]
    pub accent_color: HexColor,

    /// Bundled font family used across the entire document.
    #[serde(default)]
    pub font_family: FontFamily,

    /// Optional validated PNG or sandboxed SVG logo asset.
    #[serde(default)]
    pub logo: Option<LogoAsset>,

    /// Target page size (`A4` default or `Letter`).
    #[serde(default)]
    pub page_size: PageSize,

    /// Visibility toggles for optional line-item table columns.
    #[serde(default)]
    pub show_columns: ShowColumns,

    /// Optional plain-text footer lines (max 4 lines, max 160 chars each, strictly Typst-escaped).
    #[serde(default)]
    pub footer_lines: Vec<String>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            template_id: TemplateId::default(),
            locale: Locale::default(),
            primary_color: default_primary_color(),
            accent_color: default_accent_color(),
            font_family: FontFamily::default(),
            logo: None,
            page_size: PageSize::default(),
            show_columns: ShowColumns::default(),
            footer_lines: Vec::new(),
        }
    }
}

impl LayoutConfig {
    /// Validates all fields of this [`LayoutConfig`], including footer bounds and logo safety.
    pub fn validate(&self) -> Result<(), RenderError> {
        let _ = HexColor::new(self.primary_color.as_str()).map_err(|_| {
            RenderError::InvalidLayoutConfig {
                field: "primary_color",
                reason: format!("expected `#RRGGBB`, got `{}`", self.primary_color.as_str()),
            }
        })?;
        let _ = HexColor::new(self.accent_color.as_str()).map_err(|_| {
            RenderError::InvalidLayoutConfig {
                field: "accent_color",
                reason: format!("expected `#RRGGBB`, got `{}`", self.accent_color.as_str()),
            }
        })?;

        if self.footer_lines.len() > MAX_FOOTER_LINES {
            return Err(RenderError::InvalidLayoutConfig {
                field: "footer_lines",
                reason: format!(
                    "expected at most {MAX_FOOTER_LINES} footer lines, got {}",
                    self.footer_lines.len()
                ),
            });
        }

        for (idx, line) in self.footer_lines.iter().enumerate() {
            let char_count = line.chars().count();
            if char_count > MAX_FOOTER_LINE_CHARS {
                return Err(RenderError::InvalidLayoutConfig {
                    field: "footer_lines",
                    reason: format!(
                        "footer_lines[{idx}] has {char_count} chars, exceeding maximum {MAX_FOOTER_LINE_CHARS}"
                    ),
                });
            }
        }

        if let Some(logo) = &self.logo {
            logo.validate()?;
        }

        Ok(())
    }
}

/// Hard execution safety limits enforced on every [`crate::TypstPdfRenderer`] invocation (`SPEC.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderLimits {
    /// Maximum wall-clock duration permitted for Typst compilation (default: 2,000 ms).
    pub compile_timeout: Duration,
    /// Maximum number of rendered pages permitted per invoice (default: 50).
    pub max_pages: usize,
}

impl Default for RenderLimits {
    fn default() -> Self {
        Self {
            compile_timeout: Duration::from_millis(DEFAULT_COMPILE_TIMEOUT_MS),
            max_pages: DEFAULT_MAX_PAGES,
        }
    }
}

impl RenderLimits {
    /// Validates that execution limits are non-zero and sensible.
    pub fn validate(&self) -> Result<(), RenderError> {
        if self.max_pages == 0 {
            return Err(RenderError::InvalidLayoutConfig {
                field: "max_pages",
                reason: "max_pages must be at least 1".to_owned(),
            });
        }
        Ok(())
    }
}

/// Exports the JSON Schema (`2020-12`) for [`LayoutConfig`].
#[must_use]
pub fn layout_config_json_schema() -> Schema {
    schema_for!(LayoutConfig)
}
