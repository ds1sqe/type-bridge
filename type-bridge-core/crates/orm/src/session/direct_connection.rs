//! Binding-neutral generated-package direct connection policy.

use std::fmt;

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticMessage, SdkExecutionDiagnostic, SdkProviderOperation,
};
use type_bridge_core_lib::version::{DEFAULT_HTTP_PORT, GeneratedPackageRelease};

use super::backend::AnswerCancellation;
use super::real_driver::{
    PreparedSecureConnectOptions, SecureConnectError, SecureConnectOptions, TlsMode,
};
use super::tls_policy::{TlsPolicy, TlsPolicyKind};
use crate::error::OrmError;
use crate::execution_diagnostic::lower_execution_error;
use crate::query_execution_limits::{QueryExecutionDeadline, QueryExecutionResourceLimits};
use crate::runtime_projection::InstalledRuntimeProjection;

const MAX_ENDPOINT_BYTES: usize = 4 * 1024;
const MAX_DATABASE_BYTES: usize = 256;
const MAX_USERNAME_BYTES: usize = 4 * 1024;
const MAX_PASSWORD_BYTES: usize = 64 * 1024;

/// Immutable generated-package direct connection policy.
///
/// This value carries no caller-claimed server version. Each connection
/// invocation validates its installed projection authority, captures one
/// monotonic deadline, snapshots trust, and only then validates and copies
/// credentials for the authoritative provider probe and exact-version gate.
#[derive(Clone)]
pub struct DirectConnectionPolicy {
    endpoint: String,
    database: String,
    username: String,
    password: String,
    http_port: u16,
    tls: TlsPolicy,
    connection_limits: QueryExecutionResourceLimits,
    answer_limits: QueryExecutionResourceLimits,
    query_limits: Option<std::sync::Arc<type_bridge_contract::limits::QueryLimits>>,
}

impl DirectConnectionPolicy {
    /// Construct a reusable policy with plaintext transport and common limits.
    #[must_use]
    pub fn new(
        endpoint: impl Into<String>,
        database: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            database: database.into(),
            username: username.into(),
            password: password.into(),
            http_port: DEFAULT_HTTP_PORT,
            tls: TlsPolicy::disabled(),
            connection_limits: QueryExecutionResourceLimits::default(),
            answer_limits: QueryExecutionResourceLimits::default(),
            query_limits: None,
        }
    }

    /// Select independently configured query dimensions for generated manager plans.
    /// Defaults remain unchanged. A wide full-match Put may need both bindings
    /// and Boolean terms raised; neither dimension raises the other.
    /// # Errors
    /// Returns an unsupported limit value before connection or provider I/O.
    pub fn query_limits(
        mut self,
        limits: type_bridge_contract::limits::QueryLimits,
    ) -> Result<Self, type_bridge_contract::limits::QueryLimitsError> {
        let limits = limits.validate_plan()?;
        self.query_limits = (limits != type_bridge_contract::limits::QueryLimits::PLAN)
            .then(|| std::sync::Arc::new(limits));
        Ok(self)
    }

    /// Set the authoritative HTTP version-probe port.
    #[must_use]
    pub const fn http_port(mut self, http_port: u16) -> Self {
        self.http_port = http_port;
        self
    }

    /// Set the closed TLS policy.
    #[must_use]
    pub fn tls(mut self, tls: TlsPolicy) -> Self {
        self.tls = tls;
        self
    }

    /// Tighten connection-time deadline and resource ceilings.
    #[must_use]
    pub const fn connection_limits(mut self, limits: QueryExecutionResourceLimits) -> Self {
        self.connection_limits = limits.effective();
        self
    }

    /// Tighten the immutable ceiling inherited by database operations.
    #[must_use]
    pub const fn answer_limits(mut self, limits: QueryExecutionResourceLimits) -> Self {
        self.answer_limits = limits.effective();
        self
    }
}

impl fmt::Debug for DirectConnectionPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DirectConnectionPolicy([REDACTED])")
    }
}

pub(super) struct PreparedDirectConnection {
    pub(super) endpoint: String,
    pub(super) database: String,
    pub(super) username: String,
    pub(super) password: String,
    pub(super) transport: PreparedSecureConnectOptions,
    pub(super) connection_limits: QueryExecutionResourceLimits,
    pub(super) answer_limits: QueryExecutionResourceLimits,
    pub(super) query_limits: Option<std::sync::Arc<type_bridge_contract::limits::QueryLimits>>,
    pub(super) deadline: QueryExecutionDeadline,
}

pub(super) fn prepare_direct_connection(
    installed: &InstalledRuntimeProjection,
    policy: &DirectConnectionPolicy,
    cancellation: &AnswerCancellation,
) -> Result<PreparedDirectConnection, SdkExecutionDiagnostic> {
    // The sole absolute deadline is captured before package validation,
    // configuration inspection, trust I/O, credential copying, or provider I/O.
    let connection_limits = policy.connection_limits.effective();
    let answer_limits = policy.answer_limits.effective();
    let deadline = QueryExecutionDeadline::for_limits(connection_limits);

    let release = require_exact_package_profile(installed)?;
    check_control(deadline, cancellation)?;

    validate_noncredential_text(
        &policy.endpoint,
        MAX_ENDPOINT_BYTES,
        ErrorCode::DIRECT_CONNECTION_ENDPOINT_LIMIT_EXCEEDED,
        "The provider endpoint exceeds its stable byte ceiling",
        ErrorCode::DIRECT_CONNECTION_ENDPOINT_EMPTY,
        "The provider endpoint is empty",
    )?;
    if !super::database::is_identity_safe_provider_address(&policy.endpoint) {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::DIRECT_CONNECTION_ENDPOINT_INVALID,
            message("The provider endpoint is not one canonical credential-free host and port"),
        ));
    }
    if policy.endpoint.contains(',') {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::DIRECT_CONNECTION_MULTI_ENDPOINT_UNSUPPORTED,
            message("Generated direct connections support exactly one provider endpoint"),
        ));
    }
    validate_noncredential_text(
        &policy.database,
        MAX_DATABASE_BYTES,
        ErrorCode::DIRECT_CONNECTION_DATABASE_LIMIT_EXCEEDED,
        "The database name exceeds its stable byte ceiling",
        ErrorCode::DIRECT_CONNECTION_DATABASE_EMPTY,
        "The database name is empty",
    )?;
    if policy.http_port == 0 {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::DIRECT_CONNECTION_HTTP_PORT_INVALID,
            message("The authoritative HTTP probe port is invalid"),
        ));
    }

    let tls_mode = match &policy.tls.kind {
        TlsPolicyKind::Disabled => TlsMode::Disabled,
        TlsPolicyKind::NativeRoots => TlsMode::NativeRoots,
        TlsPolicyKind::CustomRoot(path) => TlsMode::CustomRootCa(path.clone()),
    };
    let transport = {
        let mut options = SecureConnectOptions::default();
        options.http_port = policy.http_port;
        options.tls_mode = tls_mode;
        options.server_version = None;
        options
    }
    .prepare_transport()
    .map_err(lower_tls_configuration)?
    .with_generated_package_requirement(release);
    check_control(deadline, cancellation)?;

    validate_credential(
        &policy.username,
        MAX_USERNAME_BYTES,
        false,
        ErrorCode::DIRECT_CONNECTION_USERNAME_LIMIT_EXCEEDED,
        "The username exceeds its stable byte ceiling",
        ErrorCode::DIRECT_CONNECTION_USERNAME_EMPTY,
        "The username is empty",
    )?;
    validate_credential(
        &policy.password,
        MAX_PASSWORD_BYTES,
        true,
        ErrorCode::DIRECT_CONNECTION_PASSWORD_LIMIT_EXCEEDED,
        "The password exceeds its stable byte ceiling",
        ErrorCode::DIRECT_CONNECTION_PASSWORD_EMPTY,
        "The password is empty",
    )?;

    // Clone credentials only after the complete package, endpoint, database,
    // limits, TLS mode, and custom-root snapshot have passed preflight.
    let username = policy.username.clone();
    let password = policy.password.clone();
    check_control(deadline, cancellation)?;

    Ok(PreparedDirectConnection {
        endpoint: policy.endpoint.clone(),
        database: policy.database.clone(),
        username,
        password,
        transport,
        connection_limits,
        answer_limits,
        query_limits: policy.query_limits.clone(),
        deadline,
    })
}

/// Lower secure connection errors for bindings without retaining private causes.
#[doc(hidden)]
pub fn lower_secure_connect_error(error: SecureConnectError) -> SdkExecutionDiagnostic {
    if let Some(code) = error.configuration_code() {
        return SdkExecutionDiagnostic::new(
            code,
            message("The direct connection TLS policy is invalid"),
        );
    }
    let error: OrmError = error.into_runtime_error().into();
    lower_execution_error(error, SdkProviderOperation::Connect)
}

/// Resolve the provider patch floors the package's semantic profile binds.
fn require_exact_package_profile(
    installed: &InstalledRuntimeProjection,
) -> Result<GeneratedPackageRelease, SdkExecutionDiagnostic> {
    installed
        .projection()
        .semantic_fingerprint()
        .as_fingerprint()
        .semantic_profile()
        .and_then(|profile| GeneratedPackageRelease::for_profile(profile.as_str()))
        .ok_or_else(|| {
            SdkExecutionDiagnostic::new(
                ErrorCode::DIRECT_CONNECTION_SEMANTIC_PROFILE_UNSUPPORTED,
                message(
                    "The generated package semantic profile is unsupported for direct connection",
                ),
            )
        })
}

fn validate_noncredential_text(
    value: &str,
    maximum: usize,
    limit_code: ErrorCode,
    limit_message: &'static str,
    empty_code: ErrorCode,
    empty_message: &'static str,
) -> Result<(), SdkExecutionDiagnostic> {
    if value.len() > maximum {
        return Err(SdkExecutionDiagnostic::new(
            limit_code,
            message(limit_message),
        ));
    }
    if value.is_empty() {
        return Err(SdkExecutionDiagnostic::new(
            empty_code,
            message(empty_message),
        ));
    }
    if value.as_bytes().contains(&0) {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::DIRECT_CONNECTION_TEXT_NUL_INVALID,
            message("A direct connection configuration value contains a NUL byte"),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_credential(
    value: &str,
    maximum: usize,
    allow_empty: bool,
    limit_code: ErrorCode,
    limit_message: &'static str,
    empty_code: ErrorCode,
    empty_message: &'static str,
) -> Result<(), SdkExecutionDiagnostic> {
    if value.len() > maximum {
        return Err(SdkExecutionDiagnostic::new(
            limit_code,
            message(limit_message),
        ));
    }
    if value.is_empty() && !allow_empty {
        return Err(SdkExecutionDiagnostic::new(
            empty_code,
            message(empty_message),
        ));
    }
    if value.as_bytes().contains(&0) {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::DIRECT_CONNECTION_CREDENTIAL_NUL_INVALID,
            message("A direct connection credential contains a NUL byte"),
        ));
    }
    Ok(())
}

fn check_control(
    deadline: QueryExecutionDeadline,
    cancellation: &AnswerCancellation,
) -> Result<(), SdkExecutionDiagnostic> {
    if cancellation.is_cancelled() {
        Err(SdkExecutionDiagnostic::data_operation_cancelled())
    } else if deadline.is_expired() {
        Err(SdkExecutionDiagnostic::data_operation_deadline_exceeded())
    } else {
        Ok(())
    }
}

fn lower_tls_configuration(error: SecureConnectError) -> SdkExecutionDiagnostic {
    lower_secure_connect_error(error)
}

fn message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static direct connection diagnostic message is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_policy_preserves_independent_dimensions_and_validates_before_connect() {
        use type_bridge_contract::limits::QueryLimits;
        let policy = DirectConnectionPolicy::new("unused", "unused", "unused", "unused");
        assert!(policy.query_limits.is_none());
        let mut limits = QueryLimits::PLAN;
        limits.structural.bindings = 1024;
        let policy = policy.query_limits(limits).unwrap();
        assert_eq!(policy.query_limits.as_deref(), Some(&limits));
        assert_eq!(
            limits.structural.boolean_terms,
            QueryLimits::PLAN.structural.boolean_terms
        );
        let policy = policy.query_limits(QueryLimits::PLAN).unwrap();
        assert!(policy.query_limits.is_none());
        limits.structural.bindings = type_bridge_contract::limits::MAX_SUPPORTED_BINDINGS + 1;
        assert!(policy.query_limits(limits).is_err());
    }

    #[test]
    fn cancelled_connection_fails_before_provider_dispatch() {
        let cancellation = AnswerCancellation::default();
        cancellation.cancel();
        let error = check_control(
            QueryExecutionDeadline::from_timeout_milliseconds(60_000),
            &cancellation,
        )
        .expect_err("pre-cancelled connection must fail");

        assert_eq!(error.code().as_str(), "provider_cancelled");
    }

    #[test]
    fn expired_connection_deadline_fails_before_provider_dispatch() {
        let error = check_control(
            QueryExecutionDeadline::expired(),
            &AnswerCancellation::default(),
        )
        .expect_err("zero-timeout connection must fail");

        assert_eq!(error.code().as_str(), "transaction_deadline_exceeded");
    }

    #[test]
    fn direct_policy_debug_redacts_all_connection_material() {
        let policy = DirectConnectionPolicy::new(
            "hostile-endpoint:1729",
            "hostile-database",
            "hostile-user",
            "hostile-password",
        )
        .tls(TlsPolicy::custom_root("/hostile/root.pem").unwrap());
        let diagnostic = format!("{policy:?}");

        assert_eq!(diagnostic, "DirectConnectionPolicy([REDACTED])");
    }
}
