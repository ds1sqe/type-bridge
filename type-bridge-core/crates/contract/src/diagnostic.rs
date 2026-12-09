//! Stable structured diagnostics shared by contract parsers and codecs.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error_code::{ErrorCategory, ErrorCode};

/// Longest diagnostic code, in bytes.
pub const MAX_DIAGNOSTIC_CODE_BYTES: usize = 128;

/// Whether `value` has the shape of a code: 1 to
/// [`MAX_DIAGNOSTIC_CODE_BYTES`] lowercase snake-case bytes.
pub(crate) fn is_canonical_code(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= MAX_DIAGNOSTIC_CODE_BYTES
        && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// One typed segment in a contract diagnostic path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DiagnosticPathSegment {
    /// An object field.
    Field(String),
    /// A zero-based collection index.
    Index(u64),
    /// A typed identifier rendered for diagnostics.
    Identifier(String),
}

/// A typed path into one canonical contract value.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DiagnosticPath(Vec<DiagnosticPathSegment>);

impl DiagnosticPath {
    /// Construct an empty root path.
    pub const fn new() -> Self {
        Self(Vec::new())
    }
    /// Construct a path from typed segments.
    pub fn from_segments(segments: impl IntoIterator<Item = DiagnosticPathSegment>) -> Self {
        Self(segments.into_iter().collect())
    }
    /// Return the ordered segments.
    pub fn segments(&self) -> &[DiagnosticPathSegment] {
        &self.0
    }
    /// Append one segment.
    pub fn push(&mut self, segment: DiagnosticPathSegment) {
        self.0.push(segment);
    }
}

/// A deterministic typed diagnostic detail value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticDetailValue {
    /// Textual context.
    Text(String),
    /// A signed integer encoded as a decimal string for binding safety.
    Long(i64),
    /// A boolean fact.
    Boolean(bool),
    /// An ordered list of text values.
    TextList(Vec<String>),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
enum DetailWire {
    Text(String),
    Long(String),
    Boolean(bool),
    TextList(Vec<String>),
}

impl Serialize for DiagnosticDetailValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let wire = match self {
            Self::Text(value) => DetailWire::Text(value.clone()),
            Self::Long(value) => DetailWire::Long(value.to_string()),
            Self::Boolean(value) => DetailWire::Boolean(*value),
            Self::TextList(value) => DetailWire::TextList(value.clone()),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DiagnosticDetailValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match DetailWire::deserialize(deserializer)? {
            DetailWire::Text(value) => Ok(Self::Text(value)),
            DetailWire::Boolean(value) => Ok(Self::Boolean(value)),
            DetailWire::TextList(value) => Ok(Self::TextList(value)),
            DetailWire::Long(value) => {
                let parsed = value.parse::<i64>().map_err(D::Error::custom)?;
                if parsed.to_string() != value {
                    return Err(D::Error::custom("diagnostic long is not canonical"));
                }
                Ok(Self::Long(parsed))
            }
        }
    }
}

impl From<&str> for DiagnosticDetailValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}
impl From<std::borrow::Cow<'_, str>> for DiagnosticDetailValue {
    fn from(value: std::borrow::Cow<'_, str>) -> Self {
        Self::Text(value.into_owned())
    }
}
impl From<String> for DiagnosticDetailValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}
impl From<i64> for DiagnosticDetailValue {
    fn from(value: i64) -> Self {
        Self::Long(value)
    }
}
impl From<bool> for DiagnosticDetailValue {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}
impl From<Vec<String>> for DiagnosticDetailValue {
    fn from(value: Vec<String>) -> Self {
        Self::TextList(value)
    }
}

/// One stable structured contract failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    code: ErrorCode,
    message: String,
    path: DiagnosticPath,
    details: BTreeMap<String, DiagnosticDetailValue>,
}

impl Diagnostic {
    /// Construct a diagnostic under a table code with the site's message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: DiagnosticPath::new(),
            details: BTreeMap::new(),
        }
    }

    /// Attach a complete typed path.
    pub fn with_path(mut self, path: DiagnosticPath) -> Self {
        self.path = path;
        self
    }
    /// Append one path segment.
    pub fn at(mut self, segment: DiagnosticPathSegment) -> Self {
        self.path.push(segment);
        self
    }
    /// Attach one deterministic detail.
    pub fn with_detail(
        mut self,
        key: impl Into<String>,
        value: impl Into<DiagnosticDetailValue>,
    ) -> Self {
        self.details.insert(key.into(), value.into());
        self
    }
    /// Return the code's table category.
    pub fn category(&self) -> ErrorCategory {
        self.code.category()
    }
    /// Return the stable code.
    pub const fn code(&self) -> ErrorCode {
        self.code
    }
    /// Return the human-readable message.
    pub fn message(&self) -> &str {
        &self.message
    }
    /// Return the typed path.
    pub fn path(&self) -> &DiagnosticPath {
        &self.path
    }
    /// Return deterministic details.
    pub fn details(&self) -> &BTreeMap<String, DiagnosticDetailValue> {
        &self.details
    }
}

impl Diagnostic {
    /// The JSON form an SDK error is built from, as
    /// [`crate::sdk_diagnostic::SdkErrorJson`] gives it for an SDK
    /// diagnostic, with this diagnostic's own path and details.
    #[must_use]
    pub fn error_json(&self) -> serde_json::Value {
        serde_json::json!({
            "category": self.category().as_str(),
            "code": self.code.as_str(),
            "message": self.message,
            "path": self.path,
            "details": self.details,
            "failure": null,
            "commit_failure": null,
            "retry_safe": true,
        })
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} [{}]: {}",
            self.category(),
            self.code,
            self.message
        )
    }
}

impl Error for Diagnostic {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiagnosticWire {
    category: String,
    code: String,
    message: String,
    #[serde(default)]
    path: DiagnosticPath,
    #[serde(default)]
    details: BTreeMap<String, DiagnosticDetailValue>,
}

impl Serialize for Diagnostic {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        DiagnosticWire {
            category: self.category().as_str().to_owned(),
            code: self.code.as_str().to_owned(),
            message: self.message.clone(),
            path: self.path.clone(),
            details: self.details.clone(),
        }
        .serialize(serializer)
    }
}

/// A diagnostic decodes only under a table code with its own category.
impl<'de> Deserialize<'de> for Diagnostic {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = DiagnosticWire::deserialize(deserializer)?;
        let code = ErrorCode::find(&wire.code)
            .ok_or_else(|| D::Error::custom("diagnostic code is not a TypeBridge error code"))?;
        if code.category().as_str() != wire.category {
            return Err(D::Error::custom(
                "diagnostic category is not its code's category",
            ));
        }
        Ok(Self {
            code,
            message: wire.message,
            path: wire.path,
            details: wire.details,
        })
    }
}
