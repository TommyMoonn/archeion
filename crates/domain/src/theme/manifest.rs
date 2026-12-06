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
//! version 1 format (separate Reader base) is translated by its importer into
//! this schema and is never accepted here. A later incompatible change takes a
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
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(vec![diagnostic(ThemeDiagnosticCode::TooLarge, "$")]);
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| vec![diagnostic(ThemeDiagnosticCode::InvalidJson, "$")])?;
    let Value::Object(root) = value else {
        return Err(vec![diagnostic(ThemeDiagnosticCode::InvalidType, "$")]);
    };

    let mut diagnostics = Vec::new();
    unknown_properties(&root, ROOT_KEYS, "$", &mut diagnostics);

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

    let id = required_string(&root, "id", &mut diagnostics).and_then(|id| {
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
    let name = required_string(&root, "name", &mut diagnostics)
        .and_then(|name| metadata(name, "name", 80, &mut diagnostics));
    let author = optional_metadata(&root, "author", 80, &mut diagnostics);
    let description = optional_metadata(&root, "description", 240, &mut diagnostics);
    let base = required_string(&root, "base", &mut diagnostics).and_then(|base| {
        let theme = BuiltinTheme::from_key(base);
        if theme.is_none() {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidValue, "$.base"));
        }
        theme
    });

    let mut app = RoleOverrides::default();
    overrides(
        &root,
        "app",
        Role::from_key,
        |role, color| app.set(role, color),
        &mut diagnostics,
    );
    let mut publication = PublicationOverrides::default();
    overrides(
        &root,
        "publication",
        PublicationRole::from_key,
        |role, color| publication.set(role, color),
        &mut diagnostics,
    );
    if diagnostics.is_empty() && app.is_empty() && publication.is_empty() {
        diagnostics.push(diagnostic(ThemeDiagnosticCode::NoOverrides, "$"));
    }

    match (id, name, base) {
        (Some(id), Some(name), Some(base)) if diagnostics.is_empty() => Ok(ThemeManifest {
            id,
            name,
            author,
            description,
            base,
            app,
            publication,
        }),
        _ => Err(diagnostics),
    }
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

fn overrides<R>(
    root: &Map<String, Value>,
    field: &str,
    role: impl Fn(&str) -> Option<R>,
    mut set: impl FnMut(R, Color),
    diagnostics: &mut Vec<ThemeDiagnostic>,
) {
    let path = format!("$.{field}");
    let Some(value) = root.get(field) else {
        return;
    };
    let Value::Object(object) = value else {
        diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidType, &path));
        return;
    };
    for (key, value) in object {
        let key_path = format!("{path}.{key}");
        let Some(role) = role(key) else {
            diagnostics.push(diagnostic(ThemeDiagnosticCode::UnknownProperty, &key_path));
            continue;
        };
        match value.as_str().and_then(Color::parse_hex) {
            Some(color) => set(role, color),
            None => diagnostics.push(diagnostic(ThemeDiagnosticCode::InvalidColor, &key_path)),
        }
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
