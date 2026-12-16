use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ValidatedSourcePattern {
    pub(crate) original: String,
    pub(crate) segments: Vec<PatternSegment>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PatternSegment {
    Recursive,
    Component(String),
}

fn violation(code: ErrorCode, message: &'static str, pattern: String) -> Diagnostic {
    Diagnostic::new(code, message).with_detail("pattern", pattern)
}

pub(crate) fn validate_source_pattern(
    value: String,
    maximum_bytes: usize,
) -> Result<ValidatedSourcePattern, Diagnostic> {
    if value.is_empty() || value.len() > maximum_bytes {
        return Err(violation(
            ErrorCode::SCHEMA_SOURCE_PATTERN_SIZE_LIMIT,
            "schema source pattern size is outside its configured limit",
            value,
        )
        .with_detail(
            "maximum_bytes",
            i64::try_from(maximum_bytes).unwrap_or(i64::MAX),
        ));
    }
    if value.starts_with('/')
        || is_windows_absolute(&value)
        || value.contains('\\')
        || value.contains('\0')
    {
        return Err(violation(
            ErrorCode::INVALID_SCHEMA_SOURCE_PATH,
            "schema source patterns must be portable relative paths",
            value,
        ));
    }
    if value.nfc().ne(value.chars()) {
        return Err(violation(
            ErrorCode::SCHEMA_SOURCE_PATTERN_NOT_NFC,
            "schema source patterns must use NFC path spelling",
            value,
        ));
    }

    let mut segments = Vec::new();
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(violation(
                ErrorCode::INVALID_SCHEMA_SOURCE_PATH,
                "schema source patterns cannot contain empty, dot, or parent segments",
                value,
            ));
        }
        if segment == "**" {
            segments.push(PatternSegment::Recursive);
            continue;
        }
        if segment.contains("**")
            || segment.contains('[')
            || segment.contains(']')
            || segment.contains('{')
            || segment.contains('}')
        {
            return Err(violation(
                ErrorCode::UNSUPPORTED_SCHEMA_GLOB_SYNTAX,
                "schema source pattern uses syntax outside the portable glob grammar",
                value,
            ));
        }
        segments.push(PatternSegment::Component(segment.to_owned()));
    }
    Ok(ValidatedSourcePattern {
        original: value,
        segments,
    })
}

fn is_windows_absolute(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}
