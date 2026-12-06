//! Native theme package schema (version 2).
//!
//! ```json
//! {
//!   "schemaVersion": 2,
//!   "id": "moon-ink",
//!   "name": "Moon Ink",
//!   "author": "Optional",
//!   "description": "Optional",
//!   "base": "dark",
//!   "app": { "accent": "#8FC1E3" },
//!   "publication": { "link": "#ADD0E9" }
//! }
//! ```
//!
//! Version policy: version 2 is the only native schema. The reference
//! version 1 format (separate Reader base) is accepted only by
//! [`import_manifest`], which translates it into this schema; installed
//! packages are native and read with [`parse_manifest`], which never accepts
//! version 1. A later incompatible change takes a
//! new version; an unknown version is rejected, never guessed.
//!
//! A package is color-only (CLR-015): unknown properties, unknown role keys and
//! anything other than `#RRGGBB` or `#RRGGBBAA` colors are rejected. `app` and
//! `publication` are optional, but the package must override at least one
//! role. The schema is never retrieved and nothing in a package is executed.

use std::{ffi::OsStr, fmt};

use serde_json::{Map, Value};

use super::{
    BuiltinTheme, Color, PublicationOverrides, PublicationRole, ResolvedTheme, Role, RoleOverrides,
    c,
};

pub const SCHEMA_VERSION: u64 = 2;
/// Packages are small color tables; anything larger is rejected unread.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;

const ROOT_KEYS: &[&str] = &[
    "schemaVersion",
    "id",
    "name",
    "author",
    "description",
    "base",
    "app",
    "publication",
];

/// A validated custom theme package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeManifest {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub base: BuiltinTheme,
    pub app: RoleOverrides,
    pub publication: PublicationOverrides,
}

impl ThemeManifest {
    pub fn resolve(&self) -> ResolvedTheme {
        ResolvedTheme::resolve(self.base, &self.app, &self.publication)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeDiagnosticCode {
    TooLarge,
    InvalidJson,
    InvalidType,
    InvalidValue,
    InvalidColor,
    MissingProperty,
    UnknownProperty,
    UnsupportedSchemaVersion,
    /// The package directory name differs from the manifest identity.
    IdMismatch,
    /// The identity belongs to a built-in theme.
    ReservedId,
    NoOverrides,
}

/// One validation failure, located by a JSON path such as `$.app.accent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeDiagnostic {
    pub code: ThemeDiagnosticCode,
    pub path: String,
}

impl fmt::Display for ThemeDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let problem = match self.code {
            ThemeDiagnosticCode::TooLarge => "the theme file is too large",
            ThemeDiagnosticCode::InvalidJson => "the theme file is not valid JSON",
            ThemeDiagnosticCode::InvalidType => "has the wrong type",
            ThemeDiagnosticCode::InvalidValue => "has an unsupported value",
            ThemeDiagnosticCode::InvalidColor => "must use #RRGGBB or #RRGGBBAA",
            ThemeDiagnosticCode::MissingProperty => "is required",
            ThemeDiagnosticCode::UnknownProperty => "is not a supported theme property",
            ThemeDiagnosticCode::UnsupportedSchemaVersion => "is not a supported schema version",
            ThemeDiagnosticCode::IdMismatch => "must match the theme folder name",
            ThemeDiagnosticCode::ReservedId => "belongs to a built-in theme",
            ThemeDiagnosticCode::NoOverrides => "must override at least one color",
        };
        write!(formatter, "{}: {problem}", self.path)
    }
}

/// Validates a native theme package. `expected_id` is the package directory
/// name when the manifest is read from an installed package.
pub fn parse_manifest(
    bytes: &[u8],
    expected_id: Option<&str>,
) -> Result<ThemeManifest, Vec<ThemeDiagnostic>> {
    native(&read_root(bytes)?, expected_id)
}

/// A package accepted for import, in the native schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeImport {
    pub manifest: ThemeManifest,
    /// The schema version of the imported file. An importer preserves the
    /// original file of a version 1 package beside its native translation.
    pub source_version: u64,
    /// Material appearance changes from translating a version 1 package.
    pub notices: Vec<ImportNotice>,
}

/// A material difference between a version 1 package's former appearance and
/// its native translation (COMPAT-008). Every version 1 color key has a native
/// role, so a valid version 1 package has no unmappable colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportNotice {
    /// The package had no Reader colors, so it never colored publications.
    /// Publication colors now follow its application colors and base.
    PublicationFollowsTheme,
    /// Reader controls used the package's Reader surface, line, muted or focus
    /// colors, which differ from its application colors. Native Reader
    /// controls use the application colors; publication colors are kept.
    ReaderControlsUseApplicationColors,
}

/// Validates a theme file for import: a native package, or a reference
/// version 1 package translated into one native theme (COMPAT-008).
pub fn import_manifest(
    bytes: &[u8],
    expected_id: Option<&str>,
) -> Result<ThemeImport, Vec<ThemeDiagnostic>> {
    let root = read_root(bytes)?;
    // The reference accepted any JSON number equal to 1, such as `1.0`.
    if root.get("schemaVersion").and_then(Value::as_f64) == Some(LEGACY_SCHEMA_VERSION as f64) {
        return legacy(&root, expected_id);
    }
    native(&root, expected_id).map(|manifest| ThemeImport {
        manifest,
        source_version: SCHEMA_VERSION,
        notices: Vec::new(),
    })
}

fn read_root(bytes: &[u8]) -> Result<Map<String, Value>, Vec<ThemeDiagnostic>> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(vec![diagnostic(ThemeDiagnosticCode::TooLarge, "$")]);
    }
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(root)) => Ok(root),
        Ok(_) => Err(vec![diagnostic(ThemeDiagnosticCode::InvalidType, "$")]),
        Err(_) => Err(vec![diagnostic(ThemeDiagnosticCode::InvalidJson, "$")]),
    }
}

fn native(
    root: &Map<String, Value>,
    expected_id: Option<&str>,
) -> Result<ThemeManifest, Vec<ThemeDiagnostic>> {
    let mut diagnostics = Vec::new();
    unknown_properties(root, ROOT_KEYS, "$", &mut diagnostics);

    match root.get("schemaVersion") {
        None => diagnostics.push(diagnostic(
            ThemeDiagnosticCode::MissingProperty,
            "$.schemaVersion",
        )),
        Some(Value::Number(number)) if number.as_u64() == Some(SCHEMA_VERSION) => {}
        Some(Value::Number(number)) if number.is_u64() => diagnostics.push(diagnostic(
            ThemeDiagnosticCode::UnsupportedSchemaVersion,
            "$.schemaVersion",
        )),
        Some(_) => diagnostics.push(diagnostic(
            ThemeDiagnosticCode::InvalidType,
            "$.schemaVersion",
        )),
    }

    let header = header(root, expected_id, &mut diagnostics);
    let mut app = RoleOverrides::default();
    if let Some(value) = root.get("app") {
        overrides(
            value,
            "$.app",
            &[],
            Role::from_key,
            |role, color| app.set(role, color),
            &mut diagnostics,
        );
    }
    let mut publication = PublicationOverrides::default();
    if let Some(value) = root.get("publication") {
        overrides(
            value,
            "$.publication",
            &[],
            PublicationRole::from_key,
            |role, color| publication.set(role, color),
            &mut diagnostics,
        );
    }
    if diagnostics.is_empty() && app.is_empty() && publication.is_empty() {
        diagnostics.push(diagnostic(ThemeDiagnosticCode::NoOverrides, "$"));
    }

    match header {
        Some(header) if diagnostics.is_empty() => Ok(header.manifest(app, publication)),
        _ => Err(diagnostics),
    }
}

/// The reference version 1 schema: application colors in `app` against an
/// application base, and optional Reader colors in `reader` against their own
/// Reader base, which may be `sepia`.
pub const LEGACY_SCHEMA_VERSION: u64 = 1;
const LEGACY_SCHEMA_URL: &str =
    "https://tommymoonn.github.io/archeion/schemas/archeion-theme-v1.schema.json";
const LEGACY_ROOT_KEYS: &[&str] = &[
    "$schema",
    "schemaVersion",
    "id",
    "name",
    "author",
    "description",
    "base",
    "app",
    "reader",
];

/// The reference Reader Sepia base, in `PublicationRole` order. It exists
/// only to translate version 1 packages and is not a native base.
const LEGACY_SEPIA: [Color; PublicationRole::COUNT] = [
    c(0xEEE5D2), // background
    c(0xE4D8C0), // surface
    c(0xD1C2A7), // line
    c(0x4B4033), // text
    c(0x2E271F), // strong
    c(0x6D5A47), // muted
    c(0x765F43), // focus
    c(0x8F3F47), // danger
    c(0x5A4024), // link
    c(0xE4D8C0), // codeBackground
    c(0xEDE0C8), // selection
];

/// Validates a version 1 package exactly as the reference did and translates
/// it. Shared colors carry over unchanged. The former Reader palette (its base
/// plus overrides) becomes explicit publication roles wherever native
/// resolution would otherwise give a different color, so publications keep
/// their former colors and no separate Reader base survives.
fn legacy(
    root: &Map<String, Value>,
    expected_id: Option<&str>,
) -> Result<ThemeImport, Vec<ThemeDiagnostic>> {
    let mut diagnostics = Vec::new();
    unknown_properties(root, LEGACY_ROOT_KEYS, "$", &mut diagnostics);
    match root.get("$schema") {
        None => {}
        Some(Value::String(url)) if url == LEGACY_SCHEMA_URL => {}
        Some(Value::String(_)) => {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidValue, "$.$schema"))
        }
        Some(_) => diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidType, "$.$schema")),
    }
    let header = header(root, expected_id, &mut diagnostics);

    let mut app = RoleOverrides::default();
    match root.get("app") {
        None => diagnostics.push(diagnostic(ThemeDiagnosticCode::MissingProperty, "$.app")),
        Some(value) => required_overrides(
            value,
            "$.app",
            &[],
            Role::from_key,
            |role, color| app.set(role, color),
            &mut diagnostics,
        ),
    }

    let mut reader = None;
    if let Some(value) = root.get("reader") {
        let base = value
            .as_object()
            .and_then(|object| match object.get("base") {
                None => {
                    diagnostics.push(diagnostic(
                        ThemeDiagnosticCode::MissingProperty,
                        "$.reader.base",
                    ));
                    None
                }
                Some(Value::String(key)) => {
                    let palette = legacy_reader_palette(key);
                    if palette.is_none() {
                        diagnostics.push(diagnostic(
                            ThemeDiagnosticCode::InvalidValue,
                            "$.reader.base",
                        ));
                    }
                    palette
                }
                Some(_) => {
                    diagnostics.push(diagnostic(
                        ThemeDiagnosticCode::InvalidType,
                        "$.reader.base",
                    ));
                    None
                }
            });
        let mut colors = PublicationOverrides::default();
        required_overrides(
            value,
            "$.reader",
            &["base"],
            PublicationRole::from_key,
            |role, color| colors.set(role, color),
            &mut diagnostics,
        );
        reader = base.map(|mut palette| {
            for &role in PublicationRole::ALL {
                if let Some(color) = colors.get(role) {
                    palette[usize::from(role)] = color;
                }
            }
            palette
        });
    }

    let header = match header {
        Some(header) if diagnostics.is_empty() => header,
        _ => return Err(diagnostics),
    };

    let mut publication = PublicationOverrides::default();
    let mut notices = Vec::new();
    match reader {
        None => notices.push(ImportNotice::PublicationFollowsTheme),
        Some(former) => {
            // Role order resolves `Surface` before `CodeBackground`, the only
            // publication role that inherits from another publication role,
            // so a role set here never changes an earlier role's resolution.
            for &role in PublicationRole::ALL {
                let color = former[usize::from(role)];
                let resolved = ResolvedTheme::resolve(header.base, &app, &publication);
                if resolved.publication(role) != color {
                    publication.set(role, color);
                }
            }
            let resolved = ResolvedTheme::resolve(header.base, &app, &publication);
            let controls = [
                (PublicationRole::Surface, Role::Surface),
                (PublicationRole::Line, Role::Line),
                (PublicationRole::Muted, Role::Muted),
                (PublicationRole::Focus, Role::Focus),
            ];
            if controls.iter().any(|&(reader_role, role)| {
                resolved.publication(reader_role) != resolved.role(role)
            }) {
                notices.push(ImportNotice::ReaderControlsUseApplicationColors);
            }
        }
    }

    Ok(ThemeImport {
        manifest: header.manifest(app, publication),
        source_version: LEGACY_SCHEMA_VERSION,
        notices,
    })
}

fn legacy_reader_palette(key: &str) -> Option<[Color; PublicationRole::COUNT]> {
    if key == "sepia" {
        return Some(LEGACY_SEPIA);
    }
    // The reference dark and light Reader bases are the built-ins' publication
    // palettes (CLR-005).
    let theme = ResolvedTheme::builtin(BuiltinTheme::from_key(key)?);
    Some(std::array::from_fn(|index| {
        theme.publication(PublicationRole::ALL[index])
    }))
}

struct Header {
    id: String,
    name: String,
    author: Option<String>,
    description: Option<String>,
    base: BuiltinTheme,
}

impl Header {
    fn manifest(self, app: RoleOverrides, publication: PublicationOverrides) -> ThemeManifest {
        ThemeManifest {
            id: self.id,
            name: self.name,
            author: self.author,
            description: self.description,
            base: self.base,
            app,
            publication,
        }
    }
}

/// The identity, display metadata and base shared by both schema versions.
fn header(
    root: &Map<String, Value>,
    expected_id: Option<&str>,
    diagnostics: &mut Vec<ThemeDiagnostic>,
) -> Option<Header> {
    let id = required_string(root, "id", diagnostics).and_then(|id| {
        let code = if !valid_theme_id(id) {
            ThemeDiagnosticCode::InvalidValue
        } else if BuiltinTheme::ALL.iter().any(|theme| theme.id() == id) {
            ThemeDiagnosticCode::ReservedId
        } else if expected_id.is_some_and(|expected| expected != id) {
            ThemeDiagnosticCode::IdMismatch
        } else {
            return Some(id.to_owned());
        };
        diagnostics.push(diagnostic(code, "$.id"));
        None
    });
    let name = required_string(root, "name", diagnostics)
        .and_then(|name| metadata(name, "name", 80, diagnostics));
    let author = optional_metadata(root, "author", 80, diagnostics);
    let description = optional_metadata(root, "description", 240, diagnostics);
    let base = required_string(root, "base", diagnostics).and_then(|base| {
        let theme = BuiltinTheme::from_key(base);
        if theme.is_none() {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidValue, "$.base"));
        }
        theme
    });
    Some(Header {
        id: id?,
        name: name?,
        author,
        description,
        base: base?,
    })
}

/// A custom theme identity: 3–64 lowercase ASCII letters, digits, `.`, `_`
/// or `-`, starting with a letter or digit, and usable as a Windows folder
/// name because it names the package directory.
pub fn valid_theme_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (3..=64).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
        && crate::operation_targets::validate_name(OsStr::new(id)).is_ok()
}

/// Reads the color overrides of the object at `path`, skipping the `skip`
/// keys. Returns the number of role keys present, or `None` when the value is
/// not an object.
fn overrides<R>(
    value: &Value,
    path: &str,
    skip: &[&str],
    role: impl Fn(&str) -> Option<R>,
    mut set: impl FnMut(R, Color),
    diagnostics: &mut Vec<ThemeDiagnostic>,
) -> Option<usize> {
    let Value::Object(object) = value else {
        diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidType, path));
        return None;
    };
    let mut count = 0;
    for (key, value) in object
        .iter()
        .filter(|(key, _)| !skip.contains(&key.as_str()))
    {
        let key_path = format!("{path}.{key}");
        let Some(role) = role(key) else {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::UnknownProperty, &key_path));
            continue;
        };
        count += 1;
        match value.as_str().and_then(Color::parse_hex) {
            Some(color) => set(role, color),
            None => diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidColor, &key_path)),
        }
    }
    Some(count)
}

/// Version 1 requires each color object it contains to override a color.
fn required_overrides<R>(
    value: &Value,
    path: &str,
    skip: &[&str],
    role: impl Fn(&str) -> Option<R>,
    set: impl FnMut(R, Color),
    diagnostics: &mut Vec<ThemeDiagnostic>,
) {
    if overrides(value, path, skip, role, set, diagnostics) == Some(0) {
        diagnostics.push(diagnostic(ThemeDiagnosticCode::NoOverrides, path));
    }
}

fn required_string<'a>(
    root: &'a Map<String, Value>,
    field: &str,
    diagnostics: &mut Vec<ThemeDiagnostic>,
) -> Option<&'a str> {
    let path = format!("$.{field}");
    match root.get(field) {
        None => {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::MissingProperty, &path));
            None
        }
        Some(Value::String(value)) => Some(value),
        Some(_) => {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidType, &path));
            None
        }
    }
}

fn optional_metadata(
    root: &Map<String, Value>,
    field: &str,
    max_chars: usize,
    diagnostics: &mut Vec<ThemeDiagnostic>,
) -> Option<String> {
    match root.get(field)? {
        Value::String(value) => metadata(value, field, max_chars, diagnostics),
        _ => {
            diagnostics.push(diagnostic(
                ThemeDiagnosticCode::InvalidType,
                &format!("$.{field}"),
            ));
            None
        }
    }
}

/// Single-line display text: 1 to `max_chars` characters, at least one not
/// whitespace, no control characters or line/paragraph separators.
fn metadata(
    value: &str,
    field: &str,
    max_chars: usize,
    diagnostics: &mut Vec<ThemeDiagnostic>,
) -> Option<String> {
    let valid = (1..=max_chars).contains(&value.chars().count())
        && !value.trim().is_empty()
        && !value
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'));
    if valid {
        Some(value.to_owned())
    } else {
        diagnostics.push(diagnostic(
            ThemeDiagnosticCode::InvalidValue,
            &format!("$.{field}"),
        ));
        None
    }
}

fn unknown_properties(
    object: &Map<String, Value>,
    allowed: &[&str],
    path: &str,
    diagnostics: &mut Vec<ThemeDiagnostic>,
) {
    for key in object.keys().filter(|key| !allowed.contains(&key.as_str())) {
        diagnostics.push(diagnostic(
            ThemeDiagnosticCode::UnknownProperty,
            &format!("{path}.{key}"),
        ));
    }
}

fn diagnostic(code: ThemeDiagnosticCode, path: &str) -> ThemeDiagnostic {
    ThemeDiagnostic {
        code,
        path: path.to_owned(),
    }
}
