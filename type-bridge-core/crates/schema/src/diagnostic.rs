use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::schema::{
    DiagnosticLabel, SchemaDiagnostic, SchemaDiagnostics, SourceSpan,
};

pub(crate) fn diagnostic(
    code: ErrorCode,
    message: impl Into<String>,
    primary: Option<SourceSpan>,
) -> SchemaDiagnostics {
    let diagnostic = Diagnostic::new(code, message);
    SchemaDiagnostics::one(SchemaDiagnostic::new(diagnostic, primary))
}

pub(crate) fn diagnostic_with_related(
    code: ErrorCode,
    message: impl Into<String>,
    primary: SourceSpan,
    related: SourceSpan,
    related_message: impl Into<String>,
) -> SchemaDiagnostics {
    let diagnostic = Diagnostic::new(code, message);
    SchemaDiagnostics::one(
        SchemaDiagnostic::new(diagnostic, Some(primary))
            .with_related(DiagnosticLabel::new(related, related_message)),
    )
}
