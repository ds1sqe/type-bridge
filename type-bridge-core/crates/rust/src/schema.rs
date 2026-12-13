//! Schema package markers and type-branded installation handshake.

use crate::ErrorCode;
use core::marker::PhantomData;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use type_bridge_contract::projection::{ProjectionConfig, RuntimeProjection};
use type_bridge_contract::schema::encode_declared_schema;
use type_bridge_contract::sdk_diagnostic::SdkProjectionEvidenceSlotPresence;
use type_bridge_schema::{
    MAX_SCHEMA_AUTHORITY_BYTES, VerifiedSchemaAuthority, decode_schema_authority,
    schema_authority_capability_vocabulary,
};
use type_bridge_schema_codegen::RustEmitter;

use crate::__codegen::{
    CompleteModel, EncodedCreate, GroupedQueryValue, HydratedRow, HydrationCapability,
    IntoEncodedCreate, IntoEncodedReference, IntoEncodedScalar, IntoEncodedStruct,
    IntoHydratedSnapshot, MaterializeCreate, MaterializeModel, MaterializeReference,
    MaterializeStruct, Model, StructValue, ValidationError, ValidationPath,
};
use crate::CanonicalCodecOptions;
use crate::canonical_codec::{
    CapturedCanonicalCodecControl, input_error as canonical_input_error,
    output_error as canonical_output_error,
};
use crate::error::{Error, ModelValidationPhase, Result};

#[doc(hidden)]
pub mod sealed {
    pub trait Sealed {}
}

/// A type-level marker representing a generated schema package.
pub trait Schema: sealed::Sealed + Send + Sync + 'static {}

/// A generated schema with the package evidence its plans are checked
/// against.
pub trait PlanSchema: Schema + Sized {
    /// The generated package's immutable schema evidence.
    fn package() -> SchemaPackage<Self>;
}

/// Default marker representing an unbound database handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unbound;

impl sealed::Sealed for Unbound {}
impl Schema for Unbound {}

fn canonical_contract_error(error: type_bridge_contract::diagnostic::Diagnostic) -> Error {
    Error::from_contract_diagnostic(error)
}

/// A record the installed projection refuses answers the projection's own
/// refusal, as in every other SDK; a malformed record is the codec's failure.
fn canonical_codec_error(error: type_bridge_orm::ProjectedCodecError) -> Error {
    if let Some(diagnostic) = error.record_schema_mismatch() {
        return Error::from_sdk(diagnostic);
    }
    if let type_bridge_orm::ProjectedCodecError::Materialization(diagnostic) = error {
        return Error::from_sdk(diagnostic);
    }
    Error::model_validation(
        ModelValidationPhase::Input,
        ErrorCode::CANONICAL_PROJECTED_CODEC_FAILURE,
        Vec::new(),
        "installed projection rejected canonical record materialization",
        Some(Box::new(error)),
    )
}

/// Opaque installed projection used by generated successor runtimes.
#[doc(hidden)]
pub struct GeneratedProjectionValidator {
    installed: Arc<type_bridge_orm::InstalledRuntimeProjection>,
}

impl GeneratedProjectionValidator {
    /// Validate one generated create encoding through the common projected model authority.
    pub fn validate_create(&self, encoded: &EncodedCreate) -> Result<(), ValidationError> {
        crate::projected_codec::validate_encoded_create(encoded, &self.installed)
            .map_err(generated_validation_error)
    }

    /// Validate one generated hydration row through the common projected model authority.
    pub fn validate_hydration(&self, row: &HydratedRow) -> Result<(), ValidationError> {
        crate::projected_codec::validate_hydrated_row(row, &self.installed)
            .map_err(generated_validation_error)
    }
}

fn generated_validation_error(error: Error) -> ValidationError {
    ValidationError::new(error.generated_field_path(), error.code())
}

/// Address and length of each embedded authority evidence string.
type AuthorityEvidenceKey = [Option<(usize, usize)>; 4];

/// Verified compiled authority of every package used so far. Embedded
/// evidence is immutable, so verifying it once per package suffices.
static VERIFIED_AUTHORITIES: LazyLock<
    RwLock<HashMap<AuthorityEvidenceKey, Arc<VerifiedSchemaAuthority>>>,
> = LazyLock::new(RwLock::default);

/// Address and length of every embedded evidence string a verified install
/// reads: the three projection strings, then the authority evidence.
type InstallEvidenceKey = [Option<(usize, usize)>; 7];

/// A verified runtime projection and its optional compiled authority.
type VerifiedInstall = (
    Arc<type_bridge_orm::InstalledRuntimeProjection>,
    Option<Arc<VerifiedSchemaAuthority>>,
);

/// Verified install of every package used so far. Decoding and re-projecting
/// the runtime projection is the dominant cost of a codec call, and the
/// embedded evidence is immutable, so each package pays it once. Entries are
/// never evicted: the map holds one decoded projection per distinct static
/// evidence, which is bounded by the packages compiled into the process.
/// Leaking fresh evidence on every reload keeps one decoded copy per reload.
static VERIFIED_INSTALLS: LazyLock<RwLock<HashMap<InstallEvidenceKey, VerifiedInstall>>> =
    LazyLock::new(RwLock::default);

#[cfg(test)]
thread_local! {
    /// Full authority verifications run on this thread.
    pub(crate) static AUTHORITY_VERIFICATIONS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Full runtime projection decodes and re-projections run on this thread.
    pub(crate) static PROJECTION_VERIFICATIONS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// A generated schema package marker carrying fingerprint evidence branded by `S: Schema`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchemaPackage<S: Schema> {
    semantic_fingerprint_json: &'static str,
    projection_fingerprint_json: &'static str,
    runtime_projection_json: &'static str,
    declared_schema_json: Option<&'static str>,
    schema_authority_json: Option<&'static str>,
    managed_scope_id: Option<&'static str>,
    semantic_profile_id: Option<&'static str>,
    marker: PhantomData<fn() -> S>,
}

impl<S: Schema> SchemaPackage<S> {
    /// Encode one exact generated attribute value as canonical projected-record bytes.
    pub fn encode_attribute<T>(&self, value: T) -> Result<Vec<u8>>
    where
        T: Model<Schema = S> + IntoEncodedScalar,
    {
        self.encode_attribute_controlled(value, &CanonicalCodecOptions::default())
    }

    /// Encode one generated attribute under cancellation, deadline, and tighten-only limits.
    pub fn encode_attribute_controlled<T>(
        &self,
        value: T,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        T: Model<Schema = S> + IntoEncodedScalar,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let projected = crate::projected_codec::project_attribute_inferred(&value, &installed)?;
        let record = type_bridge_orm::record_from_attribute(&installed, &projected)
            .map_err(canonical_codec_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let bytes = record
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Decode canonical projected-record bytes as one exact generated attribute value.
    pub fn decode_attribute<T>(&self, bytes: &[u8]) -> Result<T>
    where
        T: Model<Schema = S> + GroupedQueryValue,
    {
        self.decode_attribute_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one exact generated attribute under cancellation, deadline, and limits.
    pub fn decode_attribute_controlled<T>(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<T>
    where
        T: Model<Schema = S> + GroupedQueryValue,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let record = type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let value = type_bridge_orm::materialize_record(&installed, &record)
            .map_err(canonical_codec_error)?;
        let type_bridge_orm::ProjectedCodecValue::Attribute(value) = value else {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_RECORD_KIND_MISMATCH,
                Vec::new(),
                "canonical record is not a generated attribute value",
                None,
            ));
        };
        let expected = type_bridge_contract::codec::from_canonical_json::<
            type_bridge_contract::id::TypeId,
        >(T::TYPE_ID_JSON.as_bytes())
        .map_err(canonical_contract_error)?;
        if value.attribute_type() != &expected {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_ATTRIBUTE_TYPE_MISMATCH,
                Vec::new(),
                "canonical attribute record does not match the requested generated type",
                None,
            ));
        }
        let scalar = crate::projected_codec::projected_to_decoded_attribute(&value)?;
        let decoded = T::from_group_scalar(scalar).map_err(|error| {
            Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_ATTRIBUTE_MATERIALIZATION_FAILED,
                Vec::new(),
                "canonical attribute could not materialize as the requested generated type",
                Some(Box::new(error)),
            )
        })?;
        control.check()?;
        Ok(decoded)
    }

    /// Construct a type-branded schema package marker from verified JSON evidence (generated-code SPI).
    #[doc(hidden)]
    #[must_use]
    pub const fn new(
        semantic_fingerprint_json: &'static str,
        projection_fingerprint_json: &'static str,
        runtime_projection_json: &'static str,
    ) -> Self {
        Self {
            semantic_fingerprint_json,
            projection_fingerprint_json,
            runtime_projection_json,
            declared_schema_json: None,
            schema_authority_json: None,
            managed_scope_id: None,
            semantic_profile_id: None,
            marker: PhantomData,
        }
    }

    /// Construct a generated package carrying canonical remote query
    /// authority in addition to verified runtime projection evidence.
    #[doc(hidden)]
    #[must_use]
    pub const fn new_with_declared(
        semantic_fingerprint_json: &'static str,
        projection_fingerprint_json: &'static str,
        runtime_projection_json: &'static str,
        declared_schema_json: &'static str,
    ) -> Self {
        Self {
            semantic_fingerprint_json,
            projection_fingerprint_json,
            runtime_projection_json,
            declared_schema_json: Some(declared_schema_json),
            schema_authority_json: None,
            managed_scope_id: None,
            semantic_profile_id: None,
            marker: PhantomData,
        }
    }

    /// Construct a generated package carrying one exact compiled schema
    /// authority and its constructor-extracted query inputs.
    #[doc(hidden)]
    #[must_use]
    pub const fn new_with_authority(
        semantic_fingerprint_json: &'static str,
        projection_fingerprint_json: &'static str,
        runtime_projection_json: &'static str,
        schema_authority_json: &'static str,
        declared_schema_json: &'static str,
        managed_scope_id: &'static str,
        semantic_profile_id: &'static str,
    ) -> Self {
        Self {
            semantic_fingerprint_json,
            projection_fingerprint_json,
            runtime_projection_json,
            declared_schema_json: Some(declared_schema_json),
            schema_authority_json: Some(schema_authority_json),
            managed_scope_id: Some(managed_scope_id),
            semantic_profile_id: Some(semantic_profile_id),
            marker: PhantomData,
        }
    }

    /// Encode one exact generated create payload as canonical projected-record bytes.
    pub fn encode_create<T>(&self, value: T) -> Result<Vec<u8>>
    where
        T: IntoEncodedCreate,
    {
        self.encode_create_controlled(value, &CanonicalCodecOptions::default())
    }

    /// Encode one generated create under cancellation, deadline, and tighten-only limits.
    pub fn encode_create_controlled<T>(
        &self,
        value: T,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        T: IntoEncodedCreate,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let projected = crate::projected_codec::project_create_inferred(value, &installed)?;
        let record = type_bridge_orm::record_from_create(&installed, &projected)
            .map_err(canonical_codec_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let bytes = record
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Decode canonical projected-record bytes as one exact generated create type.
    pub fn decode_create<T>(&self, bytes: &[u8]) -> Result<T>
    where
        T: MaterializeCreate<Schema = S>,
    {
        self.decode_create_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one exact generated create under cancellation, deadline, and limits.
    pub fn decode_create_controlled<T>(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<T>
    where
        T: MaterializeCreate<Schema = S>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let record = type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let value = type_bridge_orm::materialize_record(&installed, &record)
            .map_err(canonical_codec_error)?;
        let type_bridge_orm::ProjectedCodecValue::Create(value) = value else {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_RECORD_KIND_MISMATCH,
                Vec::new(),
                "canonical record is not a generated create payload",
                None,
            ));
        };
        let decoded = crate::projected_codec::projected_to_decoded_create(&value, &installed)?;
        let decoded =
            T::materialize_create(&decoded, &ValidationPath::root()).map_err(|error| {
                Error::model_validation(
                    ModelValidationPhase::Input,
                    ErrorCode::CANONICAL_CREATE_MATERIALIZATION_FAILED,
                    Vec::new(),
                    "canonical create could not materialize as the requested generated type",
                    Some(Box::new(error)),
                )
            })?;
        control.check()?;
        Ok(decoded)
    }

    /// Encode one exact generated detached reference as canonical projected-record bytes.
    pub fn encode_reference<T>(&self, value: T) -> Result<Vec<u8>>
    where
        T: IntoEncodedReference,
    {
        self.encode_reference_controlled(value, &CanonicalCodecOptions::default())
    }

    /// Encode one generated reference under cancellation, deadline, and tighten-only limits.
    pub fn encode_reference_controlled<T>(
        &self,
        value: T,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        T: IntoEncodedReference,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let projected = crate::projected_codec::project_reference_inferred(value, &installed)?;
        let record = type_bridge_orm::record_from_reference(&installed, &projected)
            .map_err(canonical_codec_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let bytes = record
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Decode canonical projected-record bytes as one exact generated detached reference.
    pub fn decode_reference<T>(&self, bytes: &[u8]) -> Result<T>
    where
        T: MaterializeReference<Schema = S>,
    {
        self.decode_reference_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one exact generated reference under cancellation, deadline, and limits.
    pub fn decode_reference_controlled<T>(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<T>
    where
        T: MaterializeReference<Schema = S>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let record = type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let value = type_bridge_orm::materialize_record(&installed, &record)
            .map_err(canonical_codec_error)?;
        let type_bridge_orm::ProjectedCodecValue::Reference(value) = value else {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_RECORD_KIND_MISMATCH,
                Vec::new(),
                "canonical record is not a generated reference",
                None,
            ));
        };
        let decoded = crate::projected_codec::projected_to_hydrated_player(&value, &installed)?;
        let decoded =
            T::materialize_reference(&decoded, &ValidationPath::root()).map_err(|error| {
                Error::model_validation(
                    ModelValidationPhase::Input,
                    ErrorCode::CANONICAL_REFERENCE_MATERIALIZATION_FAILED,
                    Vec::new(),
                    "canonical reference could not materialize as the requested generated type",
                    Some(Box::new(error)),
                )
            })?;
        control.check()?;
        Ok(decoded)
    }

    /// Encode one exact generated hydrated model as a provider-free canonical snapshot.
    pub fn encode_snapshot<T>(&self, value: T) -> Result<Vec<u8>>
    where
        T: IntoHydratedSnapshot + Model<Schema = S>,
    {
        self.encode_snapshot_controlled(value, &CanonicalCodecOptions::default())
    }

    /// Encode one generated snapshot under cancellation, deadline, and tighten-only limits.
    pub fn encode_snapshot_controlled<T>(
        &self,
        value: T,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        T: IntoHydratedSnapshot + Model<Schema = S>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let projected = crate::projected_codec::project_snapshot_inferred(value, &installed)?;
        let record = type_bridge_orm::record_from_snapshot(&installed, &projected)
            .map_err(canonical_codec_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let bytes = record
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Decode canonical snapshot bytes as one exact detached generated model.
    pub fn decode_snapshot<T>(&self, bytes: &[u8]) -> Result<T>
    where
        T: CompleteModel<Schema = S> + MaterializeModel,
    {
        self.decode_snapshot_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one exact detached snapshot under cancellation, deadline, and limits.
    pub fn decode_snapshot_controlled<T>(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<T>
    where
        T: CompleteModel<Schema = S> + MaterializeModel,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let record = type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let value = type_bridge_orm::materialize_record(&installed, &record)
            .map_err(canonical_codec_error)?;
        let type_bridge_orm::ProjectedCodecValue::Snapshot(value) = value else {
            return Err(Error::model_validation(
                ModelValidationPhase::Hydration,
                ErrorCode::CANONICAL_RECORD_KIND_MISMATCH,
                Vec::new(),
                "canonical record is not a generated hydrated snapshot",
                None,
            ));
        };
        let mut row = crate::projected_codec::projected_to_hydrated_row(&value, &installed)?;
        row.mark_detached_snapshot();
        let decoded = T::materialize(&row, &HydrationCapability::new()).map_err(|error| {
            crate::entity_codec::map_validation_error(error, ModelValidationPhase::Hydration)
        })?;
        control.check()?;
        Ok(decoded)
    }

    /// Perform offline fingerprint, authority, and exact emitter-evidence verification
    /// without connecting to a live server.
    pub fn verify(&self) -> Result<()> {
        let _ = self.verify_and_install_with_authority()?;
        Ok(())
    }

    /// Verify this generated package and open a schema-bound connection,
    /// direct or proxy as `policy` says.
    ///
    /// A direct connection discovers server compatibility authoritatively;
    /// callers cannot supply or override the server version used for
    /// admission. A proxy connection fetches and validates the server's
    /// advertisement unless the policy pins one.
    pub async fn connect(
        self,
        policy: impl Into<crate::ConnectionPolicy>,
    ) -> Result<crate::Connection<S>> {
        self.connect_with_cancellation(policy, type_bridge_orm::AnswerCancellation::default())
            .await
    }

    /// [`Self::connect`] with one wakeable connection-cancellation owner.
    pub async fn connect_with_cancellation(
        self,
        policy: impl Into<crate::ConnectionPolicy>,
        cancellation: type_bridge_orm::AnswerCancellation,
    ) -> Result<crate::Connection<S>> {
        match policy.into() {
            #[cfg(feature = "typedb")]
            crate::ConnectionPolicy::Direct(policy) => {
                let (installed, authority) = self.verify_and_install_with_authority()?;
                let match_registry = crate::session::build_match_registry(&installed)?;
                let inner = type_bridge_orm::Database::connect_direct(
                    installed.as_ref(),
                    &policy,
                    cancellation,
                )
                .await
                .map_err(Error::from_sdk)?;
                Ok(crate::Connection::Direct(
                    crate::session::Database::from_bound_parts(
                        inner,
                        installed,
                        match_registry,
                        authority.map(|authority| authority.managed_scope().id().clone()),
                    ),
                ))
            }
            crate::ConnectionPolicy::Proxy(policy) => {
                let proxy =
                    crate::ProxyDatabase::connect_with_cancellation(policy, cancellation).await?;
                Ok(crate::Connection::Proxy(proxy.with_schema(self)?))
            }
        }
    }

    /// Install the package's exact projection for generated successor-runtime validation.
    /// Package verification remains projection-evidence admission; generated-token package
    /// fencing is provided by the nominal generated Rust types.
    #[doc(hidden)]
    pub fn generated_projection_validator(
        &self,
    ) -> std::result::Result<GeneratedProjectionValidator, ValidationError> {
        self.verify_and_install()
            .map(|installed| GeneratedProjectionValidator { installed })
            .map_err(|_| {
                ValidationError::new(
                    "projection_evidence",
                    crate::ErrorCode::PROJECTION_EVIDENCE_MISMATCH,
                )
            })
    }

    /// Encode one exact generated struct as canonical projected-record bytes.
    pub fn encode_struct<T>(&self, value: T) -> Result<Vec<u8>>
    where
        T: IntoEncodedStruct + StructValue<Schema = S>,
    {
        self.encode_struct_controlled(value, &CanonicalCodecOptions::default())
    }

    /// Encode one generated struct under cancellation, deadline, and tighten-only limits.
    pub fn encode_struct_controlled<T>(
        &self,
        value: T,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        T: IntoEncodedStruct + StructValue<Schema = S>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let projected = crate::projected_codec::project_struct_inferred(value, &installed)?;
        let record = type_bridge_orm::record_from_struct(&installed, &projected)
            .map_err(canonical_codec_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let bytes = record
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Decode canonical projected-record bytes as one exact generated struct.
    pub fn decode_struct<T>(&self, bytes: &[u8]) -> Result<T>
    where
        T: MaterializeStruct + StructValue<Schema = S>,
    {
        self.decode_struct_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one exact generated struct under cancellation, deadline, and limits.
    pub fn decode_struct_controlled<T>(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<T>
    where
        T: MaterializeStruct + StructValue<Schema = S>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, false)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let record = type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_decoded_weight(record.decoded_weight())?;
        control.check()?;
        let value = type_bridge_orm::materialize_record(&installed, &record)
            .map_err(canonical_codec_error)?;
        let type_bridge_orm::ProjectedCodecValue::Struct(value) = value else {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::CANONICAL_RECORD_KIND_MISMATCH,
                Vec::new(),
                "canonical record is not a generated struct",
                None,
            ));
        };
        let decoded = crate::projected_codec::projected_to_decoded_struct(&value, &installed)?;
        let decoded =
            T::materialize_struct(&decoded, &ValidationPath::root()).map_err(|error| {
                Error::model_validation(
                    ModelValidationPhase::Input,
                    ErrorCode::CANONICAL_STRUCT_MATERIALIZATION_FAILED,
                    Vec::new(),
                    "canonical struct could not materialize as the requested generated type",
                    Some(Box::new(error)),
                )
            })?;
        control.check()?;
        Ok(decoded)
    }

    /// Compose already canonical package records into one deterministic ordered archive.
    pub fn encode_archive<I, B>(&self, records: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = B>,
        B: AsRef<[u8]>,
    {
        self.encode_archive_controlled(records, &CanonicalCodecOptions::default())
    }

    /// Compose canonical records under cancellation, deadline, and tighten-only limits.
    pub fn encode_archive_controlled<I, B>(
        &self,
        records: I,
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = B>,
        B: AsRef<[u8]>,
    {
        let control = CapturedCanonicalCodecControl::capture(options, true)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let mut verified = Vec::new();
        for bytes in records {
            control.check_record_count(verified.len().saturating_add(1))?;
            control.check()?;
            let record =
                type_bridge_contract::projected_record::ProjectedRecord::decode_with_limits(
                    bytes.as_ref(),
                    control.input_limits(),
                )
                .map_err(canonical_input_error)?;
            let _ = type_bridge_orm::materialize_record(&installed, &record)
                .map_err(canonical_codec_error)?;
            verified.push(record);
        }
        let archive = type_bridge_contract::projected_record::ProjectedArchive::try_new(verified)
            .map_err(canonical_contract_error)?;
        control.check_decoded_weight(archive.decoded_weight())?;
        control.check()?;
        let bytes = archive
            .encode_with_limits(control.output_limits())
            .map_err(canonical_output_error)?;
        control.check()?;
        Ok(bytes)
    }

    /// Strictly decode one complete package archive into canonical individual records.
    pub fn decode_archive(&self, bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
        self.decode_archive_controlled(bytes, &CanonicalCodecOptions::default())
    }

    /// Decode one complete archive under cancellation, deadline, and tighten-only limits.
    pub fn decode_archive_controlled(
        &self,
        bytes: &[u8],
        options: &CanonicalCodecOptions,
    ) -> Result<Vec<Vec<u8>>> {
        let control = CapturedCanonicalCodecControl::capture(options, true)?;
        control.check()?;
        let installed = self.verify_and_install()?;
        let archive = type_bridge_contract::projected_record::ProjectedArchive::decode_with_limits(
            bytes,
            control.input_limits(),
        )
        .map_err(canonical_input_error)?;
        control.check_record_count(archive.records().len())?;
        control.check_decoded_weight(archive.decoded_weight())?;
        let mut records = Vec::with_capacity(archive.records().len());
        let mut output_bytes = 0_usize;
        for record in archive.records() {
            control.check()?;
            let _ = type_bridge_orm::materialize_record(&installed, record)
                .map_err(canonical_codec_error)?;
            let encoded = record
                .encode_with_limits(control.output_limits())
                .map_err(canonical_output_error)?;
            output_bytes = output_bytes.saturating_add(encoded.len());
            control.check_output_bytes(output_bytes)?;
            records.push(encoded);
        }
        control.check()?;
        Ok(records)
    }

    /// Return the semantic schema fingerprint JSON string (generated-code SPI).
    #[doc(hidden)]
    #[must_use]
    pub const fn semantic_fingerprint_json(&self) -> &'static str {
        self.semantic_fingerprint_json
    }

    /// Return the binding target projection fingerprint JSON string (generated-code SPI).
    #[doc(hidden)]
    #[must_use]
    pub const fn projection_fingerprint_json(&self) -> &'static str {
        self.projection_fingerprint_json
    }

    /// Return the canonical runtime projection JSON string (generated-code SPI).
    #[doc(hidden)]
    #[must_use]
    pub const fn runtime_projection_json(&self) -> &'static str {
        self.runtime_projection_json
    }

    /// The 64-hex authority fingerprint embedded in this package's canonical
    /// schema-authority bytes, comparable with
    /// [`ProxyDatabase::authority_fingerprint`](crate::ProxyDatabase::authority_fingerprint)
    /// to ask "is my copy current?". `None` for a package that embeds no
    /// compiled authority.
    ///
    /// # Errors
    ///
    /// Returns the package's authority verification error.
    pub fn authority_fingerprint(&self) -> Result<Option<String>> {
        Ok(self
            .verify_embedded_authority()?
            .map(|authority| authority.authority_fingerprint().digest().to_hex()))
    }

    /// The verified compiled authority plans of this package are built under.
    pub(crate) fn plan_authority(&self) -> Result<Arc<VerifiedSchemaAuthority>> {
        self.verify_embedded_authority()?.ok_or_else(|| {
            authority_error(
                ErrorCode::SCHEMA_AUTHORITY_REQUIRED,
                "plans require a generated schema package with compiled authority",
            )
        })
    }

    pub(crate) const fn declared_schema_json(&self) -> Option<&'static str> {
        self.declared_schema_json
    }

    /// Verify all package evidence and derive provider descriptors without provider I/O
    /// (crate-internal).
    pub(crate) fn verify_and_install(
        &self,
    ) -> Result<Arc<type_bridge_orm::InstalledRuntimeProjection>> {
        self.verify_and_install_with_authority()
            .map(|(projection, _authority)| projection)
    }

    /// Verify all package evidence once per package.
    ///
    /// Only a successful verification is cached, keyed by the identity of
    /// every evidence string it reads. A package whose evidence fails
    /// re-verifies, and fails, on every call.
    pub(crate) fn verify_and_install_with_authority(&self) -> Result<VerifiedInstall> {
        let key = self.install_evidence_key();
        let cached = VERIFIED_INSTALLS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        if let Some(install) = cached {
            return Ok(install);
        }
        let install = self.verify_and_install_uncached()?;
        Ok(VERIFIED_INSTALLS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            .or_insert(install)
            .clone())
    }

    /// Identity of every evidence string `verify_and_install_uncached` reads.
    ///
    /// As for [`Self::authority_evidence_key`], equal addresses and lengths of
    /// immutable `'static` text mean equal bytes.
    fn install_evidence_key(&self) -> InstallEvidenceKey {
        let identity = |text: &'static str| Some((text.as_ptr() as usize, text.len()));
        let [authority, declared, scope, profile] = self.authority_evidence_key();
        [
            identity(self.semantic_fingerprint_json),
            identity(self.projection_fingerprint_json),
            identity(self.runtime_projection_json),
            authority,
            declared,
            scope,
            profile,
        ]
    }

    fn verify_and_install_uncached(&self) -> Result<VerifiedInstall> {
        #[cfg(test)]
        PROJECTION_VERIFICATIONS.with(|count| count.set(count.get() + 1));
        let authority_backed = self.schema_authority_json.is_some();
        // The detached semantic-fingerprint string is canonical evidence slot
        // zero. Empty bytes are the generated Rust install boundary's only
        // representable absence; every nonempty shape remains merely present
        // until the binding-neutral rejection classifier sees the failure.
        let semantic_fingerprint_presence = if self.semantic_fingerprint_json.is_empty() {
            SdkProjectionEvidenceSlotPresence::Absent
        } else {
            SdkProjectionEvidenceSlotPresence::Present
        };
        let authority = self.verify_embedded_authority().map_err(|error| {
            classify_admission_error(authority_backed, semantic_fingerprint_presence, error)
        })?;
        let mut projection = type_bridge_orm::InstalledRuntimeProjection::from_verified_rust_json(
            self.runtime_projection_json.as_bytes(),
            self.semantic_fingerprint_json.as_bytes(),
            self.projection_fingerprint_json.as_bytes(),
        )
        .map_err(|err| {
            classify_admission_error(
                authority_backed,
                semantic_fingerprint_presence,
                Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                    Vec::new(),
                    err.to_string(),
                    Some(Box::new(err)),
                ),
            )
        })?;
        if let Some(authority) = authority.as_ref() {
            projection = projection.with_schema_authority(authority);
        }
        let successor =
            authority_backed || projection_uses_ordered_collections(projection.projection());
        if authority.as_ref().is_some_and(|authority| {
            authority.resolved_schema().semantic_fingerprint()
                != projection.projection().semantic_fingerprint()
        }) {
            return Err(classify_admission_error(
                successor,
                semantic_fingerprint_presence,
                authority_error(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
                    "generated schema authority does not match the installed runtime projection",
                ),
            ));
        }
        verify_rust_projection_evidence(&projection, authority.as_deref()).map_err(|error| {
            classify_admission_error(successor, semantic_fingerprint_presence, error)
        })?;
        Ok((Arc::new(projection), authority))
    }

    /// The package's verified compiled authority, verified once per package.
    ///
    /// Only a successful verification is cached. A package whose evidence
    /// fails verification re-verifies on every call and so fails every call
    /// with the same error.
    fn verify_embedded_authority(&self) -> Result<Option<Arc<VerifiedSchemaAuthority>>> {
        let key = self.authority_evidence_key();
        let cached = VERIFIED_AUTHORITIES
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        if let Some(authority) = cached {
            return Ok(Some(authority));
        }
        // Verify outside the lock; a concurrent first use verifies twice and
        // keeps whichever result lands first, both being identical.
        let Some(authority) = self.verify_embedded_authority_uncached()? else {
            return Ok(None);
        };
        let authority = VERIFIED_AUTHORITIES
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            .or_insert_with(|| Arc::new(authority))
            .clone();
        Ok(Some(authority))
    }

    /// Identity of the evidence `verify_embedded_authority_uncached` reads.
    ///
    /// The evidence is immutable `'static` text, so equal addresses and
    /// lengths mean equal bytes and an equal verification result. A
    /// byte-identical copy at another address only verifies once more.
    fn authority_evidence_key(&self) -> AuthorityEvidenceKey {
        let identity =
            |text: Option<&'static str>| text.map(|text| (text.as_ptr() as usize, text.len()));
        [
            identity(self.schema_authority_json),
            identity(self.declared_schema_json),
            identity(self.managed_scope_id),
            identity(self.semantic_profile_id),
        ]
    }

    fn verify_embedded_authority_uncached(&self) -> Result<Option<VerifiedSchemaAuthority>> {
        let parts = (
            self.schema_authority_json,
            self.declared_schema_json,
            self.managed_scope_id,
            self.semantic_profile_id,
        );
        let (Some(envelope), Some(declared), Some(scope), Some(profile)) = parts else {
            if parts.0.is_none() && parts.2.is_none() && parts.3.is_none() {
                return Ok(None);
            }
            return Err(authority_error(
                ErrorCode::SCHEMA_AUTHORITY_REQUIRED,
                "generated schema package contains incomplete compiled authority evidence",
            ));
        };
        #[cfg(test)]
        AUTHORITY_VERIFICATIONS.with(|count| count.set(count.get() + 1));
        if envelope.len() > MAX_SCHEMA_AUTHORITY_BYTES {
            return Err(authority_error(
                ErrorCode::SCHEMA_AUTHORITY_REQUIRED,
                "generated schema authority exceeds the canonical byte ceiling",
            ));
        }
        let authority = decode_schema_authority(
            envelope.as_bytes(),
            &schema_authority_capability_vocabulary(),
        )
        .map_err(|error| {
            Error::coded(
                ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                Vec::new(),
                format!(
                    "generated schema package contains invalid compiled authority ({:?})",
                    error.code()
                ),
                Some(Box::new(error)),
            )
        })?;
        let reconstructed_declared =
            encode_declared_schema(authority.declared_schema()).map_err(|error| {
                Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                    Vec::new(),
                    "generated schema authority declaration cannot be reconstructed",
                    Some(Box::new(error)),
                )
            })?;
        if reconstructed_declared != declared.as_bytes()
            || authority.managed_scope().id().as_str() != scope
            || authority.semantic_profile().id().as_str() != profile
        {
            return Err(authority_error(
                ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
                "generated schema authority disagrees with its extracted query evidence",
            ));
        }
        Ok(Some(authority))
    }
}

fn verify_rust_projection_evidence(
    installed: &type_bridge_orm::InstalledRuntimeProjection,
    authority: Option<&VerifiedSchemaAuthority>,
) -> Result<()> {
    let projection = installed.projection();
    let emitter = RustEmitter::new();
    if projection.config().rust_naming_policy() != ProjectionConfig::rust().rust_naming_policy()
        || projection.config().rust_create_policy() != ProjectionConfig::rust().rust_create_policy()
    {
        return Err(authority_error(
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
            "generated Rust schema package does not match the exact shipped projection configuration",
        ));
    }
    if let Some(authority) = authority {
        return type_bridge_schema_codegen::verify_projection_evidence(authority, projection)
            .map_err(|error| Error::coded(ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH, Vec::new(), "generated Rust schema package does not match compiled schema authority and exact shipped emitter evidence" , Some(Box::new(error))));
    }

    if projection_uses_ordered_collections(projection) {
        return Err(authority_error(
            ErrorCode::SCHEMA_AUTHORITY_REQUIRED,
            "ordered Rust schema packages require compiled schema authority",
        ));
    }
    let resources = emitter.code_resources().map_err(|error| {
        Error::coded(
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
            Vec::new(),
            "legacy Rust schema package resource evidence cannot be reconstructed",
            Some(Box::new(error)),
        )
    })?;
    if projection.generator_handlers() != emitter.generator_handlers()
        || projection.code_resources() != resources
    {
        return Err(authority_error(
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
            "legacy Rust schema package does not match the exact shipped handler and resource evidence",
        ));
    }

    Ok(())
}

fn projection_uses_ordered_collections(projection: &RuntimeProjection) -> bool {
    projection.models().values().any(|model| {
        model
            .query_tokens()
            .fields()
            .values()
            .any(|field| !field.multiplicity().collection_mode().is_unordered())
            || model
                .query_tokens()
                .roles()
                .values()
                .any(|role| !role.multiplicity().collection_mode().is_unordered())
    })
}

fn authority_error(code: ErrorCode, message: &'static str) -> Error {
    Error::coded(code, Vec::new(), message, None)
}

fn projection_evidence_error(presence: SdkProjectionEvidenceSlotPresence) -> Error {
    Error::projection_evidence_rejection(presence)
}

fn classify_admission_error(
    successor: bool,
    semantic_fingerprint_presence: SdkProjectionEvidenceSlotPresence,
    error: Error,
) -> Error {
    if successor {
        projection_evidence_error(semantic_fingerprint_presence)
    } else {
        error
    }
}

/// A schema authority verified from its canonical bytes and fingerprint,
/// without a generated package: the bytes a proxy serves at
/// `GET /v3/authority` (see
/// [`ProxyDatabase::schema_authority`](crate::ProxyDatabase::schema_authority))
/// or a package embeds.
///
/// Plans decoded under it with [`Plan::decode`](crate::plan::Plan::decode)
/// carry the same managed semantics as plans built under the package that
/// embeds the same bytes.
#[derive(Clone)]
pub struct SchemaAuthority {
    verified: Arc<VerifiedSchemaAuthority>,
    fingerprint: String,
}

impl std::fmt::Debug for SchemaAuthority {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SchemaAuthority")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl SchemaAuthority {
    /// Decode canonical schema-authority `bytes` and verify they are the
    /// ones `fingerprint` (64 lowercase hexadecimal characters) names.
    ///
    /// # Errors
    ///
    /// Returns `schema_authority_fingerprint_invalid` for a malformed
    /// fingerprint, the authority decode error, or
    /// `schema_authority_fingerprint_mismatch` when the bytes are not the
    /// ones `fingerprint` names.
    pub fn from_bytes(bytes: &[u8], fingerprint: &str) -> Result<Self> {
        let verified = type_bridge_orm::plan_authority::verify_schema_authority(bytes, fingerprint)
            .map_err(Error::from_contract_diagnostic)?;
        Ok(Self {
            verified: Arc::new(verified),
            fingerprint: fingerprint.to_owned(),
        })
    }

    /// The 64-hex authority fingerprint embedded in the canonical bytes this
    /// authority was verified from.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The managed scope the authority binds.
    #[must_use]
    pub fn managed_scope(&self) -> &str {
        self.verified.managed_scope().id().as_str()
    }

    /// The semantic profile the authority binds.
    #[must_use]
    pub fn semantic_profile(&self) -> &str {
        self.verified.semantic_profile().id().as_str()
    }

    /// The canonical declared-schema bytes plans validate against.
    ///
    /// # Errors
    ///
    /// Returns the declared-schema encoding error.
    pub fn declared_schema_bytes(&self) -> Result<Vec<u8>> {
        encode_declared_schema(self.verified.declared_schema())
            .map_err(Error::from_contract_diagnostic)
    }

    pub(crate) fn verified(&self) -> &VerifiedSchemaAuthority {
        &self.verified
    }
}

#[cfg(test)]
#[path = "../../../../tests/support/duplicate_effect_history.rs"]
mod duplicate_effect_history;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use type_bridge_contract::codec::to_canonical_json;
    use type_bridge_contract::error_code::ErrorCategory;
    use type_bridge_contract::fingerprint::{
        CanonicalizationVersion, Fingerprint, FingerprintDomain, SemanticProfileId,
    };
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig};
    use type_bridge_contract::schema::{DocumentId, encode_declared_schema};
    use type_bridge_contract::sdk_diagnostic::{
        SdkDiagnosticDetailValue, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    };
    use type_bridge_schema::{
        ManagedDeltaContext, SCHEMA_AUTHORITY_FINGERPRINT_CANONICALIZATION,
        SCHEMA_AUTHORITY_FINGERPRINT_DOMAIN, SchemaDocumentSet, build_schema_authority,
        encode_schema_authority, normalize_documents, project, resolve,
    };
    use type_bridge_schema_codegen::{PythonEmitter, RustEmitter};
    use type_bridge_schema_migration::{
        MigrationHistoryGraph, VerifiedMigrationHistoryBundle,
        encode_verified_migration_history_bundle,
    };

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    struct TestSchema;
    impl sealed::Sealed for TestSchema {}
    impl Schema for TestSchema {}

    fn leak(bytes: Vec<u8>) -> &'static str {
        Box::leak(String::from_utf8(bytes).unwrap().into_boxed_str())
    }

    fn generated_package(source: &str, scope: &str) -> SchemaPackage<TestSchema> {
        package_with_evidence(source, scope, None, None)
    }

    fn package_with_evidence(
        source: &str,
        scope: &str,
        handlers: Option<Vec<type_bridge_contract::projection::ProjectionHandler>>,
        resources: Option<Vec<type_bridge_contract::projection::CodeResourceDigest>>,
    ) -> SchemaPackage<TestSchema> {
        let documents =
            SchemaDocumentSet::parse([(DocumentId::new("authority-test.yaml").unwrap(), source)])
                .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let authority = build_schema_authority(
            &declared,
            declared.required_capabilities(),
            &ManagedDeltaContext::new(
                ManagedScopeId::new(scope).unwrap(),
                profile,
                schema_authority_capability_vocabulary(),
            ),
        )
        .unwrap();
        let emitter = RustEmitter::new();
        let handlers = handlers.unwrap_or_else(|| emitter.generator_handlers_for(&resolved));
        let resources = resources.unwrap_or_else(|| emitter.code_resources_for(&resolved).unwrap());
        let projection = project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &handlers,
            &resources,
        )
        .unwrap();
        SchemaPackage::new_with_authority(
            leak(to_canonical_json(projection.semantic_fingerprint()).unwrap()),
            leak(to_canonical_json(projection.projection_fingerprint()).unwrap()),
            leak(to_canonical_json(&projection).unwrap()),
            leak(encode_schema_authority(&authority)),
            leak(encode_declared_schema(&declared).unwrap()),
            Box::leak(scope.to_owned().into_boxed_str()),
            "typedb-3.13.6/v1",
        )
    }

    fn without_authority(package: SchemaPackage<TestSchema>) -> SchemaPackage<TestSchema> {
        SchemaPackage::new(
            package.semantic_fingerprint_json,
            package.projection_fingerprint_json,
            package.runtime_projection_json,
        )
    }

    fn with_runtime_projection(
        package: SchemaPackage<TestSchema>,
        runtime_projection_json: &'static str,
    ) -> SchemaPackage<TestSchema> {
        SchemaPackage::new_with_authority(
            package.semantic_fingerprint_json,
            package.projection_fingerprint_json,
            runtime_projection_json,
            package.schema_authority_json.unwrap(),
            package.declared_schema_json.unwrap(),
            package.managed_scope_id.unwrap(),
            package.semantic_profile_id.unwrap(),
        )
    }

    fn with_envelope(
        package: SchemaPackage<TestSchema>,
        envelope: &'static str,
    ) -> SchemaPackage<TestSchema> {
        SchemaPackage::new_with_authority(
            package.semantic_fingerprint_json,
            package.projection_fingerprint_json,
            package.runtime_projection_json,
            envelope,
            package.declared_schema_json.unwrap(),
            package.managed_scope_id.unwrap(),
            package.semantic_profile_id.unwrap(),
        )
    }

    fn with_semantic_fingerprint(
        package: SchemaPackage<TestSchema>,
        semantic_fingerprint_json: &'static str,
    ) -> SchemaPackage<TestSchema> {
        SchemaPackage::new_with_authority(
            semantic_fingerprint_json,
            package.projection_fingerprint_json,
            package.runtime_projection_json,
            package.schema_authority_json.unwrap(),
            package.declared_schema_json.unwrap(),
            package.managed_scope_id.unwrap(),
            package.semantic_profile_id.unwrap(),
        )
    }

    fn canonical(value: &Value) -> &'static str {
        leak(to_canonical_json(value).unwrap())
    }

    #[test]
    fn preview_apply_refuses_an_input_and_the_join_that_copies_it() {
        use duplicate_effect_history::{MODEL, history, id};
        let scope = "rust-migration-catalog";
        let package = generated_package(MODEL, scope);
        let context = ManagedDeltaContext::new(
            ManagedScopeId::new(scope).unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            type_bridge_schema_migration::migration_runtime_capability_vocabulary().unwrap(),
        );
        let bundle =
            VerifiedMigrationHistoryBundle::from_graph(&history(&context, &["x"], ["seed"; 3]))
                .unwrap();
        let catalog = package
            .open_migration_catalog(&encode_verified_migration_history_bundle(&bundle).unwrap())
            .unwrap();
        let error = catalog
            .preview_apply([], Some(vec![id("0002_team"), id("0003_x")]))
            .unwrap_err();
        assert_eq!(error.code(), ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT);
    }

    #[test]
    fn authority_backed_package_opens_and_fences_generated_migration_catalogs_offline() {
        let package = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-migration-catalog",
        );
        let graph = MigrationHistoryGraph::from_verified(std::iter::empty::<
            type_bridge_schema_migration::VerifiedSchemaMigrationManifest,
        >())
        .unwrap();
        let bundle = VerifiedMigrationHistoryBundle::from_graph(&graph).unwrap();
        let bytes = encode_verified_migration_history_bundle(&bundle).unwrap();
        let catalog = package
            .open_migration_catalog(&bytes)
            .expect("verified generated bundle opens without provider I/O");
        assert!(catalog.is_empty());
        assert_eq!(catalog.fingerprint(), bundle.fingerprint());
        let preview = catalog
            .preview_apply(Vec::new(), None)
            .expect("empty generated catalog previews without provider I/O");
        assert!(preview.is_apply());
        assert!(preview.is_empty());
        assert!(!preview.execution_authorized());
        let approvals = preview
            .approval_builder()
            .finish()
            .expect("empty exact approval set freezes");
        assert!(approvals.is_empty());
        let executable = preview
            .authorize(&approvals)
            .expect("fresh plan is authorized from the exact preview owner");
        assert!(executable.execution_authorized());
        let foreign_preview = catalog.preview_apply(Vec::new(), None).unwrap();
        let mismatch = foreign_preview
            .authorize(&approvals)
            .expect_err("approval owner mismatch rejects");
        assert_eq!(
            mismatch.code(),
            crate::ErrorCode::MIGRATION_APPROVAL_PLAN_MISMATCH
        );

        let mut tampered: Value = serde_json::from_slice(&bytes).unwrap();
        tampered["format"] = Value::String("foreign.history/v1".to_owned());
        let tampered = to_canonical_json(&tampered).unwrap();
        let error = package
            .open_migration_catalog(&tampered)
            .expect_err("foreign bundle rejects before provider I/O");
        assert_eq!(
            error.category(),
            crate::ErrorCategory::InvalidContract,
            "{error:?}"
        );
    }

    fn resign(value: &mut Value) {
        let content = to_canonical_json(&value["content"]).unwrap();
        let fingerprint = Fingerprint::compute(
            FingerprintDomain::new(SCHEMA_AUTHORITY_FINGERPRINT_DOMAIN).unwrap(),
            CanonicalizationVersion::new(SCHEMA_AUTHORITY_FINGERPRINT_CANONICALIZATION).unwrap(),
            None,
            &content,
        );
        value["authority_fingerprint"] = serde_json::to_value(fingerprint).unwrap();
    }

    fn assert_projection_evidence_mismatch(error: &Error) {
        assert_eq!(error.category(), crate::ErrorCategory::Integrity);
        assert_eq!(error.code(), "projection_evidence_mismatch");
        assert_eq!(
            error.message(),
            "Generated projection evidence does not match the verified schema package",
        );
        assert!(matches!(
            error
                .path(),
            [crate::ErrorPathSegment::Argument(name)] if name == "projection_evidence"
        ));
        assert!(error.details().is_empty());

        let diagnostic = std::error::Error::source(error)
            .and_then(|source| source.downcast_ref::<SdkExecutionDiagnostic>())
            .expect("the public Rust error retains the common SDK diagnostic");
        assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
        assert!(matches!(
            diagnostic.path(),
            [SdkDiagnosticPathSegment::Argument(name)]
                if name.as_str() == "projection_evidence"
        ));
        assert!(diagnostic.details().is_empty());
    }

    fn assert_missing_semantic_fingerprint(error: &Error) {
        assert_eq!(error.category(), crate::ErrorCategory::Integrity);
        assert_eq!(error.code(), "projection_evidence_mismatch");
        assert!(matches!(
            error
                .path(),
            [
                crate::ErrorPathSegment::Argument(argument),
                crate::ErrorPathSegment::Index(0),
                crate::ErrorPathSegment::ContractIdentity(identity),
            ] if argument == "projection_evidence"
                && identity == "semantic_schema_fingerprint"
        ));
        assert_eq!(
            error.details(),
            &std::collections::BTreeMap::from([
                (
                    "actual_occurrence_count".to_owned(),
                    crate::ErrorDetail::Long(0),
                ),
                (
                    "expected_occurrence_count".to_owned(),
                    crate::ErrorDetail::Long(1),
                ),
                (
                    "foreign_package".to_owned(),
                    crate::ErrorDetail::Boolean(false),
                ),
            ]),
        );

        let diagnostic = std::error::Error::source(error)
            .and_then(|source| source.downcast_ref::<SdkExecutionDiagnostic>())
            .expect("the Rust error retains the exact common SDK diagnostic");
        assert!(matches!(
            diagnostic.path(),
            [
                SdkDiagnosticPathSegment::Argument(argument),
                SdkDiagnosticPathSegment::Index(0),
                SdkDiagnosticPathSegment::ContractIdentity(identity),
            ] if argument.as_str() == "projection_evidence"
                && identity.as_str() == "semantic_schema_fingerprint"
        ));
        assert_eq!(
            diagnostic
                .details()
                .iter()
                .map(|(name, value)| (name.as_str(), value))
                .collect::<Vec<_>>(),
            vec![
                (
                    "actual_occurrence_count",
                    &SdkDiagnosticDetailValue::Count(0),
                ),
                (
                    "expected_occurrence_count",
                    &SdkDiagnosticDetailValue::Count(1),
                ),
                ("foreign_package", &SdkDiagnosticDetailValue::Boolean(false),),
            ],
        );
    }

    #[test]
    fn compiled_authority_is_fully_verified_and_bound_to_projection() {
        let package = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-authority-test",
        );
        let (projection, authority) = package.verify_and_install_with_authority().unwrap();
        let authority = authority.expect("generated package has compiled authority");
        assert_eq!(
            projection.projection().semantic_fingerprint(),
            authority.resolved_schema().semantic_fingerprint(),
        );

        let foreign = generated_package(
            "format: typebridge.schema/v2\nentities:\n  organization: {}\n",
            "rust-authority-test",
        );
        let mismatched: SchemaPackage<TestSchema> = SchemaPackage::new_with_authority(
            package.semantic_fingerprint_json,
            package.projection_fingerprint_json,
            package.runtime_projection_json,
            foreign.schema_authority_json.unwrap(),
            foreign.declared_schema_json.unwrap(),
            foreign.managed_scope_id.unwrap(),
            foreign.semantic_profile_id.unwrap(),
        );
        let error = mismatched
            .verify()
            .expect_err("foreign semantic authority must not bind to the projection");
        assert_projection_evidence_mismatch(&error);
    }

    #[test]
    fn ordered_package_requires_exact_successor_handler_and_compiled_authority() {
        const ORDERED: &str = "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      tag:\n        card: 1\n        ordered: true\n        distinct: true\n";

        let valid = generated_package(ORDERED, "rust-ordered-evidence");
        let installed = valid.verify_and_install().unwrap();
        assert_eq!(
            installed.projection().generator_handlers(),
            [type_bridge_contract::projection::ProjectionHandler::rust_v2()],
        );
        let resource_ids = installed
            .projection()
            .code_resources()
            .iter()
            .map(|resource| resource.id().as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            resource_ids,
            [
                "typebridge.generator.rust.cargo-toml",
                "typebridge.generator.rust.runtime-source",
            ],
        );
        assert_ne!(
            installed.projection().code_resources(),
            RustEmitter::new().code_resources().unwrap(),
            "the ordered package must carry the successor runtime-resource digest",
        );

        let legacy = package_with_evidence(
            ORDERED,
            "rust-ordered-evidence",
            Some(vec![
                type_bridge_contract::projection::ProjectionHandler::rust_v1(),
            ]),
            Some(RustEmitter::new().code_resources().unwrap()),
        );
        let error = legacy
            .verify()
            .expect_err("an ordered package cannot claim the legacy Rust ledger");
        assert_projection_evidence_mismatch(&error);

        let authorityless = without_authority(valid);
        let error = authorityless
            .verify()
            .expect_err("ordered packages require reconstructable schema authority");
        assert_projection_evidence_mismatch(&error);

        let diagnostic = authorityless
            .generated_projection_validator()
            .err()
            .expect("ordered successor validation must reject the detached package");
        assert_eq!(diagnostic.code(), "projection_evidence_mismatch");
        assert_eq!(diagnostic.field(), "projection_evidence");
    }

    #[test]
    fn package_rejects_missing_forged_and_foreign_resource_evidence() {
        const UNORDERED: &str = "format: typebridge.schema/v2\nentities:\n  person: {}\n";
        const ORDERED: &str = "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      tag:\n        card: 1\n        ordered: true\n";

        let missing = package_with_evidence(
            ORDERED,
            "rust-resource-evidence",
            Some(vec![
                type_bridge_contract::projection::ProjectionHandler::rust_v2(),
            ]),
            Some(Vec::new()),
        );
        let error = missing
            .verify()
            .expect_err("ordered resource evidence is mandatory");
        assert_projection_evidence_mismatch(&error);

        let emitter = RustEmitter::new();
        let documents =
            SchemaDocumentSet::parse([(DocumentId::new("forged-resource.yaml").unwrap(), ORDERED)])
                .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let mut forged_resources = emitter.code_resources_for(&resolved).unwrap();
        let first_id = forged_resources[0].id().as_str().to_owned();
        forged_resources[0] = type_bridge_contract::projection::CodeResourceDigest::from_bytes(
            first_id,
            b"forged Rust emitter resource",
        )
        .unwrap();
        let forged = package_with_evidence(
            ORDERED,
            "rust-resource-evidence",
            Some(emitter.generator_handlers_for(&resolved)),
            Some(forged_resources),
        );
        let error = forged
            .verify()
            .expect_err("self-consistent forged resource evidence must reject");
        assert_projection_evidence_mismatch(&error);

        let foreign_resources = type_bridge_schema_codegen::PythonEmitter::new()
            .code_resources_for(&resolved)
            .unwrap();
        let foreign = package_with_evidence(
            ORDERED,
            "rust-resource-evidence",
            Some(emitter.generator_handlers_for(&resolved)),
            Some(foreign_resources),
        );
        let error = foreign
            .verify()
            .expect_err("foreign binding resource evidence must reject");
        assert_projection_evidence_mismatch(&error);

        let valid_legacy = generated_package(UNORDERED, "rust-resource-evidence");
        let installed_legacy = valid_legacy.verify_and_install().unwrap();
        assert_eq!(
            installed_legacy.projection().generator_handlers(),
            [type_bridge_contract::projection::ProjectionHandler::rust_v1()],
        );
        assert_eq!(
            installed_legacy.projection().code_resources(),
            RustEmitter::new().code_resources().unwrap(),
        );
        assert!(without_authority(valid_legacy).verify().is_ok());
    }

    #[test]
    fn successor_admission_classifies_only_absent_detached_semantic_fingerprint() {
        let package = generated_package(
            "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      tag:\n        card: 1\n        ordered: true\n",
            "rust-missing-semantic-evidence",
        );
        let malformed = with_semantic_fingerprint(package, "{")
            .verify()
            .expect_err("nonempty malformed semantic evidence must reject");
        assert_projection_evidence_mismatch(&malformed);

        let error = with_semantic_fingerprint(package, "")
            .verify()
            .expect_err("an absent detached semantic fingerprint must reject");
        assert_missing_semantic_fingerprint(&error);
    }

    #[test]
    fn package_rejects_stale_and_reordered_evidence() {
        const UNORDERED: &str = "format: typebridge.schema/v2\nentities:\n  person: {}\n";
        const ORDERED: &str = "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      tag:\n        card: 1\n        ordered: true\n";

        let emitter = RustEmitter::new();
        let ordered_documents =
            SchemaDocumentSet::parse([(DocumentId::new("stale-resource.yaml").unwrap(), ORDERED)])
                .unwrap();
        let ordered_declared = normalize_documents(&ordered_documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let ordered_resolved = resolve(&ordered_declared, &profile).unwrap();
        let stale_successor = package_with_evidence(
            UNORDERED,
            "rust-stale-evidence",
            Some(emitter.generator_handlers_for(&ordered_resolved)),
            Some(emitter.code_resources_for(&ordered_resolved).unwrap()),
        );
        let error = stale_successor
            .verify()
            .expect_err("an unordered package cannot claim successor evidence");
        assert_projection_evidence_mismatch(&error);

        let ordered = generated_package(ORDERED, "rust-reordered-evidence");
        let mut runtime: Value = serde_json::from_str(ordered.runtime_projection_json).unwrap();
        runtime["code_resources"]
            .as_array_mut()
            .expect("runtime projection has a resource ledger")
            .swap(0, 1);
        let reordered = with_runtime_projection(ordered, canonical(&runtime));
        let error = reordered
            .verify()
            .expect_err("resource ledger wire order is canonical and cannot be changed");
        assert_projection_evidence_mismatch(&error);
    }

    #[test]
    fn authority_backed_admission_normalizes_malformed_extra_and_duplicate_evidence() {
        const ORDERED: &str = "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      tag:\n        card: 1\n        ordered: true\n";
        let package = generated_package(ORDERED, "rust-malformed-evidence");

        let malformed = with_envelope(package, "{")
            .verify()
            .expect_err("malformed authority evidence must reject");
        assert_projection_evidence_mismatch(&malformed);

        let runtime: Value = serde_json::from_str(package.runtime_projection_json).unwrap();
        let resource = runtime["code_resources"]
            .as_array()
            .and_then(|resources| resources.first())
            .cloned()
            .expect("successor projection carries resource evidence");

        let mut duplicate_runtime = runtime.clone();
        duplicate_runtime["code_resources"]
            .as_array_mut()
            .unwrap()
            .push(resource.clone());
        let duplicate = with_runtime_projection(package, canonical(&duplicate_runtime))
            .verify()
            .expect_err("duplicate resource evidence must reject");
        assert_projection_evidence_mismatch(&duplicate);

        let mut extra_resource = resource;
        extra_resource["id"] = Value::String("typebridge.generator.rust.zzz-extra".into());
        let mut extra_runtime = runtime;
        extra_runtime["code_resources"]
            .as_array_mut()
            .unwrap()
            .push(extra_resource);
        let extra = with_runtime_projection(package, canonical(&extra_runtime))
            .verify()
            .expect_err("extra resource evidence must reject");
        assert_projection_evidence_mismatch(&extra);
    }

    #[test]
    fn compiled_authority_rejects_missing_and_stale_outer_fingerprints() {
        let package = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-authority-test",
        );
        let original: Value = serde_json::from_str(package.schema_authority_json.unwrap()).unwrap();

        let mut missing = original.clone();
        missing
            .as_object_mut()
            .unwrap()
            .remove("authority_fingerprint");
        let error = with_envelope(package, canonical(&missing))
            .verify()
            .expect_err("missing authority fingerprint must reject");
        assert_projection_evidence_mismatch(&error);

        let mut stale = original;
        stale["authority_fingerprint"]["digest"] = "0".repeat(64).into();
        let error = with_envelope(package, canonical(&stale))
            .verify()
            .expect_err("stale authority fingerprint must reject");
        assert_projection_evidence_mismatch(&error);
    }

    #[test]
    fn compiled_authority_reconstructs_managed_state_and_rejects_unsupported_claims() {
        let package = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-authority-test",
        );
        let original: Value = serde_json::from_str(package.schema_authority_json.unwrap()).unwrap();

        let mut managed = original.clone();
        managed["content"]["managed_state"]["declared_identity"]["digest"] = "0".repeat(64).into();
        resign(&mut managed);
        let error = with_envelope(package, canonical(&managed))
            .verify()
            .expect_err("detached managed-state evidence must reject");
        assert_projection_evidence_mismatch(&error);

        let mut capabilities = original.clone();
        capabilities["content"]["required_capabilities"] =
            Value::Array(vec![Value::String("unsupported.runtime".into())]);
        resign(&mut capabilities);
        let error = with_envelope(package, canonical(&capabilities))
            .verify()
            .expect_err("unsupported artifact capability must fail closed");
        assert_projection_evidence_mismatch(&error);

        let mut version = original;
        version["content"]["authority_version"] =
            Value::String("typebridge.schema-authority/v2".into());
        resign(&mut version);
        let error = with_envelope(package, canonical(&version))
            .verify()
            .expect_err("unsupported artifact version must fail closed");
        assert_projection_evidence_mismatch(&error);
    }

    #[test]
    fn compiled_authority_rejects_oversize_and_detached_evidence() {
        let package = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-authority-test",
        );
        let oversized = Box::leak(" ".repeat(MAX_SCHEMA_AUTHORITY_BYTES + 1).into_boxed_str());
        let error = with_envelope(package, oversized)
            .verify()
            .expect_err("oversize authority must fail before parsing");
        assert_projection_evidence_mismatch(&error);

        let detached: SchemaPackage<TestSchema> = SchemaPackage::new_with_authority(
            package.semantic_fingerprint_json,
            package.projection_fingerprint_json,
            package.runtime_projection_json,
            package.schema_authority_json.unwrap(),
            package.declared_schema_json.unwrap(),
            "other-scope",
            package.semantic_profile_id.unwrap(),
        );
        let error = detached
            .verify()
            .expect_err("detached scope must not override compiled authority");
        assert_projection_evidence_mismatch(&error);
    }

    #[test]
    fn schema_package_fingerprint_verification() {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("test.yaml").unwrap(),
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
        )])
        .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let emitter = RustEmitter::new();
        let resources = emitter.code_resources().unwrap();
        let projection = project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &emitter.generator_handlers(),
            &resources,
        )
        .unwrap();

        let semantic_json =
            String::from_utf8(to_canonical_json(projection.semantic_fingerprint()).unwrap())
                .unwrap();
        let projection_json =
            String::from_utf8(to_canonical_json(projection.projection_fingerprint()).unwrap())
                .unwrap();
        let runtime_json = String::from_utf8(to_canonical_json(&projection).unwrap()).unwrap();

        let semantic_ref: &'static str = Box::leak(semantic_json.into_boxed_str());
        let projection_ref: &'static str = Box::leak(projection_json.into_boxed_str());
        let runtime_ref: &'static str = Box::leak(runtime_json.into_boxed_str());

        let valid_package: SchemaPackage<TestSchema> =
            SchemaPackage::new(semantic_ref, projection_ref, runtime_ref);
        assert!(valid_package.verify().is_ok());

        let tampered_package: SchemaPackage<TestSchema> =
            SchemaPackage::new(semantic_ref, r#""rust/v1-tampered""#, runtime_ref);
        match tampered_package.verify() {
            Err(err) => {
                use std::error::Error as _;
                assert_eq!(err.category(), crate::ErrorCategory::InvalidContract);
                assert_eq!(
                    err.code(),
                    crate::ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID
                );
                assert!(err.source().is_some());
            }
            Ok(_) => panic!("tampered schema package must fail verification"),
        }
    }

    #[test]
    fn rejects_non_rust_target_projection() {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("test.yaml").unwrap(),
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
        )])
        .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let py_emitter = PythonEmitter::new();
        let py_resources = py_emitter.code_resources().unwrap();
        let py_projection = project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &py_emitter.generator_handlers(),
            &py_resources,
        )
        .unwrap();

        let semantic_json =
            String::from_utf8(to_canonical_json(py_projection.semantic_fingerprint()).unwrap())
                .unwrap();
        let projection_json =
            String::from_utf8(to_canonical_json(py_projection.projection_fingerprint()).unwrap())
                .unwrap();
        let runtime_json = String::from_utf8(to_canonical_json(&py_projection).unwrap()).unwrap();

        let semantic_ref: &'static str = Box::leak(semantic_json.into_boxed_str());
        let projection_ref: &'static str = Box::leak(projection_json.into_boxed_str());
        let runtime_ref: &'static str = Box::leak(runtime_json.into_boxed_str());

        let py_package: SchemaPackage<TestSchema> =
            SchemaPackage::new(semantic_ref, projection_ref, runtime_ref);
        let err = py_package.verify().unwrap_err();
        assert_eq!(
            err.code(),
            crate::ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID
        );
        assert!(err.to_string().contains("target mismatch") || err.to_string().contains("Rust"));
    }

    #[test]
    fn each_package_verifies_its_projection_once_and_packages_stay_distinct() {
        let verifications = || PROJECTION_VERIFICATIONS.with(std::cell::Cell::get);
        let person = generated_package(
            "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            "rust-install-cache-person",
        );
        let animal = generated_package(
            "format: typebridge.schema/v2\nentities:\n  animal: {}\n",
            "rust-install-cache-animal",
        );

        let start = verifications();
        let (person_first, _) = person.verify_and_install_with_authority().unwrap();
        let (person_second, _) = person.verify_and_install_with_authority().unwrap();
        // A copy shares the evidence, so it shares the verification.
        let copy = person;
        let (person_copy, _) = copy.verify_and_install_with_authority().unwrap();
        assert_eq!(verifications() - start, 1);
        assert!(Arc::ptr_eq(&person_first, &person_second));
        assert!(Arc::ptr_eq(&person_first, &person_copy));

        let (animal_install, animal_authority) =
            animal.verify_and_install_with_authority().unwrap();
        animal.verify_and_install_with_authority().unwrap();
        assert_eq!(verifications() - start, 2);
        assert!(!Arc::ptr_eq(&person_first, &animal_install));
        let labels = |installed: &type_bridge_orm::InstalledRuntimeProjection| {
            installed
                .projection()
                .models()
                .keys()
                .map(|id| id.label().as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&person_first), ["person"]);
        assert_eq!(labels(&animal_install), ["animal"]);
        assert_eq!(
            animal_authority.unwrap().managed_scope().id().as_str(),
            "rust-install-cache-animal"
        );

        // The same projection without authority is a different package.
        let (bare, bare_authority) = without_authority(person)
            .verify_and_install_with_authority()
            .unwrap();
        assert_eq!(verifications() - start, 3);
        assert!(bare_authority.is_none());
        assert!(!Arc::ptr_eq(&person_first, &bare));
    }

    /// Ada's stored record breaks her nickname's regex: decoding it answers
    /// the projection's refusal, as every SDK does, not a codec failure. A
    /// record the codec cannot read stays the codec's failure.
    #[test]
    fn a_refused_record_answers_the_projection_refusal() {
        use crate::ErrorDetail;
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage;

        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let refusal = SdkExecutionDiagnostic::new(
            ErrorCode::REGEX_CONSTRAINT_VIOLATION,
            SdkDiagnosticMessage::new("regex").unwrap(),
        )
        .try_at(SdkDiagnosticPathSegment::Type(person))
        .unwrap()
        .stored_value();
        let error = canonical_codec_error(refusal.into());
        assert_eq!(error.code(), ErrorCode::STORED_VALUE_CONSTRAINT_VIOLATION);
        assert_eq!(error.category(), ErrorCategory::Integrity);
        assert_eq!(
            error.details().get("rule"),
            Some(&ErrorDetail::Text("regex_constraint_violation".into()))
        );
        assert_eq!(error.path().len(), 1);

        let malformed = canonical_codec_error(
            type_bridge_contract::diagnostic::Diagnostic::new(
                ErrorCode::PROJECTED_CODEC_FIELD_SET_MISMATCH,
                "record fields do not exactly cover the installed projection",
            )
            .into(),
        );
        assert_eq!(
            malformed.code(),
            ErrorCode::CANONICAL_PROJECTED_CODEC_FAILURE
        );
    }
}
