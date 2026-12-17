//! Validated PNG and SVG logo asset handling with strict PDF/A-3b sandboxing.
//!
//! Raw PDF logos are unconditionally rejected with [`RenderError::UnsupportedAssetFormat`],
//! and untrusted SVG logos are scanned with `quick-xml` to reject `<!DOCTYPE`, `<!ENTITY`,
//! `<script>`, and external/embedded URI references (`http:`, `https:`, `file:`, `data:`).

use std::borrow::Cow;
use std::fmt;

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::RenderError;

/// Maximum permitted logo asset size in bytes (2 MiB).
pub const MAX_LOGO_BYTES: usize = 2 * 1024 * 1024;

/// Maximum permitted logo width or height in pixels / SVG user units.
pub const MAX_LOGO_DIMENSION: u32 = 4096;

/// PNG 8-byte file signature.
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Permitted raster/vector logo formats for PDF/A-3b and SVG invoice rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum LogoFormat {
    /// Portable Network Graphics (`.png`).
    #[serde(rename = "png")]
    Png,
    /// Scalable Vector Graphics (`.svg`, strictly sandboxed subset).
    #[serde(rename = "svg")]
    Svg,
}

impl LogoFormat {
    /// Returns the canonical lowercase file extension (`"png"` or `"svg"`).
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
        }
    }

    /// Returns the virtual in-memory path exposed inside [`crate::world::VirtualWorld`].
    #[must_use]
    pub(crate) const fn virtual_path(self) -> &'static str {
        match self {
            Self::Png => "/assets/logo.png",
            Self::Svg => "/assets/logo.svg",
        }
    }
}

impl fmt::Display for LogoFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

/// Validated in-memory company logo asset (`PNG` or sandboxed `SVG`).
///
/// Serializes to/from JSON with a standard RFC 4648 base64 `data_base64` string so callers
/// can supply logos directly inside JSON [`crate::LayoutConfig`] files, while Rust callers
/// can construct assets directly from raw bytes via [`Self::from_bytes`] or [`Self::new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogoAsset {
    /// Declared image format (`png` or `svg`).
    pub format: LogoFormat,
    /// Raw image payload bytes (serialized as RFC 4648 base64 string under `"data_base64"`).
    #[serde(rename = "data_base64", with = "base64_serde")]
    #[schemars(schema_with = "base64_json_schema")]
    pub bytes: Vec<u8>,
}

impl LogoAsset {
    /// Constructs a validated [`LogoAsset`] by auto-detecting the payload format from raw bytes.
    ///
    /// Raw PDF payloads (`%PDF-...`) and any non-PNG/SVG format are explicitly rejected with
    /// [`RenderError::UnsupportedAssetFormat`].
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, RenderError> {
        check_size_bounds(&bytes)?;
        let format = sniff_supported_format(&bytes)?;
        let asset = Self { format, bytes };
        asset.validate()?;
        Ok(asset)
    }

    /// Constructs a validated [`LogoAsset`] with an explicit [`LogoFormat`].
    ///
    /// Raw PDF payloads (`%PDF-...`) are always rejected with
    /// [`RenderError::UnsupportedAssetFormat`] even when another [`LogoFormat`] is declared.
    pub fn new(format: LogoFormat, bytes: Vec<u8>) -> Result<Self, RenderError> {
        let asset = Self { format, bytes };
        asset.validate()?;
        Ok(asset)
    }

    /// Validates byte size, magic header, dimensions, and SVG sandbox safety.
    ///
    /// Called automatically before every render pass so deserialized or mutated structs
    /// cannot bypass PDF/A-3b asset safety invariants.
    pub fn validate(&self) -> Result<(), RenderError> {
        check_size_bounds(&self.bytes)?;

        if looks_like_pdf(&self.bytes) {
            return Err(RenderError::UnsupportedAssetFormat {
                detected: "application/pdf".to_owned(),
            });
        }

        if let Some(other) = detect_disallowed_raster_format(&self.bytes) {
            return Err(RenderError::UnsupportedAssetFormat {
                detected: other.to_owned(),
            });
        }

        match self.format {
            LogoFormat::Png => validate_png(&self.bytes),
            LogoFormat::Svg => validate_svg(&self.bytes),
        }
    }
}

fn check_size_bounds(bytes: &[u8]) -> Result<(), RenderError> {
    if bytes.is_empty() {
        return Err(RenderError::InvalidAsset {
            reason: "logo payload must not be empty".to_owned(),
        });
    }
    if bytes.len() > MAX_LOGO_BYTES {
        return Err(RenderError::AssetTooLarge {
            size_bytes: bytes.len(),
            max_bytes: MAX_LOGO_BYTES,
        });
    }
    Ok(())
}

fn trim_leading_ascii_ws(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    while let Some(&b) = bytes.get(start) {
        if b.is_ascii_whitespace() {
            start += 1;
        } else {
            break;
        }
    }
    bytes.get(start..).unwrap_or(&[])
}

fn looks_like_pdf(bytes: &[u8]) -> bool {
    let trimmed = trim_leading_ascii_ws(bytes);
    trimmed.starts_with(b"%PDF-")
}

fn detect_disallowed_raster_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some("image/tiff");
    }
    None
}

fn sniff_supported_format(bytes: &[u8]) -> Result<LogoFormat, RenderError> {
    if looks_like_pdf(bytes) {
        return Err(RenderError::UnsupportedAssetFormat {
            detected: "application/pdf".to_owned(),
        });
    }
    if bytes.starts_with(PNG_SIGNATURE) {
        return Ok(LogoFormat::Png);
    }
    if let Some(other) = detect_disallowed_raster_format(bytes) {
        return Err(RenderError::UnsupportedAssetFormat {
            detected: other.to_owned(),
        });
    }

    let trimmed = trim_leading_ascii_ws(bytes);
    // Strip optional UTF-8 BOM before sniffing XML/SVG prolog.
    let no_bom = trimmed.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(trimmed);
    let trimmed_no_bom = trim_leading_ascii_ws(no_bom);
    if trimmed_no_bom.starts_with(b"<") {
        return Ok(LogoFormat::Svg);
    }

    Err(RenderError::UnsupportedAssetFormat {
        detected: "application/octet-stream".to_owned(),
    })
}

fn validate_png(bytes: &[u8]) -> Result<(), RenderError> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(RenderError::UnsupportedAssetFormat {
            detected: "non-png".to_owned(),
        });
    }

    // Minimal PNG header + IHDR chunk: 8 (sig) + 4 (len) + 4 ("IHDR") + 13 (IHDR data) + 4 (CRC) = 33 bytes
    if bytes.len() < 33 {
        return Err(RenderError::InvalidAsset {
            reason: "PNG payload is truncated before IHDR chunk".to_owned(),
        });
    }

    let chunk_len_bytes: [u8; 4] = bytes
        .get(8..12)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RenderError::InvalidAsset {
            reason: "missing PNG IHDR chunk length".to_owned(),
        })?;
    let chunk_len = u32::from_be_bytes(chunk_len_bytes);
    if chunk_len < 13 || bytes.get(12..16) != Some(b"IHDR") {
        return Err(RenderError::InvalidAsset {
            reason: "PNG first chunk must be a valid 13-byte IHDR header".to_owned(),
        });
    }

    let width_bytes: [u8; 4] = bytes
        .get(16..20)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RenderError::InvalidAsset {
            reason: "missing PNG width in IHDR".to_owned(),
        })?;
    let height_bytes: [u8; 4] = bytes
        .get(20..24)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RenderError::InvalidAsset {
            reason: "missing PNG height in IHDR".to_owned(),
        })?;

    let width = u32::from_be_bytes(width_bytes);
    let height = u32::from_be_bytes(height_bytes);

    if width == 0 || height == 0 {
        return Err(RenderError::InvalidAsset {
            reason: "PNG dimensions must be strictly greater than zero".to_owned(),
        });
    }
    if width > MAX_LOGO_DIMENSION || height > MAX_LOGO_DIMENSION {
        return Err(RenderError::AssetDimensionsExceeded {
            width,
            height,
            max_dimension: MAX_LOGO_DIMENSION,
        });
    }

    Ok(())
}

fn validate_svg(bytes: &[u8]) -> Result<(), RenderError> {
    let text = std::str::from_utf8(bytes).map_err(|_| RenderError::InvalidAsset {
        reason: "SVG payload must be valid UTF-8".to_owned(),
    })?;

    // Defense-in-depth text-level check for DOCTYPE / ENTITY before XML event walking.
    let upper = text.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(RenderError::InvalidAsset {
            reason: "SVG payload must not contain <!DOCTYPE or <!ENTITY declarations".to_owned(),
        });
    }

    let mut reader = Reader::from_str(text);
    reader.config_mut().check_end_names = true;

    let mut seen_root = false;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => {
                return Err(RenderError::InvalidAsset {
                    reason: "SVG payload must not contain <!DOCTYPE declarations".to_owned(),
                });
            }
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name_bytes = e.name();
                let local_bytes = local_name_bytes(name_bytes.as_ref());
                let local =
                    std::str::from_utf8(local_bytes).map_err(|_| RenderError::InvalidAsset {
                        reason: "SVG element name is not valid UTF-8".to_owned(),
                    })?;

                if !seen_root {
                    if !local.eq_ignore_ascii_case("svg") {
                        return Err(RenderError::InvalidAsset {
                            reason: format!("SVG root element must be <svg>, found <{local}>"),
                        });
                    }
                    seen_root = true;
                    validate_svg_root_dimensions(e)?;
                }

                if local.eq_ignore_ascii_case("script")
                    || local.eq_ignore_ascii_case("foreignobject")
                {
                    return Err(RenderError::InvalidAsset {
                        reason: format!("disallowed <{local}> element inside SVG logo"),
                    });
                }

                for attr_res in e.attributes() {
                    let attr = attr_res.map_err(|err| RenderError::InvalidAsset {
                        reason: format!("malformed SVG attribute: {err}"),
                    })?;
                    let attr_key = std::str::from_utf8(attr.key.as_ref()).map_err(|_| {
                        RenderError::InvalidAsset {
                            reason: "SVG attribute name is not valid UTF-8".to_owned(),
                        }
                    })?;
                    let attr_local = attr_key.rsplit(':').next().unwrap_or(attr_key);

                    if attr_local.len() >= 2 && attr_local[..2].eq_ignore_ascii_case("on") {
                        return Err(RenderError::InvalidAsset {
                            reason: format!(
                                "event handler attribute `{attr_key}` is prohibited in SVG logos"
                            ),
                        });
                    }

                    if attr_local.eq_ignore_ascii_case("href") {
                        let val =
                            attr.normalized_value(XmlVersion::Explicit1_0)
                                .map_err(|err| RenderError::InvalidAsset {
                                    reason: format!("invalid SVG href attribute: {err}"),
                                })?;
                        validate_svg_href(&val)?;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(RenderError::InvalidAsset {
                    reason: format!("malformed SVG XML: {err}"),
                });
            }
        }
    }

    if !seen_root {
        return Err(RenderError::InvalidAsset {
            reason: "SVG payload contains no <svg> root element".to_owned(),
        });
    }

    Ok(())
}

fn local_name_bytes(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b':') {
        Some(idx) => name.get(idx + 1..).unwrap_or(name),
        None => name,
    }
}

fn validate_svg_href(raw: &str) -> Result<(), RenderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    // Internal fragment references (e.g., `#grad1`) are safe inside the same SVG.
    if trimmed.starts_with('#') {
        return Ok(());
    }

    let lower = trimmed.to_ascii_lowercase();
    for forbidden in [
        "http:",
        "https:",
        "file:",
        "data:",
        "javascript:",
        "ftp:",
        "//",
    ] {
        if lower.starts_with(forbidden) {
            return Err(RenderError::InvalidAsset {
                reason: format!(
                    "external or embedded URI `{trimmed}` in SVG href/xlink:href is prohibited"
                ),
            });
        }
    }

    Err(RenderError::InvalidAsset {
        reason: format!("non-fragment SVG href/xlink:href `{trimmed}` is prohibited"),
    })
}

fn validate_svg_root_dimensions(
    elem: &quick_xml::events::BytesStart<'_>,
) -> Result<(), RenderError> {
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;

    for attr_res in elem.attributes() {
        let attr = attr_res.map_err(|err| RenderError::InvalidAsset {
            reason: format!("malformed SVG attribute: {err}"),
        })?;
        let key =
            std::str::from_utf8(attr.key.as_ref()).map_err(|_| RenderError::InvalidAsset {
                reason: "SVG attribute name is not valid UTF-8".to_owned(),
            })?;
        let val = attr
            .normalized_value(XmlVersion::Explicit1_0)
            .map_err(|err| RenderError::InvalidAsset {
                reason: format!("invalid SVG dimension attribute: {err}"),
            })?;

        if key == "width" {
            width = parse_svg_positive_length(&val)?;
        } else if key == "height" {
            height = parse_svg_positive_length(&val)?;
        } else if key == "viewBox" {
            let parts: Vec<&str> = val
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .collect();
            if parts.len() == 4
                && let (Some(vb_w), Some(vb_h)) = (
                    parts.get(2).and_then(|s| parse_decimal_ceil_u32(s)),
                    parts.get(3).and_then(|s| parse_decimal_ceil_u32(s)),
                )
            {
                if vb_w == 0 || vb_h == 0 {
                    return Err(RenderError::InvalidAsset {
                        reason: "SVG viewBox dimensions must be strictly positive".to_owned(),
                    });
                }
                if vb_w > MAX_LOGO_DIMENSION || vb_h > MAX_LOGO_DIMENSION {
                    return Err(RenderError::AssetDimensionsExceeded {
                        width: vb_w,
                        height: vb_h,
                        max_dimension: MAX_LOGO_DIMENSION,
                    });
                }
            }
        }
    }

    if let (Some(w), Some(h)) = (width, height)
        && (w > MAX_LOGO_DIMENSION || h > MAX_LOGO_DIMENSION)
    {
        return Err(RenderError::AssetDimensionsExceeded {
            width: w,
            height: h,
            max_dimension: MAX_LOGO_DIMENSION,
        });
    } else if let Some(w) = width
        && w > MAX_LOGO_DIMENSION
    {
        return Err(RenderError::AssetDimensionsExceeded {
            width: w,
            height: height.unwrap_or(0),
            max_dimension: MAX_LOGO_DIMENSION,
        });
    } else if let Some(h) = height
        && h > MAX_LOGO_DIMENSION
    {
        return Err(RenderError::AssetDimensionsExceeded {
            width: width.unwrap_or(0),
            height: h,
            max_dimension: MAX_LOGO_DIMENSION,
        });
    }

    Ok(())
}

/// Parses an SVG numeric length (ignoring percentage values) into a ceiling `u32` without floats.
fn parse_svg_positive_length(raw: &str) -> Result<Option<u32>, RenderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.ends_with('%') {
        return Ok(None);
    }

    let numeric = trimmed
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .trim();
    if numeric.is_empty() {
        return Ok(None);
    }

    let Some(val) = parse_decimal_ceil_u32(numeric) else {
        return Err(RenderError::InvalidAsset {
            reason: format!("invalid SVG length `{raw}`"),
        });
    };
    if val == 0 {
        return Err(RenderError::InvalidAsset {
            reason: "SVG width/height must be strictly positive".to_owned(),
        });
    }
    Ok(Some(val))
}

fn parse_decimal_ceil_u32(raw: &str) -> Option<u32> {
    if raw.starts_with('-') {
        return None;
    }
    let unsigned = raw.strip_prefix('+').unwrap_or(raw);
    let mut parts = unsigned.split('.');
    let int_str = parts.next()?;
    let frac_str = parts.next();
    if parts.next().is_some() {
        return None;
    }
    if int_str.is_empty() || !int_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut int_val = int_str.parse::<u32>().ok()?;
    if let Some(frac) = frac_str {
        if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if frac.bytes().any(|b| b != b'0') {
            int_val = int_val.saturating_add(1);
        }
    }
    Some(int_val)
}

fn base64_json_schema(_generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "string",
        "contentEncoding": "base64",
        "description": "RFC 4648 base64-encoded PNG or sandboxed SVG logo payload (max 2 MiB decoded)."
    })
}

/// Zero-dependency RFC 4648 standard base64 codec for JSON serialization of [`LogoAsset::bytes`].
mod base64_serde {
    use super::*;

    const ENCODE_TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub(super) fn encode(input: &[u8]) -> String {
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        let (chunks, rem) = input.as_chunks::<3>();
        for &[b0, b1, b2] in chunks {
            let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
            push_char(&mut out, (n >> 18) & 0x3F);
            push_char(&mut out, (n >> 12) & 0x3F);
            push_char(&mut out, (n >> 6) & 0x3F);
            push_char(&mut out, n & 0x3F);
        }
        match rem {
            [b0] => {
                let n = u32::from(*b0) << 16;
                push_char(&mut out, (n >> 18) & 0x3F);
                push_char(&mut out, (n >> 12) & 0x3F);
                out.push('=');
                out.push('=');
            }
            [b0, b1] => {
                let n = (u32::from(*b0) << 16) | (u32::from(*b1) << 8);
                push_char(&mut out, (n >> 18) & 0x3F);
                push_char(&mut out, (n >> 12) & 0x3F);
                push_char(&mut out, (n >> 6) & 0x3F);
                out.push('=');
            }
            _ => {}
        }
        out
    }

    fn push_char(out: &mut String, idx: u32) {
        if let Some(&b) = ENCODE_TABLE.get(idx as usize) {
            out.push(char::from(b));
        }
    }

    fn decode_val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    pub(super) fn decode(input: &str) -> Result<Vec<u8>, Cow<'static, str>> {
        let compact: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        if compact.is_empty() {
            return Ok(Vec::new());
        }
        if !compact.len().is_multiple_of(4) {
            return Err(Cow::Borrowed("base64 input length must be a multiple of 4"));
        }

        let mut out = Vec::with_capacity((compact.len() / 4) * 3);
        let (chunks, _) = compact.as_chunks::<4>();
        let total_chunks = chunks.len();
        for (chunk_idx, &[c0, c1, c2, c3]) in chunks.iter().enumerate() {
            let is_last = chunk_idx + 1 == total_chunks;

            let v0 = decode_val(c0).ok_or(Cow::Borrowed("invalid base64 character"))?;
            let v1 = decode_val(c1).ok_or(Cow::Borrowed("invalid base64 character"))?;

            if c2 == b'=' && c3 == b'=' {
                if !is_last {
                    return Err(Cow::Borrowed("unexpected base64 padding before end"));
                }
                if (v1 & 0x0F) != 0 {
                    return Err(Cow::Borrowed("non-zero trailing bits in base64 padding"));
                }
                out.push((v0 << 2) | (v1 >> 4));
            } else if c3 == b'=' {
                if !is_last {
                    return Err(Cow::Borrowed("unexpected base64 padding before end"));
                }
                let v2 = decode_val(c2).ok_or(Cow::Borrowed("invalid base64 character"))?;
                if (v2 & 0x03) != 0 {
                    return Err(Cow::Borrowed("non-zero trailing bits in base64 padding"));
                }
                out.push((v0 << 2) | (v1 >> 4));
                out.push((v1 << 4) | (v2 >> 2));
            } else {
                let v2 = decode_val(c2).ok_or(Cow::Borrowed("invalid base64 character"))?;
                let v3 = decode_val(c3).ok_or(Cow::Borrowed("invalid base64 character"))?;
                out.push((v0 << 2) | (v1 >> 4));
                out.push((v1 << 4) | (v2 >> 2));
                out.push((v2 << 6) | v3);
            }
        }
        Ok(out)
    }

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        struct Base64Visitor;

        impl Visitor<'_> for Base64Visitor {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an RFC 4648 base64-encoded string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                decode(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(Base64Visitor)
    }
}
