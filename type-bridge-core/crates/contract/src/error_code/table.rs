// The TypeBridge error code table: one row per code with its category
// and its public message. Rows stay sorted by code; a test checks it.

use super::{ErrorCategory, ErrorCode};

codes! {
    ABSTRACT_SUBTYPE_OF_CONCRETE_TYPE = "abstract_subtype_of_concrete_type", InvalidContract, "an abstract subtype requires an abstract parent";
    ACCESS_DENIED = "access_denied", InvalidInput, "Access denied";
    ADOPTED_GENESIS_CROSS_REFERENCE = "adopted_genesis_cross_reference", Integrity, "adopted-genesis user facts reference the frozen legacy ledger";
    ADOPTED_GENESIS_DEFINITION_EXTENT_INVALID = "adopted_genesis_definition_extent_invalid", Integrity, "released definition extent falls outside the adopted-genesis source";
    ADOPTED_GENESIS_DEFINITION_TOKEN_LIMIT = "adopted_genesis_definition_token_limit", ResourceLimit, "released definition exceeds the compatibility token ceiling";
    ADOPTED_GENESIS_EXTENSION_ENCODE_FAILED = "adopted_genesis_extension_encode_failed", Integrity, "released adopted-genesis extensions cannot be encoded";
    ADOPTED_GENESIS_EXTENSION_INHERITANCE_REMOVED = "adopted_genesis_extension_inheritance_removed", Integrity, "canonical migration target removes an inherited released-only adopted-genesis extension";
    ADOPTED_GENESIS_EXTENSION_SUBJECT_INVALID = "adopted_genesis_extension_subject_invalid", Integrity, "released ownership extension has an invalid owner kind";
    // Several sites use this code with different texts.
    ADOPTED_GENESIS_EXTENSION_SUBJECT_MODIFIED = "adopted_genesis_extension_subject_modified", Integrity, "Adopted genesis extension subject modified";
    ADOPTED_GENESIS_EXTENSION_SUBJECT_REMOVED = "adopted_genesis_extension_subject_removed", Integrity, "canonical migration target removes a fact carrying a released-only adopted-genesis extension";
    ADOPTED_GENESIS_FROZEN_LEDGER_INVALID = "adopted_genesis_frozen_ledger_invalid", InvalidContract, "frozen legacy migration-ledger schema cannot be normalized";
    // Several sites use this code with different texts.
    ADOPTED_GENESIS_IDENTITY_ENCODE_FAILED = "adopted_genesis_identity_encode_failed", Integrity, "Adopted genesis identity encode failed";
    ADOPTED_GENESIS_INTERNAL_CROSS_REFERENCE = "adopted_genesis_internal_cross_reference", Integrity, "canonical control facts cross-reference adopted user facts";
    ADOPTED_GENESIS_INTERNAL_MISMATCH = "adopted_genesis_internal_mismatch", Integrity, "live canonical control facts differ from the exact resumable adoption contract";
    ADOPTED_GENESIS_INVALID = "adopted_genesis_invalid", InvalidContract, "adopted-genesis TypeQL cannot be normalized through the released compatibility grammar";
    ADOPTED_GENESIS_LEGACY_LEDGER_MISMATCH = "adopted_genesis_legacy_ledger_mismatch", Integrity, "legacy migration-ledger facts differ from the frozen v1 contract";
    ADOPTED_GENESIS_MISSING_PROVENANCE = "adopted_genesis_missing_provenance", Integrity, "normalized adopted-genesis fact has no source provenance";
    // Several sites use this code with different texts.
    ADOPTED_GENESIS_OMITTED_DEFINITION_RESERVED_REFERENCE = "adopted_genesis_omitted_definition_reserved_reference", Integrity, "Adopted genesis omitted definition reserved reference";
    ADOPTED_GENESIS_OMITTED_FUNCTION_MISSING = "adopted_genesis_omitted_function_missing", Integrity, "released function extent has no frozen-parser definition";
    ADOPTED_GENESIS_OMITTED_FUNCTION_SCAN_FAILED = "adopted_genesis_omitted_function_scan_failed", Integrity, "released function signature cannot be separated from its opaque body";
    ADOPTED_GENESIS_OMITTED_STRUCT_MISSING = "adopted_genesis_omitted_struct_missing", Integrity, "released struct extent has no frozen-parser definition";
    ADOPTED_GENESIS_RELEASED_PARSE_FAILED = "adopted_genesis_released_parse_failed", InvalidContract, "adopted-genesis TypeQL is outside the released schema grammar";
    ADOPTED_GENESIS_RESERVED_NAMESPACE = "adopted_genesis_reserved_namespace", Integrity, "adopted genesis mentions the reserved V2 control namespace; a pre-adoption v1 database cannot carry canonical control state";
    ADOPTED_GENESIS_SIZE_LIMIT = "adopted_genesis_size_limit", ResourceLimit, "adopted-genesis TypeQL exceeds the schema byte ceiling";
    ADOPTION_EXCLUSIVE_SCOPE_MISMATCH = "adoption_exclusive_scope_mismatch", InvalidContract, "the fixed exclusive scope does not exactly bind the requested direct selection";
    ADOPTION_SCOPE_FACT_MISMATCH = "adoption_scope_fact_mismatch", InvalidContract, "the canonical managed selection references an absent direct fact";
    ADOPTION_SCOPE_SELECTION_MISMATCH = "adoption_scope_selection_mismatch", InvalidContract, "the rebuilt declaration is not exactly the canonical managed direct selection";
    ADOPTION_SCOPE_SOURCE_MISMATCH = "adoption_scope_source_mismatch", InvalidContract, "the canonical managed selection references a fact without provenance";
    ADOPTION_SEMANTIC_PROFILE_MISMATCH = "adoption_semantic_profile_mismatch", InvalidContract, "the adoption profile differs from the profile used to canonicalize observation";
    AMBIGUOUS_FIELD_IDENTITY = "ambiguous_field_identity", InvalidContract, "A generated ownership identity resolves to more than one projected field";
    AMBIGUOUS_NAMED_TIMEZONE_LOCAL_DATETIME = "ambiguous_named_timezone_local_datetime", InvalidContract, "named timezone local datetime maps to multiple UTC instants";
    AMBIGUOUS_OBSERVED_PROVENANCE = "ambiguous_observed_provenance", InvalidContract, "direct, inherited, and synthesized provenance could not be recovered unambiguously";
    AMBIGUOUS_PLAIN_YAML_SCALAR = "ambiguous_plain_yaml_scalar", InvalidContract, "plain scalar is ambiguous; quote it to preserve string semantics";
    AMBIGUOUS_PROJECTION_TYPE_REFERENCE = "ambiguous_projection_type_reference", InvalidContract, "function signature label resolves to more than one projected type";
    // Several sites use this code with different texts.
    AMBIGUOUS_PROVIDER_ATTRIBUTE = "ambiguous_provider_attribute", Integrity, "A provider attribute matches more than one projected field";
    AMBIGUOUS_PROVIDER_ROLE = "ambiguous_provider_role", Integrity, "The provider role maps to more than one projected role";
    AMBIGUOUS_REFERENCE_KEYS = "ambiguous_reference_keys", InvalidInput, "Ambiguous reference keys";
    AMBIGUOUS_ROLE_SPECIALIZATION_PROJECTION = "ambiguous_role_specialization_projection", InvalidContract, "more than one replaced role is nearest to the specializing relation";
    AMBIGUOUS_TYPEQL_KIND = "ambiguous_typeql_kind", InvalidContract, "Ambiguous typeql kind";
    ANNOTATION_VALUE_DOMAIN_UNAVAILABLE = "annotation_value_domain_unavailable", InvalidContract, "value annotation subject has no attribute domain";
    ANONYMOUS_TYPEQL_FUNCTION_PARAMETER = "anonymous_typeql_function_parameter", InvalidContract, "function parameters must use named variables";
    // Several sites use this code with different texts.
    ANSWER_BYTE_COUNTER_OVERFLOW = "answer_byte_counter_overflow", ResourceLimit, "Answer byte counter overflow";
    ATTRIBUTE_MATERIALIZATION_FAILED = "attribute_materialization_failed", ResultDecode, "validated attribute values could not be encoded";
    ATTRIBUTE_NOT_PROJECTED = "attribute_not_projected", InvalidInput, "The attribute type is absent from the installed runtime projection";
    BATCH_ATTRIBUTE_VALUE_LIMIT = "batch_attribute_value_limit", ResourceLimit, "The projected batch exceeds a binding neutral execution limit";
    BATCH_COLLECTION_MEMBER_LIMIT = "batch_collection_member_limit", ResourceLimit, "The projected batch exceeds a binding neutral execution limit";
    BATCH_GRAPH_NODE_LIMIT = "batch_graph_node_limit", ResourceLimit, "The projected batch exceeds a binding neutral execution limit";
    // Several sites use this code with different texts.
    BATCH_IID_TYPE_MISMATCH = "batch_iid_type_mismatch", InvalidInput, "Batch iid type mismatch";
    BATCH_ITEM_LIMIT = "batch_item_limit", ResourceLimit, "The projected batch exceeds a binding neutral execution limit";
    BATCH_RESOURCE_LIMIT = "batch_resource_limit", ResourceLimit, "Batch resource limit";
    BATCH_ROLE_PLAYER_LIMIT = "batch_role_player_limit", ResourceLimit, "The projected batch exceeds a binding neutral execution limit";
    BATCH_ROW_MODEL_MISMATCH = "batch_row_model_mismatch", InvalidInput, "The batch row belongs to a different exact model";
    BATCH_ROW_OPERATION_MISMATCH = "batch_row_operation_mismatch", InvalidInput, "The batch row form does not match its operation";
    // Several sites use this code with different texts.
    BATCH_ROWS_NOT_ITERABLE = "batch_rows_not_iterable", InvalidInput, "Batch rows not iterable";
    BINDING_ORDINAL_OVERFLOW = "binding_ordinal_overflow", InvalidPlan, "query contains more bindings than canonical ordinals can represent";
    // Several sites use this code with different texts.
    BORROWED_TARGET_NOT_READ_ONLY = "borrowed_target_not_read_only", InvalidPlan, "Borrowed target not read only";
    // Several sites use this code with different texts.
    C_ALLOCATION_EXHAUSTED = "c_allocation_exhausted", ResourceLimit, "C allocation exhausted";
    C_CANONICAL_ARCHIVE_INVALID = "c_canonical_archive_invalid", InvalidInput, "Canonical archive bytes are invalid for the installed schema package";
    C_CANONICAL_RECORD_INVALID = "c_canonical_record_invalid", InvalidInput, "Canonical record bytes are invalid for the installed schema package";
    C_CANONICAL_RECORD_KIND_MISMATCH = "c_canonical_record_kind_mismatch", InvalidInput, "Canonical record kind differs from the requested generated result kind";
    C_CANONICAL_RECORD_TYPE_MISMATCH = "c_canonical_record_type_mismatch", InvalidInput, "Canonical record type differs from the requested generated token";
    C_CANONICAL_STRUCT_MEMBER_INVALID = "c_canonical_struct_member_invalid", InvalidInput, "Projected struct member index is outside the exact generated declaration";
    C_CANONICAL_VALUE_INVALID = "c_canonical_value_invalid", InvalidInput, "Projected value cannot be encoded by this installed schema package";
    C_DATABASE_ADDRESS_INVALID = "c_database_address_invalid", InvalidInput, "The database address is not a canonical credential-free provider endpoint";
    C_DATABASE_CONFIG_HTTP_PORT_INVALID = "c_database_config_http_port_invalid", InvalidInput, "The database HTTP probe port is invalid";
    C_DATABASE_CONFIG_LAYOUT_INVALID = "c_database_config_layout_invalid", InvalidInput, "The database configuration layout is invalid";
    C_DATABASE_CONFIG_MISSING = "c_database_config_missing", InvalidInput, "The database configuration is required";
    C_DATABASE_CONFIG_NUL_INVALID = "c_database_config_nul_invalid", InvalidInput, "A database configuration value contains a NUL byte";
    C_DATABASE_CONFIG_TEXT_EMPTY = "c_database_config_text_empty", InvalidInput, "A required database configuration value is empty";
    C_DATABASE_CONFIG_TEXT_LIMIT_EXCEEDED = "c_database_config_text_limit_exceeded", ResourceLimit, "A database configuration value exceeds its stable byte ceiling";
    C_DATABASE_CONFIG_TLS_MODE_INVALID = "c_database_config_tls_mode_invalid", InvalidInput, "The database TLS mode is invalid";
    C_DATABASE_CONFIG_UTF8_INVALID = "c_database_config_utf8_invalid", InvalidInput, "A database configuration value is not valid UTF-8";
    C_DATABASE_CONFIG_VIEW_INVALID = "c_database_config_view_invalid", InvalidInput, "A database configuration byte view is invalid";
    C_DATABASE_CUSTOM_ROOT_LIMIT_EXCEEDED = "c_database_custom_root_limit_exceeded", ResourceLimit, "The captured custom-root PEM bundle exceeds its stable byte ceiling";
    C_DATABASE_CUSTOM_ROOT_MISSING = "c_database_custom_root_missing", InvalidInput, "Custom-root TLS mode requires a nonempty captured PEM bundle";
    C_DATABASE_CUSTOM_ROOT_MUST_BE_EMPTY = "c_database_custom_root_must_be_empty", InvalidInput, "Custom-root bytes must be canonical-empty outside custom-root TLS mode";
    C_DATABASE_CUSTOM_ROOT_VIEW_INVALID = "c_database_custom_root_view_invalid", InvalidInput, "The captured custom-root PEM byte view is invalid";
    C_DATABASE_DELETION_PLAN_CLOSED = "c_database_deletion_plan_closed", InvalidContract, "The database deletion plan is already closed or consumed";
    C_DATABASE_GIVEN_ROWS_UNSUPPORTED = "c_database_given_rows_unsupported", UnsupportedCapability, "C database configuration version 2 requires the active band-9 GivenRows provider capability";
    C_DATABASE_MULTI_ENDPOINT_UNSUPPORTED = "c_database_multi_endpoint_unsupported", UnsupportedCapability, "C database configuration version 2 supports exactly one provider endpoint";
    C_DATABASE_SEMANTIC_PROFILE_UNSUPPORTED = "c_database_semantic_profile_unsupported", UnsupportedCapability, "The verified schema package targets a semantic profile unsupported by C database configuration version 2";
    C_DATABASE_SERVER_VERSION_NOT_EXACT = "c_database_server_version_not_exact", UnsupportedCapability, "The C database ABI could not detect the TypeDB server version";
    C_DIAGNOSTIC_ENCODING_FAILED = "c_diagnostic_encoding_failed", Internal, "structured C diagnostic encoding failed";
    C_EMITTER_ATTRIBUTE_DOMAIN_MISSING = "c_emitter_attribute_domain_missing", InvalidContract, "projected C attribute model has no scalar domain";
    C_EMITTER_COMPLETE_FIELD_MISSING = "c_emitter_complete_field_missing", InvalidContract, "projected C complete field is absent from query fields";
    C_EMITTER_COMPLETE_ROLE_MISSING = "c_emitter_complete_role_missing", InvalidContract, "projected C complete role is absent from query role tokens";
    C_EMITTER_DUPLICATE_NOMINAL_IDENTIFIER = "c_emitter_duplicate_nominal_identifier", InvalidContract, "C projection repeats one nominal identifier";
    C_EMITTER_ENTITY_ATTRIBUTE_MISSING = "c_emitter_entity_attribute_missing", InvalidContract, "projected C entity field references an absent attribute model";
    C_EMITTER_ENTITY_CREATE_HAS_ROLES = "c_emitter_entity_create_has_roles", InvalidContract, "projected C entity construction cannot contain relation roles";
    C_EMITTER_ENTITY_FIELD_MISSING = "c_emitter_entity_field_missing", InvalidContract, "projected C entity field is absent from query fields";
    C_EMITTER_ENTITY_FIELD_NOT_ATTRIBUTE = "c_emitter_entity_field_not_attribute", InvalidContract, "projected C entity fields must reference attribute models";
    C_EMITTER_ENTITY_FIELD_NOT_NOMINAL = "c_emitter_entity_field_not_nominal", InvalidContract, "projected C entity fields must use nominal attribute models";
    C_EMITTER_ENTITY_REFERENCE_MISSING = "c_emitter_entity_reference_missing", InvalidContract, "projected C entity must expose a nominal reference";
    C_EMITTER_EVIDENCE_MISMATCH = "c_emitter_evidence_mismatch", InvalidContract, "projection target, config, handler, or resource evidence does not match this emitter";
    C_EMITTER_GENERATED_SYMBOL_COLLISION = "c_emitter_generated_symbol_collision", InvalidContract, "C emitter generated symbol collision";
    C_EMITTER_INVALID_CMAKE_PACKAGE_CONFIG_TEMPLATE = "c_emitter_invalid_cmake_package_config_template", InvalidContract, "C emitter invalid cmake package config template";
    C_EMITTER_INVALID_CMAKE_TEMPLATE = "c_emitter_invalid_cmake_template", InvalidContract, "C emitter invalid cmake template";
    C_EMITTER_INVALID_MEMBER_IDENTIFIER = "c_emitter_invalid_member_identifier", InvalidContract, "projected C member name is outside the configured symbol prefix";
    C_EMITTER_INVALID_PKG_CONFIG_TEMPLATE = "c_emitter_invalid_pkg_config_template", InvalidContract, "C emitter invalid pkg config template";
    C_EMITTER_MISSING_ATTRIBUTE_TOKEN = "c_emitter_missing_attribute_token", InvalidContract, "projected C attribute has no deterministic attribute-token ordinal";
    C_EMITTER_MISSING_FIELD_TOKEN = "c_emitter_missing_field_token", InvalidContract, "projected C field has no deterministic field-token ordinal";
    C_EMITTER_MISSING_FUNCTION_TOKEN = "c_emitter_missing_function_token", InvalidContract, "projected C function has no deterministic function-token ordinal";
    C_EMITTER_MISSING_MODEL_TOKEN = "c_emitter_missing_model_token", InvalidContract, "projected C model has no deterministic model-token ordinal";
    C_EMITTER_MISSING_ROLE_TOKEN = "c_emitter_missing_role_token", InvalidContract, "projected C relation role has no deterministic role-token ordinal";
    C_EMITTER_MISSING_STRUCT_TOKEN = "c_emitter_missing_struct_token", InvalidContract, "projected C struct has no deterministic struct-token ordinal";
    C_EMITTER_MISSING_SYMBOL_PREFIX = "c_emitter_missing_symbol_prefix", InvalidContract, "C projection has no symbol prefix";
    C_EMITTER_PROJECTION_MISMATCH = "c_emitter_projection_mismatch", InvalidContract, "C projection is not the exact shipped projection of the verified schema authority";
    C_EMITTER_PROJECTION_REJECTED = "c_emitter_projection_rejected", InvalidContract, "verified schema authority could not be projected through the shipped C policy";
    C_EMITTER_QUERY_FIELD_ATTRIBUTE_MISSING = "c_emitter_query_field_attribute_missing", InvalidContract, "projected query field attribute is absent";
    C_EMITTER_QUERY_FIELD_DOMAIN_MISSING = "c_emitter_query_field_domain_missing", InvalidContract, "projected query field has no scalar domain";
    C_EMITTER_QUERY_FUNCTION_INVENTORY_DRIFT = "c_emitter_query_function_inventory_drift", InvalidContract, "generated C query function inventory differs from the emitted static-inline facade";
    C_EMITTER_REFERENCE_KEY_MISSING = "c_emitter_reference_key_missing", InvalidContract, "projected C reference key is absent from query fields";
    C_EMITTER_RELATION_REFERENCE_MISSING = "c_emitter_relation_reference_missing", InvalidContract, "projected C relation must expose a nominal reference";
    C_EMITTER_RELATION_ROLE_MISSING = "c_emitter_relation_role_missing", InvalidContract, "projected C relation role is absent from query role tokens";
    C_EMITTER_RELATION_ROLE_UNION_MISSING = "c_emitter_relation_role_union_missing", InvalidContract, "projected C relation role is missing its nominal player union";
    C_EMITTER_ROLE_PLAYER_MISSING = "c_emitter_role_player_missing", InvalidContract, "projected C relation role references an absent player model";
    C_EMITTER_ROLE_PLAYER_REFERENCE_MISSING = "c_emitter_role_player_reference_missing", InvalidContract, "projected C role players must expose nominal reference models";
    C_EMITTER_ROLE_UNION_MISSING = "c_emitter_role_union_missing", InvalidContract, "projected C relation role has no nominal player-union name";
    C_EMITTER_SIMULTANEOUS_MACRO_LIMIT_EXCEEDED = "c_emitter_simultaneous_macro_limit_exceeded", InvalidContract, "generated C macros exceed the 4095-identifier translation ceiling";
    C_EMITTER_TRANSLATION_UNIT_IDENTIFIER_LIMIT_EXCEEDED = "c_emitter_translation_unit_identifier_limit_exceeded", InvalidContract, "generated C file-scope identifiers exceed the 4095-identifier translation ceiling";
    C_EMITTER_UNSUPPORTED_TOKEN_KIND = "c_emitter_unsupported_token_kind", InvalidContract, "unknown projected token identity";
    C_ENTITY_CREATE_MODEL_MISMATCH = "c_entity_create_model_mismatch", InvalidInput, "The projected create value does not match the generated entity model token";
    C_ENTITY_IID_INVALID = "c_entity_iid_invalid", InvalidInput, "The entity IID is not canonical TypeDB identity text";
    C_ENTITY_MODEL_KIND_INVALID = "c_entity_model_kind_invalid", InvalidInput, "The generated model token does not identify an entity";
    C_ENTITY_TRANSACTION_INACTIVE = "c_entity_transaction_inactive", InvalidInput, "The entity CRUD operation requires an active transaction handle";
    C_MANAGER_FILTER_INPUT_INVALID = "c_manager_filter_input_invalid", InvalidInput, "The C manager filter input is invalid";
    C_MANAGER_RESULT_INVALID = "c_manager_result_invalid", InvalidInput, "The manager result model or index does not match this access";
    C_MANAGER_TRANSACTION_INACTIVE = "c_manager_transaction_inactive", InvalidInput, "The manager transaction is no longer active";
    C_MIGRATION_APPROVAL_INDEX_INVALID = "c_migration_approval_index_invalid", InvalidContract, "Migration approval index is outside the preview";
    C_MIGRATION_APPROVAL_NOT_REQUIRED = "c_migration_approval_not_required", InvalidContract, "Migration preview entry does not require explicit approval";
    C_MIGRATION_APPROVAL_PLAN_MISMATCH = "c_migration_approval_plan_mismatch", InvalidContract, "Migration approvals belong to a different preview owner";
    C_MIGRATION_APPROVAL_POLICY_REJECTED = "c_migration_approval_policy_rejected", InvalidContract, "Migration preview entry cannot be admitted by approval";
    C_MIGRATION_CATALOG_FINGERPRINT_ENCODING_FAILED = "c_migration_catalog_fingerprint_encoding_failed", Integrity, "The verified migration catalog fingerprint could not be encoded";
    C_MIGRATION_IDENTITY_ENCODING_INVALID = "c_migration_identity_encoding_invalid", Integrity, "A retained migration identity is not valid UTF-8";
    C_MIGRATION_PREVIEW_SCHEMA_REPLAY_FAILED = "c_migration_preview_schema_replay_failed", Integrity, "Migration preview schema replay failed";
    C_NAMING_POLICY_REQUIRES_REGENERATION = "c_naming_policy_requires_regeneration", InvalidContract, "this C package uses naming policy v1; regenerate it with the current generator";
    C_PLAN_BUILDER_CONSTANT_INVALID = "c_plan_builder_constant_invalid", InvalidInput, "a kind, comparator, operator or function constant is unknown";
    C_PLAN_BUILDER_FOREIGN_HANDLE = "c_plan_builder_foreign_handle", InvalidInput, "the generated handle belongs to another plan builder";
    C_PLAN_BUILDER_ID_UNKNOWN = "c_plan_builder_id_unknown", InvalidInput, "an id does not name an identity, value or expression of this builder";
    C_PLAN_BUILDER_LABEL_INVALID = "c_plan_builder_label_invalid", InvalidInput, "a type, attribute, role or name argument is not a valid label";
    C_PLAN_BUILDER_OPERAND_INVALID = "c_plan_builder_operand_invalid", InvalidInput, "a plain binding, input or value operand is required here";
    C_PLAN_BUILDER_VALUE_INVALID = "c_plan_builder_value_invalid", InvalidInput, "a value argument is not in its canonical form";
    C_PLAN_BULK_LAYOUT_INVALID = "c_plan_bulk_layout_invalid", InvalidInput, "The generated bulk row layout or extent is invalid";
    C_PLAN_COLUMN_REQUIRES_BINDING = "c_plan_column_requires_binding", InvalidPlan, "A scalar result column requires a binding";
    C_PLAN_CONSTRUCTOR_MISSING_BUILDER = "c_plan_constructor_missing_builder", InvalidInput, "C plan constructor missing builder";
    C_PLAN_VIEW_ABI_UNSUPPORTED = "c_plan_view_abi_unsupported", UnsupportedCapability, "Generated model views require the supported Linux x86_64 C ABI";
    C_PLAN_VIEW_EMBEDDED_NUL = "c_plan_view_embedded_nul", InvalidInput, "A C model-view string contains an embedded NUL";
    C_PLAN_VIEW_LAYOUT_INVALID = "c_plan_view_layout_invalid", InvalidContract, "The projected model cannot be represented by the pinned C view ABI";
    C_PLAN_VIEW_LAYOUT_MISMATCH = "c_plan_view_layout_mismatch", InvalidInput, "The generated header and native runtime disagree on model-view layouts";
    C_PROJECTED_BATCH_CREATE_MODEL_MISMATCH = "c_projected_batch_create_model_mismatch", InvalidInput, "The projected create value does not match the batch model";
    C_PROJECTED_BATCH_DELETE_RESULT_HAS_NO_THING = "c_projected_batch_delete_result_has_no_thing", InvalidInput, "Delete batch results do not expose projected things";
    C_PROJECTED_BATCH_IID_INVALID = "c_projected_batch_iid_invalid", InvalidInput, "The projected batch IID is not canonical TypeDB identity text";
    C_PROJECTED_BATCH_OPERATION_INVALID = "c_projected_batch_operation_invalid", InvalidInput, "The projected batch operation tag is outside the closed operation set";
    C_PROJECTED_BATCH_PACKAGE_MISMATCH = "c_projected_batch_package_mismatch", InvalidInput, "The projected batch and execution target retain different packages";
    C_PROJECTED_BATCH_RESULT_INDEX_OUT_OF_BOUNDS = "c_projected_batch_result_index_out_of_bounds", InvalidInput, "The projected batch result index is outside the input sequence";
    C_PROJECTED_BATCH_RESULT_MODEL_MISMATCH = "c_projected_batch_result_model_mismatch", InvalidInput, "The expected generated model does not match the projected batch result";
    C_PROJECTED_BATCH_RESULT_OPERATION_MISMATCH = "c_projected_batch_result_operation_mismatch", InvalidInput, "The expected operation does not match the projected batch result";
    C_PROJECTED_BATCH_RESULT_SHAPE_INVALID = "c_projected_batch_result_shape_invalid", Integrity, "The projected batch executor returned an incompatible result shape";
    C_PROJECTED_BATCH_RESULT_THING_MODEL_MISMATCH = "c_projected_batch_result_thing_model_mismatch", Integrity, "The projected batch executor returned a thing for a different model";
    C_PROJECTED_BATCH_ROW_FORM_INVALID = "c_projected_batch_row_form_invalid", InvalidInput, "The IID and projected create inputs do not match the batch operation";
    C_PROJECTED_BATCH_TRANSACTION_INACTIVE = "c_projected_batch_transaction_inactive", InvalidInput, "Projected batch execution requires an active write transaction";
    C_PROJECTED_CREATE_BUILDER_HANDLE_ARRAY_INVALID = "c_projected_create_builder_handle_array_invalid", InvalidInput, "The projected create builder handle array is invalid";
    C_PROJECTED_CREATE_BUILDER_HANDLE_LANE_INVALID = "c_projected_create_builder_handle_lane_invalid", InvalidInput, "The projected create builder member requires exactly one matching handle lane";
    C_PROJECTED_CREATE_BUILDER_MEMBER_OWNER_MISMATCH = "c_projected_create_builder_member_owner_mismatch", InvalidInput, "The projected create builder member token belongs to a different model";
    C_PROJECTED_CREATE_BUILDER_MEMBER_TOKEN_INVALID = "c_projected_create_builder_member_token_invalid", InvalidInput, "The projected create builder member token is not a field or role";
    C_PROJECTED_FIELD_OWNER_MISMATCH = "c_projected_field_owner_mismatch", InvalidInput, "The projected field token belongs to a different model";
    C_PROJECTED_HANDLE_ARRAY_INVALID = "c_projected_handle_array_invalid", InvalidInput, "The projected handle array is invalid";
    C_PROJECTED_HANDLE_COLLECTION_LIMIT_EXCEEDED = "c_projected_handle_collection_limit_exceeded", ResourceLimit, "The projected handle collection exceeds its stable item ceiling";
    C_PROJECTED_INDEX_OUT_OF_BOUNDS = "c_projected_index_out_of_bounds", InvalidInput, "The projected collection index is outside the available sequence";
    C_PROJECTED_MODEL_COLLECTION_LIMIT_EXCEEDED = "c_projected_model_collection_limit_exceeded", ResourceLimit, "The projected model input exceeds its stable collection ceiling";
    C_PROJECTED_MODEL_DESCRIPTOR_INVALID = "c_projected_model_descriptor_invalid", InvalidInput, "The projected model descriptor layout is invalid";
    C_PROJECTED_MODEL_IID_UTF8_INVALID = "c_projected_model_iid_utf8_invalid", InvalidInput, "The projected model IID is not valid UTF-8";
    C_PROJECTED_REFERENCE_KEY_CARDINALITY_INVALID = "c_projected_reference_key_cardinality_invalid", InvalidInput, "Each projected reference key requires exactly one scalar";
    C_PROJECTED_REFERENCE_KEY_MISSING = "c_projected_reference_key_missing", InvalidInput, "The projected reference does not carry the selected key value";
    C_PROJECTED_REFERENCE_MODEL_MISMATCH = "c_projected_reference_model_mismatch", InvalidInput, "The projected reference does not match the generated model token";
    C_PROJECTED_REFERENCE_MODEL_TOKEN_MISSING = "c_projected_reference_model_token_missing", Integrity, "The projected reference model has no generated token ordinal";
    C_PROJECTED_REFERENCE_ROLE_PLAYER_MISMATCH = "c_projected_reference_role_player_mismatch", InvalidInput, "The projected reference model is not admitted by the generated role token";
    C_PROJECTED_REFERENCE_ROLE_TOKEN_MISSING = "c_projected_reference_role_token_missing", Integrity, "The generated role token is absent from its retained model projection";
    C_PROJECTED_ROLE_OWNER_MISMATCH = "c_projected_role_owner_mismatch", InvalidInput, "The projected role token belongs to a different model";
    C_PROJECTED_THING_FIELD_MISSING = "c_projected_thing_field_missing", Integrity, "The hydrated scalar field is absent from the complete model projection";
    C_PROJECTED_THING_FIELD_NOT_SCALAR = "c_projected_thing_field_not_scalar", InvalidInput, "The projected thing field is a sequence rather than a scalar";
    C_PROJECTED_THING_MODEL_MISMATCH = "c_projected_thing_model_mismatch", InvalidInput, "The projected thing does not match the generated model token";
    C_PROJECTED_THING_MODEL_MISSING = "c_projected_thing_model_missing", Integrity, "The hydrated thing model is absent from its retained projection";
    C_PROJECTED_THING_REQUIRED_SCALAR_MISSING = "c_projected_thing_required_scalar_missing", Integrity, "The hydrated thing is missing a required projected scalar";
    C_PROJECTED_THING_REQUIRED_SCALAR_ROLE_MISSING = "c_projected_thing_required_scalar_role_missing", Integrity, "The hydrated thing is missing a required projected scalar role";
    C_PROJECTED_THING_ROLE_MISSING = "c_projected_thing_role_missing", Integrity, "The hydrated scalar role is absent from the complete model projection";
    C_PROJECTED_THING_ROLE_NOT_SCALAR = "c_projected_thing_role_not_scalar", InvalidInput, "The projected thing role is a sequence rather than a scalar";
    C_PROJECTED_THING_SCALAR_CARDINALITY_INVALID = "c_projected_thing_scalar_cardinality_invalid", Integrity, "The hydrated thing contains more than one value for a projected scalar";
    C_PROJECTED_THING_SCALAR_ROLE_CARDINALITY_INVALID = "c_projected_thing_scalar_role_cardinality_invalid", Integrity, "The hydrated thing contains more than one player for a scalar role";
    C_PROJECTED_TOKEN_LAYOUT_INVALID = "c_projected_token_layout_invalid", InvalidInput, "The generated projection token layout is invalid";
    C_PROJECTED_TOKEN_ORDINAL_INVALID = "c_projected_token_ordinal_invalid", Integrity, "The generated projection token ordinal is unavailable";
    C_PROJECTED_VALUE_BOOLEAN_INVALID = "c_projected_value_boolean_invalid", InvalidInput, "The projected Boolean must be exactly zero or one";
    C_PROJECTED_VALUE_DATE_INVALID = "c_projected_value_date_invalid", InvalidInput, "The projected date must use canonical lexical form";
    C_PROJECTED_VALUE_DATETIME_INVALID = "c_projected_value_datetime_invalid", InvalidInput, "The projected date-time must use canonical lexical form";
    C_PROJECTED_VALUE_DATETIME_TZ_INVALID = "c_projected_value_datetime_tz_invalid", InvalidInput, "The projected timezone-aware date-time must use canonical lexical form";
    C_PROJECTED_VALUE_DECIMAL_INVALID = "c_projected_value_decimal_invalid", InvalidInput, "The projected decimal must use canonical lexical form";
    C_PROJECTED_VALUE_DECIMAL_NOT_CANONICAL = "c_projected_value_decimal_not_canonical", InvalidInput, "The projected decimal must already be normalized";
    C_PROJECTED_VALUE_DOUBLE_NON_FINITE = "c_projected_value_double_non_finite", InvalidInput, "The projected double must contain finite IEEE binary64 bits";
    C_PROJECTED_VALUE_DURATION_INVALID = "c_projected_value_duration_invalid", InvalidInput, "The projected duration must use canonical lexical form";
    C_PROJECTED_VALUE_MEASUREMENT_FAILED = "c_projected_value_measurement_failed", Internal, "The projected scalar could not be measured";
    C_PROJECTED_VALUE_MODEL_MISMATCH = "c_projected_value_model_mismatch", InvalidInput, "The projected scalar value does not match the generated attribute model token";
    C_PROJECTED_VALUE_TEXT_LIMIT_EXCEEDED = "c_projected_value_text_limit_exceeded", ResourceLimit, "The projected scalar text exceeds its stable byte ceiling";
    C_PROJECTED_VALUE_TEXT_UTF8_INVALID = "c_projected_value_text_utf8_invalid", InvalidInput, "The projected scalar text is not valid UTF-8";
    C_PROJECTED_VALUE_TEXT_VIEW_INVALID = "c_projected_value_text_view_invalid", InvalidInput, "The projected scalar text view is invalid";
    C_PROJECTION_CREATE_FIELD_LIMIT_EXCEEDED = "c_projection_create_field_limit_exceeded", ResourceLimit, "C create fields exceed the 1020-member translation ceiling";
    C_PROJECTION_CREATE_MEMBER_LIMIT_EXCEEDED = "c_projection_create_member_limit_exceeded", ResourceLimit, "combined C create fields and roles exceed the 1020-member translation ceiling";
    C_PROJECTION_CREATE_ROLE_LIMIT_EXCEEDED = "c_projection_create_role_limit_exceeded", ResourceLimit, "C create roles exceed the 1020-member translation ceiling";
    C_PROVIDER_CHILD_LIMIT_EXCEEDED = "c_provider_child_limit_exceeded", ResourceLimit, "The provider child handle counter exceeded its stable range";
    C_PROVIDER_PARENT_IN_USE = "c_provider_parent_in_use", InvalidInput, "The provider parent cannot close while child handles remain open";
    C_PROXY_CUSTOM_ROOT_MUST_BE_EMPTY = "c_proxy_custom_root_must_be_empty", InvalidInput, "The custom-root path must be empty outside custom-root TLS mode";
    C_PROXY_CUSTOM_ROOT_PATH_INVALID = "c_proxy_custom_root_path_invalid", InvalidInput, "The custom-root path must be bounded UTF-8";
    C_PROXY_ENDPOINT_INVALID = "c_proxy_endpoint_invalid", InvalidInput, "The proxy endpoint must be bounded UTF-8";
    C_PROXY_HEADERS_INVALID = "c_proxy_headers_invalid", InvalidInput, "The proxy header array is invalid";
    C_PROXY_OPTIONS_LAYOUT_INVALID = "c_proxy_options_layout_invalid", InvalidInput, "The proxy connection options layout is invalid";
    C_PROXY_OPTIONS_MISSING = "c_proxy_options_missing", InvalidInput, "The proxy connection options are required";
    C_PROXY_RUNTIME_UNAVAILABLE = "c_proxy_runtime_unavailable", ResourceLimit, "The proxy connection could not start its I/O runtime";
    C_PROXY_TLS_MODE_INVALID = "c_proxy_tls_mode_invalid", InvalidInput, "The proxy TLS mode is invalid";
    C_QUERY_DESCRIPTOR_LAYOUT_INVALID = "c_query_descriptor_layout_invalid", InvalidInput, "The typed-query descriptor layout or inactive lane is not canonical";
    C_QUERY_EXECUTION_LIMITS_INVALID = "c_query_execution_limits_invalid", InvalidInput, "Typed-query limits must use the canonical version-1 descriptor layout";
    C_QUERY_LIMITS_INVALID = "c_query_limits_invalid", InvalidInput, "Named connection query limits are invalid";
    C_QUERY_MANAGER_STAGED_UNSUPPORTED = "c_query_manager_staged_unsupported", UnsupportedCapability, "Generated manager terminals do not accept a staged transaction";
    C_QUERY_MANAGER_TERMINAL_REMOTE_UNSUPPORTED = "c_query_manager_terminal_remote_unsupported", InvalidInput, "Generated manager terminals require database, borrowed read or proxy connection execution";
    C_QUERY_NOMINAL_CONTRACT_MISMATCH = "c_query_nominal_contract_mismatch", InvalidInput, "A typed-query handle does not match its generated nominal contract";
    C_QUERY_PACKAGE_LINEAGE_MISMATCH = "c_query_package_lineage_mismatch", Integrity, "Typed-query execution requires the exact retained schema-package lineage";
    C_QUERY_PENDING_ANSWER_KIND = "c_query_pending_answer_kind", InvalidContract, "A typed query pending requires the query result accessor";
    C_QUERY_READ_TRANSACTION_INACTIVE = "c_query_read_transaction_inactive", InvalidInput, "Typed-query execution requires one active read transaction";
    C_QUERY_REMOTE_ADVERTISEMENT_LIMIT_EXCEEDED = "c_query_remote_advertisement_limit_exceeded", ResourceLimit, "Remote typed-query capability advertisement exceeds the wire ceiling";
    C_QUERY_REMOTE_ADVERTISEMENT_VIEW_INVALID = "c_query_remote_advertisement_view_invalid", InvalidInput, "Remote typed-query capability advertisement bytes must be nonempty and canonical";
    C_QUERY_REMOTE_AUTHORITY_PROJECTION_MISMATCH = "c_query_remote_authority_projection_mismatch", Integrity, "Remote typed-query authority does not match the retained generated projection";
    C_QUERY_REMOTE_CLAIM_CONSUMED = "c_query_remote_claim_consumed", Integrity, "The one-shot remote typed-query reply claim was already consumed";
    C_QUERY_REMOTE_CLAIM_STATE_UNAVAILABLE = "c_query_remote_claim_state_unavailable", Integrity, "The one-shot remote typed-query reply claim state is unavailable";
    C_QUERY_RESULT_CONTRACT_MISMATCH = "c_query_result_contract_mismatch", Integrity, "The typed-query result does not match the requested generated result contract";
    C_QUERY_RESULT_INDEX_INVALID = "c_query_result_index_invalid", InvalidInput, "The typed-query result index is outside its validated result shape";
    C_RELATION_CREATE_MODEL_MISMATCH = "c_relation_create_model_mismatch", InvalidInput, "The projected create value does not match the generated relation model token";
    C_RELATION_IID_INVALID = "c_relation_iid_invalid", InvalidInput, "The relation IID is not canonical TypeDB identity text";
    C_RELATION_MODEL_KIND_INVALID = "c_relation_model_kind_invalid", InvalidInput, "The generated model token does not identify a relation";
    C_RELATION_TRANSACTION_INACTIVE = "c_relation_transaction_inactive", InvalidInput, "The relation CRUD operation requires an active transaction handle";
    C_RUNTIME_CONFIG_LAYOUT_INVALID = "c_runtime_config_layout_invalid", InvalidInput, "The runtime configuration layout is invalid";
    C_RUNTIME_WORKER_LIMIT_INVALID = "c_runtime_worker_limit_invalid", ResourceLimit, "The runtime worker count is outside its stable range";
    C_SCHEMA_AUTHORITY_CAPABILITY_UNSUPPORTED = "c_schema_authority_capability_unsupported", UnsupportedCapability, "generated schema authority was rejected";
    C_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH = "c_schema_authority_integrity_mismatch", Integrity, "generated schema authority was rejected";
    C_SCHEMA_AUTHORITY_INVALID = "c_schema_authority_invalid", InvalidContract, "generated schema authority was rejected";
    C_SCHEMA_AUTHORITY_RESOURCE_LIMIT = "c_schema_authority_resource_limit", ResourceLimit, "generated schema authority was rejected";
    C_SCHEMA_AUTHORITY_VERSION_UNSUPPORTED = "c_schema_authority_version_unsupported", UnsupportedCapability, "generated schema authority was rejected";
    C_SCHEMA_CHUNK_ALLOCATION_FAILED = "c_schema_chunk_allocation_failed", ResourceLimit, "The C runtime could not allocate bounded schema chunk storage";
    C_SCHEMA_CHUNK_COUNT_LIMIT_EXCEEDED = "c_schema_chunk_count_limit_exceeded", ResourceLimit, "C chunked schema descriptor exceeds its aggregate chunk ceiling";
    C_SCHEMA_CHUNK_TABLE_LIMIT_EXCEEDED = "c_schema_chunk_table_limit_exceeded", ResourceLimit, "C chunked schema descriptor table exceeds its hosted-object ceiling";
    C_SCHEMA_CHUNKED_DESCRIPTOR_LAYOUT_MISMATCH = "c_schema_chunked_descriptor_layout_mismatch", InvalidContract, "C chunked schema descriptor size or reserved fields are invalid";
    // Several sites use this code with different texts.
    C_SCHEMA_DESCRIPTOR_ABI_UNSUPPORTED = "c_schema_descriptor_abi_unsupported", UnsupportedCapability, "C schema descriptor abi unsupported";
    C_SCHEMA_DESCRIPTOR_BYTE_LIMIT_EXCEEDED = "c_schema_descriptor_byte_limit_exceeded", ResourceLimit, "C schema descriptor byte view exceeds its stable limit";
    C_SCHEMA_DESCRIPTOR_INVALID_VIEW = "c_schema_descriptor_invalid_view", InvalidInput, "A schema package descriptor byte view is invalid";
    C_SCHEMA_DESCRIPTOR_LAYOUT_MISMATCH = "c_schema_descriptor_layout_mismatch", InvalidContract, "C schema descriptor size or reserved fields are invalid";
    C_SCHEMA_DESCRIPTOR_NULL = "c_schema_descriptor_null", InvalidInput, "The schema package descriptor pointer is null";
    C_SCHEMA_PACKAGE_EVIDENCE_MISMATCH = "c_schema_package_evidence_mismatch", Integrity, "generated C schema package evidence does not describe one exact authority and projection";
    C_SCHEMA_PACKAGE_RESOURCE_LIMIT = "c_schema_package_resource_limit", ResourceLimit, "The schema package exceeds a stable admission resource limit";
    C_SCHEMA_PACKAGE_RUNTIME_PROJECTION_INVALID = "c_schema_package_runtime_projection_invalid", Integrity, "generated C runtime projection could not be installed";
    C_TRANSACTION_POISONED = "c_transaction_poisoned", Transaction, "A provider panic poisoned this transaction; only rollback or close remains permitted";
    CANCELLED_BEFORE_DISPATCH = "cancelled_before_dispatch", Cancelled, "The operation was cancelled before provider dispatch";
    CANONICAL_ATTRIBUTE_MATERIALIZATION_FAILED = "canonical_attribute_materialization_failed", InvalidInput, "canonical attribute could not materialize as the requested generated type";
    CANONICAL_ATTRIBUTE_TYPE_MISMATCH = "canonical_attribute_type_mismatch", InvalidInput, "canonical attribute record does not match the requested generated type";
    CANONICAL_COLLECTION_TOO_LARGE = "canonical_collection_too_large", ResourceLimit, "canonical JSON collection exceeds its member ceiling";
    CANONICAL_CREATE_MATERIALIZATION_FAILED = "canonical_create_materialization_failed", InvalidInput, "canonical create could not materialize as the requested generated type";
    // Several sites use this code with different texts.
    CANONICAL_JSON_ENCODE_FAILED = "canonical_json_encode_failed", InvalidContract, "Canonical json encode failed";
    CANONICAL_JSON_TOO_DEEP = "canonical_json_too_deep", ResourceLimit, "canonical JSON exceeds the nesting-depth ceiling";
    CANONICAL_JSON_TOO_LARGE = "canonical_json_too_large", ResourceLimit, "canonical JSON exceeds the byte ceiling";
    // Several sites use this code with different texts.
    CANONICAL_PROJECTED_CODEC_FAILURE = "canonical_projected_codec_failure", InvalidInput, "Canonical projected codec failure";
    // Several sites use this code with different texts.
    CANONICAL_RECORD_KIND_MISMATCH = "canonical_record_kind_mismatch", InvalidInput, "Canonical record kind mismatch";
    CANONICAL_REFERENCE_MATERIALIZATION_FAILED = "canonical_reference_materialization_failed", InvalidInput, "canonical reference could not materialize as the requested generated type";
    CANONICAL_STRING_LIMIT_EXCEEDED = "canonical_string_limit_exceeded", ResourceLimit, "canonical string exceeds the UTF-8 byte ceiling";
    CANONICAL_STRING_TOO_LARGE = "canonical_string_too_large", ResourceLimit, "canonical JSON string exceeds its byte ceiling";
    CANONICAL_STRUCT_MATERIALIZATION_FAILED = "canonical_struct_materialization_failed", InvalidInput, "canonical struct could not materialize as the requested generated type";
    CANONICAL_VALUE_MEASUREMENT_FAILED = "canonical_value_measurement_failed", Integrity, "The validated canonical scalar could not be measured";
    CAPABILITY_SET_MISMATCH = "capability_set_mismatch", InvalidPlan, "diagnostic capabilities do not match canonical request derivation";
    CARDINALITY_OVERFLOW = "cardinality_overflow", InvalidInput, "Cardinality overflow";
    CARDINALITY_VIOLATION = "cardinality_violation", InvalidInput, "Cardinality violation";
    // Several sites use this code with different texts.
    COLLECTED_CONCEPT_LIMIT = "collected_concept_limit", ResourceLimit, "Collected concept limit";
    COLLECTED_PAGE_ROOT = "collected_page_root", InvalidPlan, "page root must be a singular output slot";
    COLLECTION_IN_FETCH_ROWS_RESULT = "collection_in_fetch_rows_result", ResultDecode, "FetchRows materialization cannot consume a collected slot";
    COLLECTION_ORDER_BINDING_MISMATCH = "collection_order_binding_mismatch", InvalidPlan, "collection ordering must reference the collected binding";
    COLLECTION_REQUIRES_PAGE_ROOT = "collection_requires_page_root", InvalidPlan, "collected output is valid only for distinct-root page operations";
    COMMIT_DEFINITELY_ABORTED = "commit_definitely_aborted", Transaction, "The provider proves that the transaction did not commit";
    COMMIT_OUTCOME_UNKNOWN = "commit_outcome_unknown", Transaction, "The transaction commit outcome is unknown and state must be reconciled before retry";
    COMPLETE_RELATION_ROLE_PLAYER_UNSUPPORTED = "complete_relation_role_player_unsupported", Integrity, "A complete nonrecursive role player must be an entity";
    COMPLETE_ROLE_PLAYER_EVIDENCE_MISSING = "complete_role_player_evidence_missing", Integrity, "A role player has no complete hydrated row";
    CONDITION_USED_AS_BOOL = "condition_used_as_bool", InvalidInput, "a step condition has no truth value; combine conditions with &, | or ~";
    CONFLICTING_TYPEQL_KIND = "conflicting_typeql_kind", InvalidContract, "Conflicting typeql kind";
    CONNECTION_CREDENTIALS_INVALID = "connection_credentials_invalid", InvalidInput, "The username and password must both be nonempty when supplied";
    COUNT_ROOT_MISMATCH = "count_root_mismatch", ResultDecode, "provider aggregate root does not match the validated operation";
    CREDENTIAL_TOP_SECRET = "credential_top_secret", ResultDecode, "Credential top secret";
    // Several sites use this code with different texts.
    CROSS_OWNER_FIELD = "cross_owner_field", InvalidPlan, "Cross owner field";
    // Several sites use this code with different texts.
    CROSS_OWNER_ROLE = "cross_owner_role", InvalidPlan, "Cross owner role";
    CROSS_SESSION_HANDLE = "cross_session_handle", InvalidPlan, "handles from different construction sessions cannot be combined";
    DATABASE_DELETION_PLAN_CLOSED = "database_deletion_plan_closed", InvalidInput, "The database deletion plan was already executed or closed";
    DATABASE_NOT_FOUND = "database_not_found", Transaction, "The requested database does not exist";
    DECLARED_SCHEMA_FINGERPRINT_MISMATCH = "declared_schema_fingerprint_mismatch", Integrity, "declared schema fingerprint does not match its reconstructed identity";
    DECLARED_SCHEMA_PROVENANCE_OVERFLOW = "declared_schema_provenance_overflow", ResourceLimit, "declared schema contains too many facts for compiled provenance";
    DELETE_RETURNING_OPERATION = "delete_returning_operation", InvalidInput, "Deletion snapshots require a delete batch";
    // Several sites use this code with different texts.
    DESCRIPTOR_KIND_MISMATCH = "descriptor_kind_mismatch", InvalidPlan, "Descriptor kind mismatch";
    DESCRIPTOR_NOT_FOUND = "descriptor_not_found", InvalidInput, "No descriptor is registered under the type name";
    DIAGNOSTIC_ENCODE_FAILED = "diagnostic_encode_failed", InvalidPlan, "match-request diagnostic could not be encoded";
    DIAGNOSTIC_TOO_LARGE = "diagnostic_too_large", ResourceLimit, "match-request diagnostic exceeds the canonical byte ceiling";
    DIRECT_CONNECTION_CREDENTIAL_NUL_INVALID = "direct_connection_credential_nul_invalid", InvalidInput, "A direct connection credential contains a NUL byte";
    DIRECT_CONNECTION_DATABASE_EMPTY = "direct_connection_database_empty", InvalidInput, "The database name is empty";
    DIRECT_CONNECTION_DATABASE_LIMIT_EXCEEDED = "direct_connection_database_limit_exceeded", ResourceLimit, "The database name exceeds its stable byte ceiling";
    DIRECT_CONNECTION_ENDPOINT_EMPTY = "direct_connection_endpoint_empty", InvalidInput, "The provider endpoint is empty";
    DIRECT_CONNECTION_ENDPOINT_INVALID = "direct_connection_endpoint_invalid", InvalidInput, "The provider endpoint is not one canonical credential-free host and port";
    DIRECT_CONNECTION_ENDPOINT_LIMIT_EXCEEDED = "direct_connection_endpoint_limit_exceeded", ResourceLimit, "The provider endpoint exceeds its stable byte ceiling";
    DIRECT_CONNECTION_HTTP_PORT_INVALID = "direct_connection_http_port_invalid", InvalidInput, "The authoritative HTTP probe port is invalid";
    DIRECT_CONNECTION_MULTI_ENDPOINT_UNSUPPORTED = "direct_connection_multi_endpoint_unsupported", UnsupportedCapability, "Generated direct connections support exactly one provider endpoint";
    DIRECT_CONNECTION_PASSWORD_EMPTY = "direct_connection_password_empty", InvalidInput, "The password is empty";
    DIRECT_CONNECTION_PASSWORD_LIMIT_EXCEEDED = "direct_connection_password_limit_exceeded", ResourceLimit, "The password exceeds its stable byte ceiling";
    DIRECT_CONNECTION_SEMANTIC_PROFILE_UNSUPPORTED = "direct_connection_semantic_profile_unsupported", UnsupportedCapability, "The generated package semantic profile is unsupported for direct connection";
    DIRECT_CONNECTION_TEXT_NUL_INVALID = "direct_connection_text_nul_invalid", InvalidInput, "A direct connection configuration value contains a NUL byte";
    DIRECT_CONNECTION_USERNAME_EMPTY = "direct_connection_username_empty", InvalidInput, "The username is empty";
    DIRECT_CONNECTION_USERNAME_LIMIT_EXCEEDED = "direct_connection_username_limit_exceeded", ResourceLimit, "The username exceeds its stable byte ceiling";
    DIRECT_TLS_CUSTOM_ROOT_PATH_EMPTY = "direct_tls_custom_root_path_empty", InvalidInput, "Custom-root TLS requires a nonempty trust path";
    DISCONNECTED_PLAN = "disconnected_plan", InvalidPlan, "positive match graph is disconnected without explicit cross-join permission";
    DISTINCT_ON_SINGULAR_SELECTION = "distinct_on_singular_selection", InvalidPlan, "distinctness applies only to collection selections";
    // Several sites use this code with different texts.
    DISTINCT_REQUIRES_ORDERED_COLLECTION = "distinct_requires_ordered_collection", InvalidContract, "Distinct requires ordered collection";
    DOCUMENT_MEMBER_LIMIT = "document_member_limit", ResourceLimit, "A provider document exceeds its member ceiling";
    DUPLICATE_BATCH_INPUT_IDENTITY = "duplicate_batch_input_identity", InvalidInput, "The same generated Python model object appears more than once in the batch";
    DUPLICATE_BATCH_KEY = "duplicate_batch_key", InvalidInput, "The same semantic effective key appears more than once in the batch";
    DUPLICATE_BATCH_TARGET = "duplicate_batch_target", InvalidInput, "The same exact IID appears more than once in the batch";
    DUPLICATE_BINDING = "duplicate_binding", InvalidPlan, "one binding handle cannot be declared more than once";
    DUPLICATE_CANONICAL_JSON_KEY = "duplicate_canonical_json_key", InvalidContract, "canonical JSON objects cannot contain duplicate keys";
    DUPLICATE_CREATE_ROLE = "duplicate_create_role", InvalidContract, "canonical projection wire contains a duplicate create role";
    DUPLICATE_DECLARED_ROLE = "duplicate_declared_role", InvalidContract, "canonical projection wire contains a duplicate declared role";
    DUPLICATE_FIELD_GROUP = "duplicate_field_group", InvalidPlan, "tuple-field reductions require distinct group fields";
    DUPLICATE_FIELD_TOKEN = "duplicate_field_token", InvalidInput, "The same projected ownership token appears more than once";
    // Several sites use this code with different texts.
    DUPLICATE_FUNCTION_PARAMETER = "duplicate_function_parameter", InvalidContract, "Duplicate function parameter";
    DUPLICATE_GENERATED_MIGRATION_HISTORY_RESOURCE = "duplicate_generated_migration_history_resource", InvalidContract, "an emitter attempted to replace the canonical migration-history resource";
    DUPLICATE_GENERATED_PACKAGE_PATH = "duplicate_generated_package_path", InvalidContract, "a generated package path may be emitted only once";
    DUPLICATE_HYDRATED_CONCEPT = "duplicate_hydrated_concept", ResultDecode, "batched hydration returned contradictory evidence for one provider concept";
    DUPLICATE_MANAGED_FACT_ID = "duplicate_managed_fact_id", InvalidContract, "managed fact selection contains a duplicate identity";
    DUPLICATE_OBSERVED_FACT = "duplicate_observed_fact", InvalidContract, "provider introspection returned one fact identity more than once";
    DUPLICATE_ORDER_FIELD = "duplicate_order_field", InvalidPlan, "one order field cannot appear twice";
    // Several sites use this code with different texts.
    DUPLICATE_OUTPUT_NAME = "duplicate_output_name", InvalidPlan, "Duplicate output name";
    DUPLICATE_PROJECTED_ANNOTATION = "duplicate_projected_annotation", InvalidContract, "canonical projection wire contains a duplicate identity";
    DUPLICATE_PROJECTED_REFERENCE_KEY = "duplicate_projected_reference_key", InvalidContract, "reference key identities must be unique";
    DUPLICATE_PROJECTION_HANDLER_ID = "duplicate_projection_handler_id", InvalidContract, "a projection handler identity may appear only once";
    DUPLICATE_PROJECTION_RESOURCE_ID = "duplicate_projection_resource_id", InvalidContract, "a referenced code-resource identity may appear only once";
    DUPLICATE_PROVIDER_BINDING = "duplicate_provider_binding", ResultDecode, "provider solution assigns one binding more than once";
    DUPLICATE_QUERY_FIELD = "duplicate_query_field", InvalidContract, "canonical projection wire contains a duplicate query field";
    DUPLICATE_QUERY_ROLE = "duplicate_query_role", InvalidContract, "canonical projection wire contains a duplicate query role";
    DUPLICATE_READ_ROLE = "duplicate_read_role", InvalidContract, "canonical projection wire contains a duplicate read role";
    // Several sites use this code with different texts.
    DUPLICATE_REFERENCE_KEY = "duplicate_reference_key", InvalidInput, "Duplicate reference key";
    // Several sites use this code with different texts.
    DUPLICATE_REQUIRED_CAPABILITY = "duplicate_required_capability", InvalidContract, "Duplicate required capability";
    DUPLICATE_ROLE_EDGE_ID = "duplicate_role_edge_id", InvalidPlan, "role-edge IDs must be unique";
    DUPLICATE_ROLE_EVIDENCE = "duplicate_role_evidence", InvalidInput, "Duplicate role evidence";
    DUPLICATE_ROLE_TOKEN = "duplicate_role_token", InvalidInput, "The same projected role token appears more than once";
    DUPLICATE_ROLE_UPCAST = "duplicate_role_upcast", InvalidContract, "canonical projection wire contains a duplicate role upcast";
    DUPLICATE_RUNTIME_PROJECTION_FUNCTION = "duplicate_runtime_projection_function", InvalidContract, "canonical projection wire contains a duplicate function";
    DUPLICATE_RUNTIME_PROJECTION_MODEL = "duplicate_runtime_projection_model", InvalidContract, "canonical projection wire contains a duplicate model";
    DUPLICATE_RUNTIME_PROJECTION_PLAYING = "duplicate_runtime_projection_playing", InvalidContract, "canonical projection wire contains a duplicate playing";
    DUPLICATE_RUNTIME_PROJECTION_STRUCT = "duplicate_runtime_projection_struct", InvalidContract, "canonical projection wire contains a duplicate struct";
    DUPLICATE_SCALAR_EVIDENCE = "duplicate_scalar_evidence", InvalidInput, "Duplicate scalar evidence";
    DUPLICATE_SCHEMA_DELTA_FACT_ID = "duplicate_schema_delta_fact_id", InvalidContract, "schema delta operations affect one fact identity more than once";
    DUPLICATE_SCHEMA_DOCUMENT = "duplicate_schema_document", InvalidContract, "schema document identifier is duplicated";
    // Several sites use this code with different texts.
    DUPLICATE_SCHEMA_FACT = "duplicate_schema_fact", InvalidContract, "Duplicate schema fact";
    DUPLICATE_SCHEMA_LABEL = "duplicate_schema_label", InvalidContract, "schema label `shared-label` is declared as both a type and a struct";
    DUPLICATE_SCHEMA_OPERATION_FACT_ID = "duplicate_schema_operation_fact_id", InvalidContract, "schema define operation contains duplicate fact identities";
    DUPLICATE_SCHEMA_TYPE_LABEL = "duplicate_schema_type_label", InvalidContract, "schema type label is duplicated";
    // Several sites use this code with different texts.
    DUPLICATE_SELECTION = "duplicate_selection", InvalidPlan, "Duplicate selection";
    // Several sites use this code with different texts.
    DUPLICATE_STRUCT_FIELD = "duplicate_struct_field", InvalidContract, "Duplicate struct field";
    DUPLICATE_TYPE_NAME_OVERRIDE = "duplicate_type_name_override", InvalidContract, "a canonical type identity has more than one type-name override";
    DUPLICATE_VALUES_ANNOTATION_VALUE = "duplicate_values_annotation_value", InvalidContract, "values annotations cannot contain duplicates";
    DUPLICATE_YAML_KEY = "duplicate_yaml_key", InvalidContract, "YAML mapping key is duplicated";
    EMPTY_BINDINGS = "empty_bindings", InvalidPlan, "match plan must declare at least one binding";
    EMPTY_BOOLEAN_EXPRESSION = "empty_boolean_expression", InvalidPlan, "and/or expressions must contain at least one child";
    EMPTY_IID = "empty_iid", InvalidInput, "Empty iid";
    EMPTY_IID_SET = "empty_iid_set", InvalidPlan, "IID-set predicates require at least one IID";
    // Several sites use this code with different texts.
    EMPTY_OUTPUT = "empty_output", InvalidPlan, "Empty output";
    EMPTY_PREDICATE = "empty_predicate", InvalidPlan, "Boolean composition requires at least one predicate";
    EMPTY_RANGE_ANNOTATION = "empty_range_annotation", InvalidContract, "range annotations require at least one bound";
    EMPTY_REDUCERS = "empty_reducers", InvalidPlan, "typed reductions require at least one reducer term";
    EMPTY_SCHEMA_DEFINE = "empty_schema_define", InvalidContract, "schema define operation requires at least one fact";
    EMPTY_SCHEMA_DOCUMENT_SET = "empty_schema_document_set", InvalidContract, "a schema document set must contain at least one document";
    EMPTY_SCHEMA_SOURCE_PATTERN = "empty_schema_source_pattern", InvalidContract, "every schema source pattern must match at least one source";
    EMPTY_SCHEMA_SOURCE_PATTERNS = "empty_schema_source_patterns", InvalidContract, "schema-set manifest must select at least one source pattern";
    EMPTY_STRUCT_FIELDS = "empty_struct_fields", InvalidContract, "struct declarations require at least one field";
    EMPTY_VALUES_ANNOTATION = "empty_values_annotation", InvalidContract, "values annotations must contain at least one value";
    EMPTY_YAML_DOCUMENT = "empty_yaml_document", InvalidContract, "a schema source must contain one YAML document";
    ENTITY_IID_CARDINALITY_INVALID = "entity_iid_cardinality_invalid", Integrity, "The provider returned multiple exact entities for one IID";
    EXECUTION_PROGRAM_DELETE_SNAPSHOT = "execution_program_delete_snapshot", InvalidContract, "returning deletion requires a snapshot plan";
    EXECUTION_PROGRAM_TEMPLATE_ENCODING = "execution_program_template_encoding", Integrity, "trusted plan template could not be encoded";
    EXISTS_ROOT_MISMATCH = "exists_root_mismatch", ResultDecode, "provider aggregate root does not match the validated operation";
    // Several sites use this code with different texts.
    EXPECTED_TYPEQL_DEFINE = "expected_typeql_define", InvalidContract, "Expected typeql define";
    // Several sites use this code with different texts.
    FALSE_PRESENCE_ANNOTATION = "false_presence_annotation", InvalidContract, "False presence annotation";
    FIELD_CARDINALITY_VIOLATION = "field_cardinality_violation", InvalidInput, "The projected ownership violates its exact cardinality";
    FIELD_GROUP_TUPLE_CAP_EXCEEDED = "field_group_tuple_cap_exceeded", InvalidPlan, "tuple-field reductions exceed the selected-slot ceiling";
    FIELD_GROUP_TUPLE_TOO_SHORT = "field_group_tuple_too_short", InvalidPlan, "tuple-field reductions require at least two group fields";
    FIELD_NOT_CREATABLE = "field_not_creatable", InvalidInput, "The ownership token is outside the selected create facet";
    // Several sites use this code with different texts.
    FIELD_NOT_PROJECTED = "field_not_projected", InvalidInput, "Field not projected";
    FIELD_NOT_READABLE = "field_not_readable", Integrity, "The ownership token is outside the selected complete-read facet";
    // Several sites use this code with different texts.
    FIELD_OWNER_MISMATCH = "field_owner_mismatch", InvalidInput, "Field owner mismatch";
    FIELD_REDUCTION_BINDING_MISSING = "field_reduction_binding_missing", ResultDecode, "group binding is absent";
    FIELD_REDUCTION_CONTRACT_MISMATCH = "field_reduction_contract_mismatch", ResultDecode, "remote reduction did not echo the exact validated field group and reducer contract";
    FIELD_REDUCTION_DESCRIPTOR_MISSING = "field_reduction_descriptor_missing", ResultDecode, "group descriptor is absent";
    FIELD_REDUCTION_FIELD_MISSING = "field_reduction_field_missing", ResultDecode, "group field is absent from its validated descriptor";
    FIELD_REDUCTION_GROUP_DUPLICATE = "field_reduction_group_duplicate", ResultDecode, "field-grouped reduction returned one value more than once";
    FIELD_REDUCTION_GROUP_KEY_MISSING = "field_reduction_group_key_missing", ResultDecode, "field-grouped reduction rows require scalar group evidence";
    FIELD_REDUCTION_GROUP_KIND = "field_reduction_group_kind", ResultDecode, "field-grouped reduction rows cannot carry thing group evidence";
    FIELD_REDUCTION_GROUP_MISMATCH = "field_reduction_group_mismatch", ResultDecode, "remote reduction echoed the wrong field group contract kind";
    FIELD_REDUCTION_GROUP_VALUE_NONCANONICAL = "field_reduction_group_value_noncanonical", ResultDecode, "field-grouped reduction value is not canonical";
    // Several sites use this code with different texts.
    FIELD_REDUCTION_GROUP_VALUE_TYPE = "field_reduction_group_value_type", ResultDecode, "Field reduction group value type";
    FIELD_REDUCTION_ROOT_MISMATCH = "field_reduction_root_mismatch", ResultDecode, "Field reduction root mismatch";
    FIELD_TUPLE_REDUCTION_CONTRACT_MISMATCH = "field_tuple_reduction_contract_mismatch", ResultDecode, "remote reduction did not echo the exact validated tuple group and reducer contract";
    FIELD_TUPLE_REDUCTION_GROUP_ARITY = "field_tuple_reduction_group_arity", ResultDecode, "tuple-field-grouped reduction row has the wrong key arity";
    FIELD_TUPLE_REDUCTION_GROUP_DUPLICATE = "field_tuple_reduction_group_duplicate", ResultDecode, "tuple-field-grouped reduction returned one value tuple more than once";
    FIELD_TUPLE_REDUCTION_GROUP_KEY_MISSING = "field_tuple_reduction_group_key_missing", ResultDecode, "tuple-field-grouped reduction rows require tuple group evidence";
    FIELD_TUPLE_REDUCTION_GROUP_KIND = "field_tuple_reduction_group_kind", ResultDecode, "tuple-field-grouped reduction rows cannot carry singular group evidence";
    FIELD_TUPLE_REDUCTION_GROUP_VALUE_NONCANONICAL = "field_tuple_reduction_group_value_noncanonical", ResultDecode, "tuple-field-grouped reduction value is not canonical";
    FIELD_TUPLE_REDUCTION_GROUP_VALUE_TYPE = "field_tuple_reduction_group_value_type", ResultDecode, "tuple-field-grouped reduction value does not fit its projected field";
    FIELD_TUPLE_REDUCTION_GROUPS_MISMATCH = "field_tuple_reduction_groups_mismatch", ResultDecode, "remote reduction echoed the wrong tuple-field group contract kind";
    FIELD_TUPLE_REDUCTION_ROOT_MISMATCH = "field_tuple_reduction_root_mismatch", ResultDecode, "Field tuple reduction root mismatch";
    FIELD_TYPE_MISMATCH = "field_type_mismatch", InvalidPlan, "typed comparisons require the same scalar value type, including numeric types; use the generic Plan builder or raw TypeQL for TypeDB cross-numeric-type semantics";
    FIELD_VALUE_ATTRIBUTE_MISMATCH = "field_value_attribute_mismatch", InvalidInput, "The branded scalar belongs to a different attribute type";
    FUNCTION_ARGUMENT_ARITY = "function_argument_arity", InvalidPlan, "function call argument count does not match the projected signature";
    FUNCTION_ARGUMENT_TYPE = "function_argument_type", InvalidPlan, "function argument does not match the exact projected signature";
    // Several sites use this code with different texts.
    FUNCTION_AUTHORITY_UNAVAILABLE = "function_authority_unavailable", InvalidPlan, "Function authority unavailable";
    FUNCTION_CALL_LIMIT_EXCEEDED = "function_call_limit_exceeded", ResourceLimit, "schema-function call graph exceeds canonical size or depth limits";
    FUNCTION_COMPARISON_MISSING_CALL = "function_comparison_missing_call", InvalidPlan, "schema-function scalar comparisons require at least one function result";
    FUNCTION_COMPARISON_OPERATOR_UNSUPPORTED = "function_comparison_operator_unsupported", InvalidPlan, "schema-function comparisons admit only equality and scalar ordering operators";
    FUNCTION_COMPARISON_TYPE = "function_comparison_type", InvalidPlan, "schema-function comparison operands must have the same scalar domain";
    FUNCTION_COMPARISON_TYPE_MISMATCH = "function_comparison_type_mismatch", InvalidPlan, "schema-function scalar comparison requires identical operand domains";
    FUNCTION_INPUT_NOT_ATTRIBUTE = "function_input_not_attribute", InvalidPlan, "A generated scalar function input must be a projected attribute wrapper";
    FUNCTION_NOT_ROOT = "function_not_root", InvalidPlan, "schema-function calls are admitted only in the root conjunction";
    FUNCTION_PARAMETER_DOMAIN_UNSUPPORTED = "function_parameter_domain_unsupported", InvalidPlan, "generated match functions do not yet admit struct parameters";
    FUNCTION_RETURN_DOMAIN_UNSUPPORTED = "function_return_domain_unsupported", InvalidPlan, "generated match functions require a built-in scalar return";
    FUNCTION_RETURN_SHAPE_UNSUPPORTED = "function_return_shape_unsupported", InvalidPlan, "generated match functions require one scalar return";
    GENERATED_DESCRIPTOR_ENCODING_FAILED = "generated_descriptor_encoding_failed", InvalidContract, "canonical empty generated-descriptor encoding failed";
    GENERATED_DESCRIPTOR_MISSING_DIRECT_SOURCE = "generated_descriptor_missing_direct_source", InvalidContract, "every emitted generated descriptor fact must retain direct provenance";
    GENERATED_DESCRIPTOR_PROVENANCE_NOT_DIRECT = "generated_descriptor_provenance_not_direct", InvalidContract, "generated descriptor entries must retain direct declaration provenance";
    GENERATED_DESCRIPTOR_SNAPSHOT_INCOMPLETE = "generated_descriptor_snapshot_incomplete", InvalidContract, "generated descriptor input must cover its complete declared model set";
    GENERATED_DESCRIPTOR_SNAPSHOT_NOT_DECLARED = "generated_descriptor_snapshot_not_declared", InvalidContract, "effective or partial descriptor snapshots cannot recover direct facts";
    GENERATED_DESCRIPTOR_SOURCE_OUT_OF_BOUNDS = "generated_descriptor_source_out_of_bounds", InvalidContract, "generated descriptor provenance points outside its canonical document";
    // Several sites use this code with different texts.
    GENERATED_MODEL_CHANGED_DURING_BATCH = "generated_model_changed_during_batch", InvalidInput, "Generated model changed during batch";
    // Several sites use this code with different texts.
    GENERATED_MODEL_LAYOUT_MISMATCH = "generated_model_layout_mismatch", InvalidInput, "Generated model layout mismatch";
    GENERATED_MODEL_MATERIALIZATION_FAILED = "generated_model_materialization_failed", Integrity, "The generated model could not materialize validated projected evidence";
    GENERATED_MODEL_VALUES_TYPE_MISMATCH = "generated_model_values_type_mismatch", InvalidInput, "The generated model runtime values slot must contain an exact dictionary";
    GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH = "generated_schema_authority_integrity_mismatch", Integrity, "generated schema authority contains stale or mismatched evidence";
    GENERATED_SCHEMA_AUTHORITY_INVALID = "generated_schema_authority_invalid", InvalidContract, "generated schema authority is not a valid canonical contract";
    GENERATED_SCHEMA_AUTHORITY_RESOURCE_LIMIT = "generated_schema_authority_resource_limit", ResourceLimit, "generated schema authority exceeds a structural limit";
    GENERATED_SCHEMA_AUTHORITY_SCHEMA_INVALID = "generated_schema_authority_schema_invalid", InvalidContract, "generated schema authority cannot reconstruct its declared schema";
    GENERATED_SCHEMA_AUTHORITY_SEMANTIC_MISMATCH = "generated_schema_authority_semantic_mismatch", Integrity, "generated schema authority does not belong to the installed runtime projection";
    GENERATED_SCHEMA_AUTHORITY_SEMANTIC_NONCANONICAL = "generated_schema_authority_semantic_noncanonical", InvalidContract, "generated semantic fingerprint is not canonical";
    GENERATED_SCHEMA_AUTHORITY_UNSUPPORTED_CAPABILITY = "generated_schema_authority_unsupported_capability", UnsupportedCapability, "generated schema authority requires an unsupported capability";
    GENERATED_SCHEMA_AUTHORITY_UNSUPPORTED_VERSION = "generated_schema_authority_unsupported_version", InvalidContract, "generated schema authority uses an unsupported version";
    GENERATED_TOKEN_PACKAGE_MISMATCH = "generated_token_package_mismatch", Integrity, "The generated token belongs to a different installed schema package";
    // Several sites use this code with different texts.
    HYDRATED_ATTRIBUTE_VALUE_LIMIT = "hydrated_attribute_value_limit", ResourceLimit, "Hydrated attribute value limit";
    // Several sites use this code with different texts.
    HYDRATED_ATTRIBUTE_VALUE_TYPE = "hydrated_attribute_value_type", ResultDecode, "Hydrated attribute value type";
    // Several sites use this code with different texts.
    HYDRATED_DESCRIPTOR_KIND_MISMATCH = "hydrated_descriptor_kind_mismatch", ResultDecode, "Hydrated descriptor kind mismatch";
    HYDRATED_FACADE_EVIDENCE_MISMATCH = "hydrated_facade_evidence_mismatch", Integrity, "The hydrated facade no longer matches its retained projection evidence";
    HYDRATED_IID_MISMATCH = "hydrated_iid_mismatch", Integrity, "The provider row returned a different or noncanonical IID";
    HYDRATED_IID_MISSING = "hydrated_iid_missing", Integrity, "The provider row omitted its canonical IID";
    HYDRATED_MEMBER_UNKNOWN = "hydrated_member_unknown", Integrity, "The hydrated member is not a field or role of the projected model";
    HYDRATED_PLAYER_IID_INVALID = "hydrated_player_iid_invalid", Integrity, "A provider role player returned a noncanonical IID";
    // Several sites use this code with different texts.
    HYDRATED_PLAYER_IID_MISSING = "hydrated_player_iid_missing", Integrity, "Hydrated player iid missing";
    HYDRATED_PLAYER_TYPE_MISSING = "hydrated_player_type_missing", Integrity, "A provider role player omitted its exact concrete type";
    HYDRATED_REFERENCE_KEY_INVALID = "hydrated_reference_key_invalid", Integrity, "The hydrated thing does not carry one exact projected reference key";
    // Several sites use this code with different texts.
    HYDRATED_REFERENCE_KEY_MISMATCH = "hydrated_reference_key_mismatch", Integrity, "Hydrated reference key mismatch";
    HYDRATED_RESULT_MISMATCH = "hydrated_result_mismatch", ResultDecode, "Hydrated result mismatch";
    HYDRATED_ROLE_PLAYER_DATABASE_ORIGIN_MISMATCH = "hydrated_role_player_database_origin_mismatch", Integrity, "A hydrated role player belongs to a different opaque database origin";
    HYDRATED_ROLE_PLAYER_DATABASE_ORIGIN_MISSING = "hydrated_role_player_database_origin_missing", Integrity, "A database-bound hydrated role player is missing its opaque database origin";
    HYDRATED_ROLE_PLAYER_FORM_AMBIGUOUS = "hydrated_role_player_form_ambiguous", Integrity, "The concrete hydrated role player selects more than one exact projected form";
    HYDRATED_ROLE_PLAYER_FORM_MISMATCH = "hydrated_role_player_form_mismatch", Integrity, "The hydrated role player form does not match its exact read-role projection";
    HYDRATED_ROLE_PLAYER_FORM_MISSING = "hydrated_role_player_form_missing", Integrity, "Successor hydration requires exact complete-or-reference role-player evidence";
    // Several sites use this code with different texts.
    HYDRATED_ROLE_PLAYER_LIMIT = "hydrated_role_player_limit", ResourceLimit, "Hydrated role player limit";
    // Several sites use this code with different texts.
    HYDRATED_ROLE_PLAYER_NOT_ACCEPTED = "hydrated_role_player_not_accepted", Integrity, "Hydrated role player not accepted";
    // Several sites use this code with different texts.
    HYDRATED_THING_LIMIT = "hydrated_thing_limit", ResourceLimit, "Hydrated thing limit";
    HYDRATED_TYPE_MISMATCH = "hydrated_type_mismatch", Integrity, "The provider row returned a different exact concrete type";
    IID_SET_LIMIT = "iid_set_limit", InvalidPlan, "IID-set predicate exceeds the canonical boolean-term ceiling";
    // Several sites use this code with different texts.
    INCOMPATIBLE_REACHABLE_ENDPOINT = "incompatible_reachable_endpoint", InvalidPlan, "Incompatible reachable endpoint";
    INCOMPATIBLE_ROLE_PLAYER = "incompatible_role_player", InvalidPlan, "player binding is not compatible with the relation role";
    INCOMPATIBLE_SPECIALIZATION_CARDINALITY = "incompatible_specialization_cardinality", InvalidContract, "specializing and parent role cardinality constraints have no common interval";
    INHERITED_OWNS_COLLECTION_MODE_CONFLICT = "inherited_owns_collection_mode_conflict", InvalidContract, "a direct ownership redeclaration must preserve the inherited collection mode";
    INTERCEPTOR_INTERNAL = "interceptor_internal", Internal, "Interceptor internal";
    INTERNAL_FAILURE = "internal_failure", Internal, "The operation failed inside the TypeBridge runtime";
    INVALID_ANNOTATION_PAYLOAD = "invalid_annotation_payload", InvalidContract, "annotation kind and payload do not agree";
    INVALID_ANNOTATION_SUBJECT = "invalid_annotation_subject", InvalidContract, "annotation kind does not apply to this schema subject";
    INVALID_ANNOTATION_VALUE_DOMAIN = "invalid_annotation_value_domain", InvalidContract, "annotation payload is incompatible with the attribute value domain";
    INVALID_ANSWER_LIMITS = "invalid_answer_limits", InvalidPlan, "answer policy exceeds supported execution ceilings";
    INVALID_BOOLEAN_VALUE = "invalid_boolean_value", InvalidContract, "boolean annotation value must be exactly `true` or `false`";
    INVALID_C_PROJECTION_IDENTIFIER = "invalid_c_projection_identifier", InvalidContract, "projected C name is not a bounded, non-keyword, non-reserved ASCII identifier";
    INVALID_C_SYMBOL_PREFIX = "invalid_c_symbol_prefix", InvalidContract, "C symbol prefix must be a bounded lowercase portable path outside the reserved TypeBridge runtime namespace";
    // Several sites use this code with different texts.
    INVALID_CANONICAL_SCALAR = "invalid_canonical_scalar", InvalidContract, "Invalid canonical scalar";
    // Several sites use this code with different texts.
    INVALID_CANONICAL_VALUE = "invalid_canonical_value", InvalidContract, "Invalid canonical value";
    INVALID_CARDINALITY = "invalid_cardinality", InvalidContract, "cardinality maximum is below its minimum or exactly zero";
    INVALID_CARDINALITY_SHAPE = "invalid_cardinality_shape", InvalidContract, "cardinality must be an integer or a min/max mapping";
    INVALID_CODE_RESOURCE_FINGERPRINT = "invalid_code_resource_fingerprint", Integrity, "code resource fingerprint wire metadata is inconsistent";
    INVALID_COMPLETE_ROWS = "invalid_complete_rows", InvalidPlan, "complete fetches require offset zero and no row order";
    INVALID_DECLARED_IDENTITY_FINGERPRINT = "invalid_declared_identity_fingerprint", Integrity, "declared identity fingerprint metadata is invalid";
    INVALID_DECLARED_SCHEMA = "invalid_declared_schema", InvalidContract, "declared schema reconstruction failed without a diagnostic";
    // Several sites use this code with different texts.
    INVALID_DESCRIPTOR = "invalid_descriptor", InvalidInput, "The descriptor is invalid or conflicts with a registered one";
    INVALID_DISCOVERED_TYPE = "invalid_discovered_type", InvalidInput, "Invalid discovered type";
    INVALID_DOC_ANNOTATION = "invalid_doc_annotation", InvalidContract, "documentation text must be non-empty and bounded";
    INVALID_DOUBLE_VALUE = "invalid_double_value", InvalidContract, "double annotation value is not an f64";
    INVALID_EXACTLY_ONE_WINDOW = "invalid_exactly_one_window", InvalidPlan, "exactly-one fetches require offset zero and limit one";
    // Several sites use this code with different texts.
    INVALID_FIELD_IDENTITY = "invalid_field_identity", InvalidInput, "Invalid field identity";
    // Several sites use this code with different texts.
    INVALID_FINGERPRINT_DIGEST = "invalid_fingerprint_digest", Integrity, "Invalid fingerprint digest";
    INVALID_FINGERPRINT_IDENTIFIER = "invalid_fingerprint_identifier", Integrity, "fingerprint metadata identifier is malformed";
    // Several sites use this code with different texts.
    INVALID_FUNCTION_ATTRIBUTE_IDENTITY = "invalid_function_attribute_identity", InvalidContract, "A generated function input attribute identity is not canonical";
    INVALID_FUNCTION_BODY = "invalid_function_body", InvalidContract, "Invalid function body";
    INVALID_FUNCTION_IDENTITY = "invalid_function_identity", InvalidContract, "A generated function identity is not canonical";
    INVALID_FUNCTION_RETURN_SHAPE = "invalid_function_return_shape", InvalidContract, "function returns require exactly one scalar, tuple, or stream shape";
    INVALID_FUNCTION_STREAM_RETURN = "invalid_function_stream_return", InvalidContract, "stream function returns require a non-empty bounded element list";
    INVALID_FUNCTION_TUPLE_RETURN = "invalid_function_tuple_return", InvalidContract, "tuple function returns require between two and the collection limit elements";
    INVALID_GENERATED_PACKAGE_PATH = "invalid_generated_package_path", InvalidContract, "generated package paths must be normalized relative paths";
    // Several sites use this code with different texts.
    INVALID_IID = "invalid_iid", InvalidPlan, "Invalid iid";
    INVALID_INPUT = "invalid_input", InvalidInput, "Invalid input";
    INVALID_INSTALLED_PROJECTION = "invalid_installed_projection", Integrity, "The installed projection does not match the generated model";
    INVALID_INTEGER_VALUE = "invalid_integer_value", InvalidContract, "integer annotation value is not an i64";
    INVALID_MANAGED_DECLARED_IDENTITY_FINGERPRINT = "invalid_managed_declared_identity_fingerprint", Integrity, "managed declared-identity fingerprint metadata is invalid";
    INVALID_MANAGED_SCOPE_BINDING = "invalid_managed_scope_binding", Integrity, "managed scope profile binding does not match the frozen registry";
    INVALID_MANAGED_SEMANTIC_SCHEMA_FINGERPRINT = "invalid_managed_semantic_schema_fingerprint", Integrity, "managed semantic-schema fingerprint metadata is invalid";
    // Several sites use this code with different texts.
    INVALID_MIGRATION_ASSERTION_FINGERPRINT = "invalid_migration_assertion_fingerprint", Integrity, "Invalid migration assertion fingerprint";
    INVALID_MIGRATION_IDENTITY_COMPONENT = "invalid_migration_identity_component", InvalidContract, "migration identity component must be bounded portable lowercase ASCII";
    // Several sites use this code with different texts.
    INVALID_MODEL_IDENTITY = "invalid_model_identity", InvalidInput, "Invalid model identity";
    INVALID_MODEL_PROJECTION_REFERENCE = "invalid_model_projection_reference", InvalidContract, "model facets contain a mismatched owner or token reference";
    INVALID_NAMED_SCHEMA_FACT = "invalid_named_schema_fact", InvalidContract, "named facts must be scalars or single-entry mappings";
    INVALID_NAMED_SCHEMA_FACT_BODY = "invalid_named_schema_fact_body", InvalidContract, "expanded named fact bodies must be mappings";
    INVALID_NAMED_SCHEMA_FACT_COLLECTION = "invalid_named_schema_fact_collection", InvalidContract, "named facts must be a sequence or mapping";
    INVALID_OBSERVED_INHERITANCE_ORIGIN = "invalid_observed_inheritance_origin", InvalidContract, "an inherited fact must identify an existing direct declaration";
    INVALID_OBSERVED_SERVER_DEFAULT = "invalid_observed_server_default", InvalidContract, "a server default must exactly match the selected profile's omitted interface cardinality";
    INVALID_OPERATION_INPUT = "invalid_operation_input", InvalidInput, "The operation input does not satisfy the projected model contract";
    // Several sites use this code with different texts.
    INVALID_OPERATOR_FOR_TYPE = "invalid_operator_for_type", InvalidPlan, "Invalid operator for type";
    // Several sites use this code with different texts.
    INVALID_OUTPUT_NAME = "invalid_output_name", InvalidPlan, "Invalid output name";
    INVALID_OWNS_OWNER = "invalid_owns_owner", InvalidContract, "only entity and relation types can own attributes";
    INVALID_PLAYER_ATTRIBUTES = "invalid_player_attributes", Integrity, "Provider role player attributes are outside the projected descriptor";
    INVALID_PLAYER_IDENTITY = "invalid_player_identity", InvalidInput, "A role-player identity is not canonical";
    INVALID_PLAYING_PROJECTION_REFERENCE = "invalid_playing_projection_reference", InvalidContract, "playing metadata has a mismatched role or annotation subject";
    INVALID_PLAYS_PLAYER = "invalid_plays_player", InvalidContract, "only entity and relation types can play roles";
    INVALID_PROJECTED_FUNCTION_ANNOTATION = "invalid_projected_function_annotation", InvalidContract, "function annotations require the projected function subject";
    INVALID_PROJECTED_MULTIPLICITY = "invalid_projected_multiplicity", InvalidContract, "projected multiplicity does not match its cardinality";
    INVALID_PROJECTED_OWNS_ANNOTATION = "invalid_projected_owns_annotation", InvalidContract, "owns annotations require matching exact effective owns subjects";
    INVALID_PROJECTED_REFERENCE_KEY = "invalid_projected_reference_key", InvalidContract, "reference keys require exact required-scalar complete/query key facets";
    INVALID_PROJECTED_REGEX = "invalid_projected_regex", Integrity, "The installed projection contains an invalid regular expression";
    INVALID_PROJECTED_RELATES_ANNOTATION = "invalid_projected_relates_annotation", InvalidContract, "relates annotations require matching exact effective relates subjects";
    INVALID_PROJECTED_ROLE_TOKEN = "invalid_projected_role_token", InvalidContract, "role tokens require a relation owner and entity/relation players";
    INVALID_PROJECTED_ROLE_UPCAST = "invalid_projected_role_upcast", InvalidContract, "role upcasts require an active role and unique non-empty ancestor roles";
    INVALID_PROJECTED_SCALAR = "invalid_projected_scalar", InvalidInput, "engine-projected scalar cannot be represented by the generated Rust domain";
    INVALID_PROJECTED_SUB_ANNOTATION = "invalid_projected_sub_annotation", InvalidContract, "subtype annotations require matching exact edge subjects";
    INVALID_PROJECTED_SUB_ORIGIN = "invalid_projected_sub_origin", InvalidContract, "projected subtype origin must identify its exact direct edge";
    INVALID_PROJECTED_SUB_PARENT = "invalid_projected_sub_parent", InvalidContract, "projected direct subtype edge must match the nominal parent";
    INVALID_PROJECTED_VALUE_ANNOTATION = "invalid_projected_value_annotation", InvalidContract, "attribute value annotations require matching effective value subjects";
    // Several sites use this code with different texts.
    INVALID_PROJECTION_EMISSION_PLAN = "invalid_projection_emission_plan", InvalidContract, "Invalid projection emission plan";
    INVALID_PROJECTION_HANDLER_VERSION = "invalid_projection_handler_version", InvalidContract, "projection handler version must be nonzero";
    // Several sites use this code with different texts.
    INVALID_PROJECTION_REFERENCE = "invalid_projection_reference", InvalidContract, "Invalid projection reference";
    INVALID_PROVIDER_DATETIME = "invalid_provider_datetime", InvalidContract, "provider datetime is outside its scalar grammar";
    // Several sites use this code with different texts.
    INVALID_PROVIDER_DATETIME_TZ = "invalid_provider_datetime_tz", InvalidContract, "Invalid provider datetime tz";
    // Several sites use this code with different texts.
    INVALID_PROVIDER_DATETIME_TZ_EVIDENCE = "invalid_provider_datetime_tz_evidence", InvalidContract, "Invalid provider datetime tz evidence";
    INVALID_PROVIDER_EVIDENCE = "invalid_provider_evidence", Integrity, "Invalid model evidence";
    INVALID_PYTHON_PROJECTION_IDENTIFIER = "invalid_python_projection_identifier", InvalidContract, "projected Python name is not a bounded non-keyword identifier";
    INVALID_QUERY_DIAGNOSTIC_CODE = "invalid_query_diagnostic_code", Internal, "A typed-query diagnostic code is not canonical";
    INVALID_RANGE_ANNOTATION_BOUNDS = "invalid_range_annotation_bounds", InvalidContract, "range lower bounds must be strictly less than upper bounds";
    INVALID_REFERENCE_CONSTRUCTION_POLICY = "invalid_reference_construction_policy", InvalidContract, "reference construction policy wire mismatch";
    // Several sites use this code with different texts.
    INVALID_REFERENCE_KEY_IDENTITY = "invalid_reference_key_identity", InvalidInput, "Invalid reference key identity";
    INVALID_REGEX = "invalid_regex", InvalidPlan, "regex predicate must contain a syntactically valid regular expression";
    INVALID_REGEX_ANNOTATION = "invalid_regex_annotation", InvalidContract, "regex annotation text must be non-empty and bounded";
    INVALID_REGEX_PATTERN = "invalid_regex_pattern", InvalidPlan, "validated request contains an invalid regular expression";
    INVALID_RELATES_IDENTITY = "invalid_relates_identity", InvalidContract, "a related role must be declared by its relation type";
    INVALID_ROLE_IDENTITY = "invalid_role_identity", InvalidInput, "engine-projected role identity cannot be rendered canonically";
    INVALID_ROLE_SPECIALIZATION = "invalid_role_specialization", InvalidContract, "specialized role is not declared by any ancestor relation";
    // Several sites use this code with different texts.
    INVALID_RUNTIME_PROJECTION_MAP = "invalid_runtime_projection_map", InvalidContract, "Invalid runtime projection map";
    INVALID_RUST_PROJECTION_IDENTIFIER = "invalid_rust_projection_identifier", InvalidContract, "projected Rust name is not a bounded non-keyword ASCII identifier";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_BOOLEAN = "invalid_schema_boolean", InvalidContract, "Invalid schema boolean";
    INVALID_SCHEMA_DELTA_CAPABILITY_TRANSITION = "invalid_schema_delta_capability_transition", InvalidContract, "operation-free schema deltas require an unchanged selection plus distinct capabilities and managed fingerprints";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_DELTA_CARDINALITY = "invalid_schema_delta_cardinality", InvalidContract, "Invalid schema delta cardinality";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_DELTA_FINGERPRINT = "invalid_schema_delta_fingerprint", Integrity, "Invalid schema delta fingerprint";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_DELTA_VALUE = "invalid_schema_delta_value", InvalidContract, "Invalid schema delta value";
    INVALID_SCHEMA_DOCUMENT_ID = "invalid_schema_document_id", InvalidContract, "schema document identifiers must be normalized relative paths";
    INVALID_SCHEMA_MANIFEST_DOCUMENT_ID = "invalid_schema_manifest_document_id", Integrity, "The schema-set manifest document identity is invalid";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_PLAYER_KIND = "invalid_schema_player_kind", InvalidContract, "Invalid schema player kind";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_RELATION_KIND = "invalid_schema_relation_kind", InvalidContract, "Invalid schema relation kind";
    // Several sites use this code with different texts.
    INVALID_SCHEMA_SOURCE_PATH = "invalid_schema_source_path", InvalidContract, "Invalid schema source path";
    INVALID_SCHEMA_SOURCE_SPAN = "invalid_schema_source_span", InvalidContract, "schema source spans must be ordered and one-based";
    INVALID_SCHEMA_SUB_SHAPE = "invalid_schema_sub_shape", InvalidContract, "sub must be a scalar or mapping";
    INVALID_SCHEMA_VALUE_SHAPE = "invalid_schema_value_shape", InvalidContract, "attribute value must be a scalar or mapping";
    // Several sites use this code with different texts.
    INVALID_SELECTED_SHAPE = "invalid_selected_shape", InvalidPlan, "The selected result shape does not match the query's bindings";
    INVALID_SEMANTIC_ID = "invalid_semantic_id", InvalidPlan, "Invalid semantic id";
    INVALID_SEMANTIC_SCHEMA_FINGERPRINT = "invalid_semantic_schema_fingerprint", Integrity, "semantic schema fingerprint wire metadata is inconsistent";
    // Several sites use this code with different texts.
    INVALID_SERVER_VERSION = "invalid_server_version", InvalidInput, "The server version argument is not a TypeDB version";
    INVALID_STRUCT_IDENTITY = "invalid_struct_identity", InvalidInput, "Invalid struct identity";
    INVALID_SUB_FACT = "invalid_sub_fact", InvalidContract, "subtype edges require distinct types of the same non-struct kind";
    INVALID_TYPE_FACT_KIND = "invalid_type_fact_kind", InvalidContract, "struct existence uses StructFact";
    INVALID_TYPE_PARENT_KIND = "invalid_type_parent_kind", InvalidContract, "schema subtype and supertype must have the same kind";
    INVALID_TYPEQL_BOOLEAN = "invalid_typeql_boolean", InvalidContract, "A TypeQL boolean literal is outside its canonical domain";
    INVALID_TYPEQL_CARDINALITY = "invalid_typeql_cardinality", InvalidContract, "TypeQL cardinality is outside the portable unsigned 64-bit domain";
    INVALID_TYPEQL_DATE = "invalid_typeql_date", InvalidContract, "A TypeQL date literal is outside its canonical domain";
    INVALID_TYPEQL_DATETIME = "invalid_typeql_datetime", InvalidContract, "A TypeQL datetime literal is outside its canonical domain";
    INVALID_TYPEQL_DATETIME_TZ = "invalid_typeql_datetime_tz", InvalidContract, "A TypeQL datetime-tz literal is outside its canonical domain";
    INVALID_TYPEQL_DECIMAL = "invalid_typeql_decimal", InvalidContract, "A TypeQL decimal literal is outside its canonical domain";
    INVALID_TYPEQL_DOC = "invalid_typeql_doc", InvalidContract, "TypeQL documentation decoding failed";
    INVALID_TYPEQL_DOUBLE = "invalid_typeql_double", InvalidContract, "A TypeQL double literal is outside its canonical domain";
    INVALID_TYPEQL_DURATION = "invalid_typeql_duration", InvalidContract, "A TypeQL duration literal is outside its canonical domain";
    INVALID_TYPEQL_FUNCTION_BODY_SPAN = "invalid_typeql_function_body_span", InvalidContract, "TypeQL function body span is outside the original source";
    INVALID_TYPEQL_INTEGER = "invalid_typeql_integer", InvalidContract, "A TypeQL integer literal is outside its canonical domain";
    INVALID_TYPEQL_LITERAL = "invalid_typeql_literal", InvalidContract, "A TypeQL literal is outside its canonical domain";
    INVALID_TYPEQL_META_KEY = "invalid_typeql_meta_key", InvalidContract, "TypeQL metadata key decoding failed";
    INVALID_TYPEQL_META_VALUE = "invalid_typeql_meta_value", InvalidContract, "TypeQL metadata value decoding failed";
    INVALID_TYPEQL_OWNED_KIND = "invalid_typeql_owned_kind", InvalidContract, "TypeQL owns targets must be attribute types";
    INVALID_TYPEQL_REGEX = "invalid_typeql_regex", InvalidContract, "TypeQL regex decoding failed";
    INVALID_TYPEQL_SCHEMA = "invalid_typeql_schema", InvalidContract, "TypeQL schema parsing failed";
    INVALID_TYPEQL_SOURCE_SPAN = "invalid_typeql_source_span", InvalidContract, "TypeQL parser returned a source span outside the original input";
    INVALID_TYPEQL_STRING = "invalid_typeql_string", InvalidContract, "A TypeQL string literal is outside its canonical domain";
    INVALID_TYPESCRIPT_PROJECTION_IDENTIFIER = "invalid_typescript_projection_identifier", InvalidContract, "projected TypeScript name is not a bounded non-keyword identifier";
    INVALID_UNSIGNED_INTEGER = "invalid_unsigned_integer", InvalidContract, "value must be an unsigned integer";
    JSON_VALUE_INVALID = "json_value_invalid", InvalidInput, "A JSON value does not spell a value of its value type as TypeDB writes or reads it";
    KEY_ANNOTATION_CONFLICT = "key_annotation_conflict", InvalidContract, "key cannot be combined with unique or cardinality";
    LEGACY_WRITER_DATA_PLAN_SHAPE = "legacy_writer_data_plan_shape", InvalidContract, "legacy writer guard contradicts its frozen schema";
    LIFECYCLE_HOOK_FAILED = "lifecycle_hook_failed", Internal, "A lifecycle hook failed";
    LIFECYCLE_HOOK_REJECTED = "lifecycle_hook_rejected", InvalidInput, "A lifecycle hook rejected the operation";
    LINT_CLEAR_PRODUCT = "lint_clear_product", InvalidPlan, "a statement clears two fields or roles of one thing that it can own or play several of: TypeDB answers a row per combination of their values and runs every later write once per row";
    LINT_DELETED_VALUE = "lint_deleted_value", InvalidPlan, "a value of a deleted thing is first read after its delete: TypeDB answers the value the match read before the delete";
    LINT_DISCONNECTED = "lint_disconnected", InvalidPlan, "things of the leading match that no pattern connects: TypeDB answers every combination of their matches; cross declares the product meant";
    LINT_SET_VALUES = "lint_set_values", InvalidPlan, "an update writes a value that can differ between two rows of the same thing: TypeDB writes each row in turn and the last row's value stays";
    LINT_WINDOW_ORDER = "lint_window_order", InvalidPlan, "a limit or offset cuts rows whose order is not fixed: no sort since the last match or reduce, or a sort that can tie";
    LINT_WRITE_PER_ROW = "lint_write_per_row", InvalidPlan, "an insert or put after a match reads nothing the matched rows differ by: it writes the same once per row";
    LITERAL_TYPE_MISMATCH = "literal_type_mismatch", InvalidPlan, "typed comparisons require the same scalar value type, including numeric types; use the generic Plan builder or raw TypeQL for TypeDB cross-numeric-type semantics";
    MALFORMED_CANONICAL_JSON = "malformed_canonical_json", InvalidContract, "input is not valid canonical JSON";
    MALFORMED_CAPABILITY_ID = "malformed_capability_id", InvalidContract, "capability ID must be a bounded lowercase namespaced identifier";
    // Several sites use this code with different texts.
    MALFORMED_DESCRIPTOR_ID = "malformed_descriptor_id", InvalidPlan, "Malformed descriptor id";
    MALFORMED_DIAGNOSTIC = "malformed_diagnostic", InvalidPlan, "match-request diagnostic is not valid diagnostic JSON";
    MALFORMED_HYDRATED_ATTRIBUTES = "malformed_hydrated_attributes", ResultDecode, "TypeDB wildcard hydration attributes are malformed";
    MALFORMED_HYDRATED_DESCRIPTOR = "malformed_hydrated_descriptor", ResultDecode, "hydration role owner is not a valid relation descriptor";
    MALFORMED_HYDRATED_ROLE_PLAYER = "malformed_hydrated_role_player", ResultDecode, "TypeDB nested hydration role player is malformed";
    MALFORMED_HYDRATED_ROLES = "malformed_hydrated_roles", ResultDecode, "TypeDB nested role hydration is malformed";
    MALFORMED_HYDRATION_DOCUMENT = "malformed_hydration_document", ResultDecode, "hydration document does not match the typed evidence shape";
    // Several sites use this code with different texts.
    MALFORMED_ID = "malformed_id", InvalidContract, "Malformed id";
    MALFORMED_MANAGED_SCOPE_ID = "malformed_managed_scope_id", InvalidContract, "managed scope ID is empty or exceeds the canonical string limit";
    MALFORMED_PAGE_REMATCH_BINDING = "malformed_page_rematch_binding", ResultDecode, "page re-match omitted a required positive binding";
    MALFORMED_PAGE_REMATCH_DOCUMENT = "malformed_page_rematch_document", ResultDecode, "page re-match document does not match the typed evidence shape";
    MALFORMED_PROJECTED_CREATE = "malformed_projected_create", InvalidInput, "generated create payload has an invalid projected shape";
    MALFORMED_PROJECTED_HYDRATION = "malformed_projected_hydration", Integrity, "generated hydration payload has an invalid projected shape";
    MALFORMED_PROJECTION_COMPONENT_ID = "malformed_projection_component_id", InvalidContract, "projection component ID must be a bounded lowercase namespaced identifier";
    // Several sites use this code with different texts.
    MALFORMED_PROVIDER_CONCEPT_ID = "malformed_provider_concept_id", ResultDecode, "Malformed provider concept id";
    MALFORMED_REDUCTION_ROW = "malformed_reduction_row", ResultDecode, "provider reduction evidence references an unexpected concrete descriptor";
    MALFORMED_ROOT_ROW = "malformed_root_row", ResultDecode, "distinct-root row does not match the typed evidence shape";
    // Several sites use this code with different texts.
    MALFORMED_SOLUTION_ROW = "malformed_solution_row", ResultDecode, "Malformed solution row";
    MALFORMED_TUPLE_ROW = "malformed_tuple_row", ResultDecode, "provider tuple proof row does not match the typed evidence shape";
    MALFORMED_YAML = "malformed_yaml", InvalidContract, "invalid YAML in";
    MANAGER_BATCH_LIMIT = "manager_batch_limit", ResourceLimit, "Batch ordinal exceeds its scalar domain";
    MANAGER_EMPTY_DELETE = "manager_empty_delete", InvalidPlan, "A deletion plan requires at least one IID";
    MANAGER_EMPTY_WRITE = "manager_empty_write", InvalidContract, "A write plan requires at least one row";
    // Several sites use this code with different texts.
    MANAGER_FIELD_AUTHORITY_MISMATCH = "manager_field_authority_mismatch", InvalidPlan, "Manager field authority mismatch";
    // Several sites use this code with different texts.
    MANAGER_FIELD_UNKNOWN = "manager_field_unknown", InvalidPlan, "Manager field unknown";
    // Several sites use this code with different texts.
    MANAGER_FILTER_ALLOCATION_EXHAUSTED = "manager_filter_allocation_exhausted", ResourceLimit, "Manager filter allocation exhausted";
    // Several sites use this code with different texts.
    MANAGER_FILTER_ATTRIBUTE_VALUE_LIMIT = "manager_filter_attribute_value_limit", ResourceLimit, "Manager filter attribute value limit";
    MANAGER_FILTER_OPERATOR_INVALID = "manager_filter_operator_invalid", InvalidPlan, "A manager filter operator is not a TypeQL comparator";
    // Several sites use this code with different texts.
    MANAGER_FILTER_PREDICATE_LIMIT = "manager_filter_predicate_limit", ResourceLimit, "Manager filter predicate limit";
    // Several sites use this code with different texts.
    MANAGER_FILTER_QUERY_SHAPE_INVALID = "manager_filter_query_shape_invalid", InvalidPlan, "Manager filter query shape invalid";
    MANAGER_FILTER_REQUIRES_FIELD_TOKEN = "manager_filter_requires_field_token", InvalidInput, "A manager predicate requires one generated field token";
    MANAGER_FILTER_WRITE_REQUIRES_EXACT_MODEL = "manager_filter_write_requires_exact_model", InvalidInput, "Filtered mutations require an exact model scope";
    MANAGER_FIRST_IDENTITY_NOT_UNIQUE = "manager_first_identity_not_unique", Integrity, "Identity-proven manager first matched multiple exact-model IIDs";
    // Several sites use this code with different texts.
    MANAGER_FIRST_REQUIRES_IDENTITY = "manager_first_requires_identity", InvalidInput, "Manager first requires identity";
    // Several sites use this code with different texts.
    MANAGER_HYDRATION_LAYOUT = "manager_hydration_layout", Integrity, "The manager result does not have one root";
    MANAGER_IDENTITY_MISSING = "manager_identity_missing", InvalidPlan, "Manager identity missing";
    MANAGER_IID_CARDINALITY_INVALID = "manager_iid_cardinality_invalid", Integrity, "A manager IID lookup returned multiple roots";
    MANAGER_KEY_MISSING = "manager_key_missing", InvalidContract, "Every keyed put row requires each scalar key";
    // Several sites use this code with different texts.
    MANAGER_PLAN_AUTHORITY_UNAVAILABLE = "manager_plan_authority_unavailable", InvalidPlan, "Manager plan authority unavailable";
    MANAGER_PLAN_INVARIANT = "manager_plan_invariant", Internal, "A manager plan was built in a shape the manager never builds";
    MANAGER_PLAYER_IDENTITY_MISSING = "manager_player_identity_missing", InvalidPlan, "A role player requires an IID or key";
    MANAGER_PROXY_DYNAMIC_DEPENDENCIES = "manager_proxy_dynamic_dependencies", UnsupportedCapability, "The effective proxy query limits require an unsupported write dependency graph";
    MANAGER_QUERY_INPUT = "manager_query_input", InvalidInput, "The deletion input size cannot be accounted";
    MANAGER_REDUCER_INPUT_MISSING = "manager_reducer_input_missing", InvalidPlan, "This manager reduction requires a field";
    MANAGER_REDUCER_UNKNOWN = "manager_reducer_unknown", InvalidPlan, "The manager aggregate has an unknown reduction";
    // Several sites use this code with different texts.
    MANAGER_RESULT_SHAPE = "manager_result_shape", ResultDecode, "Manager result shape";
    // Several sites use this code with different texts.
    MANAGER_ROLE_UNKNOWN = "manager_role_unknown", InvalidPlan, "Manager role unknown";
    // Several sites use this code with different texts.
    MANAGER_TYPE_UNKNOWN = "manager_type_unknown", InvalidPlan, "Manager type unknown";
    MANAGER_VALUE_INVALID = "manager_value_invalid", InvalidPlan, "A manager value is outside its canonical scalar domain";
    MANAGER_WRITE_OPERATION = "manager_write_operation", InvalidPlan, "Single dynamic writes require insert, put or update";
    MAPPED_RESULT_REFUSED = "mapped_result_refused", Integrity, "The binding cannot publish this result";
    MAPPER_REJECTED = "mapper_rejected", InvalidInput, "private mapper input";
    MIGRATION_ADOPTED_EXTENSION_DRIFT = "migration_adopted_extension_drift", Integrity, "live released-only schema extensions differ from adopted-genesis authority";
    MIGRATION_ADOPTED_EXTENSION_EXPORT_FAILED = "migration_adopted_extension_export_failed", InvalidContract, "managed database schema cannot be exported for released-extension verification";
    MIGRATION_ADOPTED_GENESIS_NOT_UTF8 = "migration_adopted_genesis_not_utf8", InvalidContract, "stored adopted genesis is not valid UTF-8";
    MIGRATION_ADOPTED_GENESIS_RUNNER_MISMATCH = "migration_adopted_genesis_runner_mismatch", InvalidContract, "runner genesis does not match the stored adopted-genesis authority";
    MIGRATION_ADOPTION_AUTHORITY_INCOMPLETE = "migration_adoption_authority_incomplete", Integrity, "adopted genesis and one sole-root legacy bridge must be present together";
    MIGRATION_ADOPTION_AUTHORITY_PRESENCE_UNREADABLE = "migration_adoption_authority_presence_unreadable", Integrity, "canonical adoption-authority presence cannot be inspected";
    MIGRATION_APPLY_APPROVAL_REQUIRED = "migration_apply_approval_required", InvalidContract, "manifest safety requires an approval bound to this exact transition";
    MIGRATION_APPLY_ASSERTION_BEFORE_BACKFILL = "migration_apply_assertion_before_backfill", InvalidContract, "assertion evidence cannot precede a backfill group";
    MIGRATION_APPLY_ASSERTION_BEFORE_DATA = "migration_apply_assertion_before_data", InvalidContract, "assertion evidence cannot precede a data step";
    MIGRATION_APPLY_CAPABILITY_CONTEXT_MISMATCH = "migration_apply_capability_context_mismatch", InvalidContract, "schema and lowering contexts must expose the same capability set";
    MIGRATION_APPLY_DIVERGENT_FRONTIER = "migration_apply_divergent_frontier", Integrity, "applied frontier does not identify one exact managed schema state";
    MIGRATION_APPLY_DUPLICATE_EFFECT = "migration_apply_duplicate_effect", Integrity, "two migrations in the apply outcome supply the same ordinary effect";
    MIGRATION_APPLY_GROUP_ASSERTION_MISMATCH = "migration_apply_group_assertion_mismatch", Integrity, "validated assertion evidence differs from its persisted step";
    MIGRATION_APPLY_GROUP_ORPHAN_ASSERTION = "migration_apply_group_orphan_assertion", InvalidContract, "transaction grouping ended with assertions that have no schema delta";
    MIGRATION_APPLY_GROUP_SOURCE_STATE_MISMATCH = "migration_apply_group_source_state_mismatch", Integrity, "validated assertion source differs from the following delta source";
    // Several sites use this code with different texts.
    MIGRATION_APPLY_GROUP_STEP_KIND_MISMATCH = "migration_apply_group_step_kind_mismatch", Integrity, "Migration apply group step kind mismatch";
    MIGRATION_APPLY_JOIN_UNREACHABLE = "migration_apply_join_unreachable", Integrity, "no parent of the join continues the applied frontier";
    MIGRATION_APPLY_LOWERING_PROFILE_MISMATCH = "migration_apply_lowering_profile_mismatch", InvalidContract, "manifest lowering profile differs from the explicit execution binding";
    MIGRATION_APPLY_MANIFEST_REPLAY_MISMATCH = "migration_apply_manifest_replay_mismatch", Integrity, "independent apply-plan replay differs from the verified manifest target";
    MIGRATION_APPLY_MISSING_FRONTIER_MANIFEST = "migration_apply_missing_frontier_manifest", Integrity, "applied frontier identity has no verified manifest";
    MIGRATION_APPLY_MISSING_VERIFIED_MANIFEST = "migration_apply_missing_verified_manifest", Integrity, "history planning returned an identity without a verified manifest";
    MIGRATION_APPLY_ORPHAN_ASSERTION = "migration_apply_orphan_assertion", InvalidContract, "assertion steps must be immediately followed by a schema delta";
    MIGRATION_APPLY_PREVIEW_NOT_EXECUTABLE = "migration_apply_preview_not_executable", InvalidContract, "a provider-free forward preview carries no execution authority";
    MIGRATION_APPLY_SAFETY_POLICY_REJECTED = "migration_apply_safety_policy_rejected", InvalidContract, "explicit apply policy rejects a manifest safety classification";
    MIGRATION_APPLY_SCHEMA_CHAIN_MISMATCH = "migration_apply_schema_chain_mismatch", Integrity, "planned manifest source schema does not continue the applied chain";
    MIGRATION_APPLY_STATE_CHAIN_MISMATCH = "migration_apply_state_chain_mismatch", Integrity, "planned manifest source state does not continue the applied chain";
    MIGRATION_APPLY_TARGET_SUPERSEDED = "migration_apply_target_superseded", Integrity, "the target builds on a migration an applied join superseded";
    MIGRATION_APPROVAL_INDEX_INVALID = "migration_approval_index_invalid", InvalidInput, "Migration approval index invalid";
    MIGRATION_APPROVAL_NOT_REQUIRED = "migration_approval_not_required", InvalidInput, "Migration approval not required";
    MIGRATION_APPROVAL_PLAN_MISMATCH = "migration_approval_plan_mismatch", InvalidContract, "the approval was built for another migration plan";
    MIGRATION_APPROVAL_POLICY_REJECTED = "migration_approval_policy_rejected", InvalidInput, "Migration approval policy rejected";
    MIGRATION_ASSERTION_BINDING_ID_OUT_OF_RANGE = "migration_assertion_binding_id_out_of_range", ResourceLimit, "binding ID exceeds the supported structural ceiling";
    MIGRATION_ASSERTION_BINDING_LIMIT = "migration_assertion_binding_limit", ResourceLimit, "assertion binding count is empty or exceeds the structural ceiling";
    MIGRATION_ASSERTION_BINDING_NOT_POSITIVE = "migration_assertion_binding_not_positive", InvalidContract, "an output binding must be positively established at the root";
    MIGRATION_ASSERTION_BINDING_NOT_SCALAR = "migration_assertion_binding_not_scalar", InvalidContract, "value operand binding has no uniform attribute scalar domain";
    MIGRATION_ASSERTION_BINDING_NOT_USED = "migration_assertion_binding_not_used", InvalidContract, "every declared binding must be referenced by an assertion pattern";
    MIGRATION_ASSERTION_BINDINGS_NOT_DENSE = "migration_assertion_bindings_not_dense", InvalidContract, "assertion binding IDs must be ordered dense zero-based ordinals";
    MIGRATION_ASSERTION_CAPABILITY_MISMATCH = "migration_assertion_capability_mismatch", Integrity, "assertion required capabilities are not syntax-derived";
    // Several sites use this code with different texts.
    MIGRATION_ASSERTION_DECLARED_IDENTITY_MISMATCH = "migration_assertion_declared_identity_mismatch", Integrity, "Migration assertion declared identity mismatch";
    MIGRATION_ASSERTION_DISCONNECTED_TOPOLOGY = "migration_assertion_disconnected_topology", InvalidContract, "positive assertion bindings form a disconnected cross join";
    MIGRATION_ASSERTION_DUPLICATE_BINDING_SET_MEMBER = "migration_assertion_duplicate_binding_set_member", InvalidContract, "A migration assertion binding set repeats a member";
    MIGRATION_ASSERTION_DUPLICATE_VARIABLE = "migration_assertion_duplicate_variable", InvalidContract, "assertion query variables must be unique";
    MIGRATION_ASSERTION_EMPTY_DOMAIN = "migration_assertion_empty_domain", InvalidContract, "schema validation reduced a binding to an empty runtime domain";
    MIGRATION_ASSERTION_EMPTY_NEGATED_DOMAIN = "migration_assertion_empty_negated_domain", InvalidContract, "negated pattern has an impossible schema domain";
    MIGRATION_ASSERTION_INVALID_VARIABLE = "migration_assertion_invalid_variable", InvalidContract, "query variable must be a bounded lowercase identifier";
    // Several sites use this code with different texts.
    MIGRATION_ASSERTION_INVALID_WITNESS = "migration_assertion_invalid_witness", InvalidContract, "Migration assertion invalid witness";
    MIGRATION_ASSERTION_MANAGED_SEMANTIC_MISMATCH = "migration_assertion_managed_semantic_mismatch", Integrity, "assertion managed semantic fingerprint does not match validation state";
    MIGRATION_ASSERTION_NEGATION_TERM_LIMIT = "migration_assertion_negation_term_limit", ResourceLimit, "negation is empty or exceeds the boolean-term ceiling";
    MIGRATION_ASSERTION_NEGATION_UNBOUND_BINDING = "migration_assertion_negation_unbound_binding", InvalidContract, "negation-local reference is not positively established in its body";
    MIGRATION_ASSERTION_NO_OUTPUTS = "migration_assertion_no_outputs", InvalidContract, "provider execution requires at least one selected evidence binding";
    MIGRATION_ASSERTION_NONUNIFORM_VALUE_DOMAIN = "migration_assertion_nonuniform_value_domain", InvalidContract, "binding domain mixes incompatible scalar domains";
    MIGRATION_ASSERTION_OUTPUT_LIMIT = "migration_assertion_output_limit", ResourceLimit, "assertion output count exceeds the structural ceiling";
    MIGRATION_ASSERTION_PATTERN_DEPTH_LIMIT = "migration_assertion_pattern_depth_limit", ResourceLimit, "assertion pattern depth exceeds the structural ceiling";
    MIGRATION_ASSERTION_PATTERN_LIMIT = "migration_assertion_pattern_limit", ResourceLimit, "assertion root conjunction is empty or exceeds the term ceiling";
    MIGRATION_ASSERTION_PATTERN_NODE_LIMIT = "migration_assertion_pattern_node_limit", ResourceLimit, "assertion pattern count exceeds the structural ceiling";
    MIGRATION_ASSERTION_PROVIDER_STREAM_NOT_EXHAUSTED = "migration_assertion_provider_stream_not_exhausted", InvalidContract, "provider stopped before the bounded assertion reached its terminal frame";
    // Several sites use this code with different texts.
    MIGRATION_ASSERTION_RESULT_COLUMN_MISMATCH = "migration_assertion_result_column_mismatch", InvalidContract, "Migration assertion result column mismatch";
    // Several sites use this code with different texts.
    MIGRATION_ASSERTION_RESULT_CONCEPT_MALFORMED = "migration_assertion_result_concept_malformed", InvalidContract, "Migration assertion result concept malformed";
    MIGRATION_ASSERTION_RESULT_DOMAIN_MISSING = "migration_assertion_result_domain_missing", InvalidContract, "derived output binding has no validated type domain";
    MIGRATION_ASSERTION_RESULT_NOT_ROW = "migration_assertion_result_not_row", InvalidContract, "provider returned a document for a selected-row assertion";
    MIGRATION_ASSERTION_RESULT_ROW_MALFORMED = "migration_assertion_result_row_malformed", InvalidContract, "provider row must be a JSON object keyed by selected variables";
    MIGRATION_ASSERTION_RESULT_TYPE_MISMATCH = "migration_assertion_result_type_mismatch", InvalidContract, "provider concept type lies outside the derived row-schema domain";
    MIGRATION_ASSERTION_RESULT_VALUE_MALFORMED = "migration_assertion_result_value_malformed", InvalidContract, "provider attribute value is outside its declared canonical scalar domain";
    MIGRATION_ASSERTION_ROLE_PLAYER_LIMIT = "migration_assertion_role_player_limit", ResourceLimit, "links pattern has no players or exceeds the term ceiling";
    MIGRATION_ASSERTION_ROLE_RELATION_MISMATCH = "migration_assertion_role_relation_mismatch", InvalidContract, "links role is not effective on the declared relation";
    MIGRATION_ASSERTION_SOURCE_DECLARED_IDENTITY_MISMATCH = "migration_assertion_source_declared_identity_mismatch", Integrity, "provider source state does not match the full declaration used by resolution";
    MIGRATION_ASSERTION_SOURCE_MANAGED_SEMANTIC_MISMATCH = "migration_assertion_source_managed_semantic_mismatch", Integrity, "provider source state does not match the validated managed semantic schema";
    MIGRATION_ASSERTION_STEP_EXPECTATION_MISMATCH = "migration_assertion_step_expectation_mismatch", InvalidContract, "persisted migration assertions support only the no-rows expectation";
    MIGRATION_ASSERTION_STRUCTURAL_LIMITS_MISMATCH = "migration_assertion_structural_limits_mismatch", ResourceLimit, "execution must use the exact structural policy used during validation";
    MIGRATION_ASSERTION_TYPEQL_SHAPE = "migration_assertion_typeql_shape", InvalidContract, "validated assertion cannot be lowered to TypeQL";
    MIGRATION_ASSERTION_UNCLASSIFIED_BINDING = "migration_assertion_unclassified_binding", InvalidContract, "every binding must be an output or a hidden witness";
    MIGRATION_ASSERTION_UNKNOWN_ATTRIBUTE = "migration_assertion_unknown_attribute", InvalidContract, "has pattern references an attribute outside the resolved schema";
    MIGRATION_ASSERTION_UNKNOWN_BINDING = "migration_assertion_unknown_binding", InvalidContract, "assertion pattern references an undeclared binding";
    MIGRATION_ASSERTION_UNKNOWN_EXPECTATION = "migration_assertion_unknown_expectation", InvalidContract, "assertion expectation is not supported";
    MIGRATION_ASSERTION_UNKNOWN_RELATION = "migration_assertion_unknown_relation", InvalidContract, "links pattern relation is absent or not relation-kind";
    MIGRATION_ASSERTION_UNKNOWN_ROLE = "migration_assertion_unknown_role", InvalidContract, "links pattern references a role outside the resolved schema";
    MIGRATION_ASSERTION_UNKNOWN_TYPE = "migration_assertion_unknown_type", InvalidContract, "isa pattern references a type outside the resolved schema";
    // Several sites use this code with different texts.
    MIGRATION_ASSERTION_VALIDATION_LIMIT = "migration_assertion_validation_limit", InvalidContract, "Migration assertion validation limit";
    MIGRATION_ASSERTION_VALUE_COMPARATOR_UNSUPPORTED = "migration_assertion_value_comparator_unsupported", InvalidContract, "ordered comparisons require a provider-orderable scalar domain";
    MIGRATION_ASSERTION_VALUE_DOMAIN_MISMATCH = "migration_assertion_value_domain_mismatch", InvalidContract, "value comparison operands have different scalar domains";
    MIGRATION_ASSERTION_WIRE_MISMATCH = "migration_assertion_wire_mismatch", Integrity, "assertion bytes normalize after trusted reconstruction";
    MIGRATION_ASSERTION_WITNESS_IS_OUTPUT = "migration_assertion_witness_is_output", InvalidContract, "a hidden witness cannot also be an output binding";
    MIGRATION_BACKFILL_BATCH_ROWS_OUT_OF_RANGE = "migration_backfill_batch_rows_out_of_range", ResourceLimit, "backfill batch rows must be nonzero and within the common ceiling";
    MIGRATION_BACKFILL_CONTRACT_MISMATCH = "migration_backfill_contract_mismatch", Integrity, "backfill plan claims differ from constructor-derived canonical claims";
    MIGRATION_BACKFILL_COUNT_MISMATCH = "migration_backfill_count_mismatch", InvalidContract, "backfill matched count must equal changed plus skipped counts";
    MIGRATION_BACKFILL_FORMAT_UNSUPPORTED = "migration_backfill_format_unsupported", InvalidContract, "backfill plan format is not supported";
    MIGRATION_BACKFILL_GENERATION_SCHEMA_DRIFT = "migration_backfill_generation_schema_drift", InvalidContract, "backfill authoring requires current Split-YAML to equal the committed head";
    MIGRATION_BACKFILL_HISTORICAL_AUTHORING = "migration_backfill_historical_authoring", InvalidContract, "format 1 is historical only; regenerate with explicit isa or isa! mode (format 2)";
    MIGRATION_BACKFILL_HISTORICAL_EXECUTION_REQUIRES_OPEN_PLAN = "migration_backfill_historical_execution_requires_open_plan", InvalidContract, "format-1 backfill execution requires an exact interrupted open plan; regenerate new work with explicit isa or isa! mode (format 2)";
    MIGRATION_BACKFILL_OWNER_KIND_INVALID = "migration_backfill_owner_kind_invalid", InvalidContract, "backfill owner must be an entity or relation type";
    MIGRATION_BACKFILL_REVERSE_UNSUPPORTED = "migration_backfill_reverse_unsupported", InvalidContract, "backfill reverse program is not supported";
    MIGRATION_BACKFILL_SAME_ATTRIBUTE = "migration_backfill_same_attribute", InvalidContract, "backfill source and destination attributes must differ";
    MIGRATION_BACKFILL_TYPE_MATCH_MODE = "migration_backfill_type_match_mode", InvalidContract, "format 2 requires explicit mode isa or isa!; historical format 1 has no mode field";
    MIGRATION_BACKFILL_ZERO_TRANSACTION_GROUPS = "migration_backfill_zero_transaction_groups", InvalidContract, "terminal backfill evidence must include at least one transaction group";
    MIGRATION_CATALOG_ENCODING_FAILED = "migration_catalog_encoding_failed", Internal, "Migration catalog encoding failed";
    MIGRATION_CATALOG_RUNTIME_CONTEXT_REQUIRED = "migration_catalog_runtime_context_required", InvalidContract, "migration planning requires a catalog opened under generated authority";
    MIGRATION_CATALOG_VERIFY_EMPTY_HISTORY = "migration_catalog_verify_empty_history", Integrity, "read-only catalog verification requires a replay-verified genesis manifest";
    MIGRATION_CATALOG_VERIFY_EXPORT_FAILED = "migration_catalog_verify_export_failed", Integrity, "managed database schema export failed during read-only catalog verification";
    MIGRATION_CATALOG_VERIFY_MIXED_AUTHORITY = "migration_catalog_verify_mixed_authority", Integrity, "applied migration authority changed during read-only catalog verification";
    MIGRATION_DATA_EVENT_FOREIGN_MANIFEST = "migration_data_event_foreign_manifest", Integrity, "data event names a manifest outside the open plan";
    MIGRATION_DATA_EVENT_FOREIGN_STEP = "migration_data_event_foreign_step", Integrity, "data event names a step outside the verified manifest";
    MIGRATION_DATA_EVENT_IDENTITY = "migration_data_event_identity", Integrity, "data event is not bound to a reversible verified step, direction and scope";
    // Several sites use this code with different texts.
    MIGRATION_DATA_EVENT_MISMATCH = "migration_data_event_mismatch", Integrity, "Migration data event mismatch";
    MIGRATION_DATA_GENERATION_SCHEMA_DRIFT = "migration_data_generation_schema_drift", InvalidContract, "data authoring requires current Split-YAML to equal the committed head";
    MIGRATION_DATA_JOURNAL_REQUIRED = "migration_data_journal_required", UnsupportedCapability, "data steps require a journal with atomic data-event support";
    MIGRATION_DATA_KIND_MISMATCH = "migration_data_kind_mismatch", InvalidContract, "data step has the wrong kind";
    MIGRATION_DATA_MARKER_ANSWER = "migration_data_marker_answer", Integrity, "data marker program must return one matched-count answer";
    // Several sites use this code with different texts.
    MIGRATION_DATA_MARKER_DRIFT = "migration_data_marker_drift", Integrity, "Migration data marker drift";
    MIGRATION_DATA_MARKER_IDENTITY = "migration_data_marker_identity", Integrity, "completion marker has a foreign or malformed compound identity";
    MIGRATION_DATA_MARKER_WRITE = "migration_data_marker_write", Integrity, "data marker mutation did not affect exactly one marker";
    MIGRATION_DATA_PLAN_FORMAT = "migration_data_plan_format", InvalidContract, "data steps require query-plan v3";
    MIGRATION_DATA_PLAN_INPUTS = "migration_data_plan_inputs", InvalidContract, "migration data plans cannot require invocation inputs";
    MIGRATION_DATA_PLAN_SCHEMA_MISMATCH = "migration_data_plan_schema_mismatch", Integrity, "data plan does not bind its historical intermediate schema";
    // Several sites use this code with different texts.
    MIGRATION_DATA_PROVIDER_REQUIRED = "migration_data_provider_required", UnsupportedCapability, "Migration data provider required";
    MIGRATION_DATA_STEP_IDENTITY = "migration_data_step_identity", Integrity, "data step is absent from its verified manifest";
    MIGRATION_DATA_STEPS_EMPTY = "migration_data_steps_empty", InvalidContract, "data migration requires at least one step";
    MIGRATION_DATA_TYPEQL_EMPTY = "migration_data_typeql_empty", InvalidContract, "migration data TypeQL must not be empty";
    MIGRATION_DISCOVERY_DIRECTORY_UNREADABLE = "migration_discovery_directory_unreadable", InvalidContract, "canonical migration directory cannot be read";
    MIGRATION_DISCOVERY_DIVERGENT_MERGE_SOURCES = "migration_discovery_divergent_merge_sources", InvalidContract, "merge manifest parents reached different verified target states";
    MIGRATION_DISCOVERY_DUPLICATE_ID = "migration_discovery_duplicate_id", InvalidContract, "two canonical migration files claim the same migration identity";
    MIGRATION_DISCOVERY_EMPTY_STEM = "migration_discovery_empty_stem", InvalidContract, "canonical migration filename has an empty manifest-name stem";
    MIGRATION_DISCOVERY_ENTRY_LIMIT = "migration_discovery_entry_limit", ResourceLimit, "canonical migration directory exceeds the entry ceiling";
    MIGRATION_DISCOVERY_FILE_OVERSIZED = "migration_discovery_file_oversized", ResourceLimit, "canonical migration file exceeds the document byte ceiling";
    MIGRATION_DISCOVERY_FILE_UNREADABLE = "migration_discovery_file_unreadable", InvalidContract, "canonical migration file cannot be read";
    MIGRATION_DISCOVERY_FILENAME_MANIFEST_MISMATCH = "migration_discovery_filename_manifest_mismatch", InvalidContract, "filename stem does not equal the verified manifest name";
    MIGRATION_DISCOVERY_HISTORY_LIMIT = "migration_discovery_history_limit", ResourceLimit, "canonical migration history exceeds the aggregate byte ceiling";
    MIGRATION_DISCOVERY_NESTED_AUTHORITY = "migration_discovery_nested_authority", InvalidContract, "nested directories cannot contain canonical migration authority";
    MIGRATION_DISCOVERY_NON_REGULAR_ENTRY = "migration_discovery_non_regular_entry", InvalidContract, "canonical migration directory contains a non-regular entry";
    MIGRATION_DISCOVERY_NON_UTF8_FILENAME = "migration_discovery_non_utf8_filename", InvalidContract, "canonical migration filename is not valid UTF-8";
    MIGRATION_DISCOVERY_UNKNOWN_FORMAT = "migration_discovery_unknown_format", InvalidContract, "canonical migration format is absent or unsupported";
    MIGRATION_DISCOVERY_UNKNOWN_PARENT = "migration_discovery_unknown_parent", InvalidContract, "canonical migration references a parent absent from the directory";
    MIGRATION_DISCOVERY_VERIFIER_BYTES_MISMATCH = "migration_discovery_verifier_bytes_mismatch", InvalidContract, "injected verifier returned an artifact for different bytes";
    MIGRATION_DYNAMIC_FUNCTION_REFERENCE = "migration_dynamic_function_reference", InvalidContract, "function body uses a dynamic type position; static schema dependencies are required";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_AMBIGUOUS_BACKFILL_STATE = "migration_execution_ambiguous_backfill_state", Integrity, "Migration execution ambiguous backfill state";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_AMBIGUOUS_GROUP_STATE = "migration_execution_ambiguous_group_state", Integrity, "Migration execution ambiguous group state";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_APPLIED_EVIDENCE_MISMATCH = "migration_execution_applied_evidence_mismatch", Integrity, "Migration execution applied evidence mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_APPLIED_GROUP_MISMATCH = "migration_execution_applied_group_mismatch", Integrity, "Migration execution applied group mismatch";
    MIGRATION_EXECUTION_APPLIED_LEDGER_MISMATCH = "migration_execution_applied_ledger_mismatch", Integrity, "applied ledger identities are duplicated or not strictly ordered";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_APPLIED_ORDER_MISMATCH = "migration_execution_applied_order_mismatch", Integrity, "Migration execution applied order mismatch";
    MIGRATION_EXECUTION_BACKFILL_COMPLETION_MISMATCH = "migration_execution_backfill_completion_mismatch", Integrity, "committed backfill event requires exact terminal plan evidence";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_BACKFILL_COMPLETION_MISSING = "migration_execution_backfill_completion_missing", Integrity, "Migration execution backfill completion missing";
    MIGRATION_EXECUTION_BACKFILL_FORMAL_ADVANCE = "migration_execution_backfill_formal_advance", InvalidContract, "a data backfill cannot advance as a formal-only operation";
    MIGRATION_EXECUTION_BACKFILL_OBSERVATION_LIMIT = "migration_execution_backfill_observation_limit", ResourceLimit, "migration execution exceeds the caller-tightened backfill-observation limit";
    MIGRATION_EXECUTION_BACKFILL_OBSERVATION_MISMATCH = "migration_execution_backfill_observation_mismatch", Integrity, "checkpoint repair requires exact terminal backfill evidence";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_BACKFILL_PROVIDER_REQUIRED = "migration_execution_backfill_provider_required", InvalidContract, "Migration execution backfill provider required";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_BACKFILL_STEP_POSITION = "migration_execution_backfill_step_position", Integrity, "Migration execution backfill step position";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_CANCELLED = "migration_execution_cancelled", Cancelled, "Migration execution cancelled";
    MIGRATION_EXECUTION_COMMIT_EVIDENCE_MISMATCH = "migration_execution_commit_evidence_mismatch", Integrity, "committed event requires the exact observed target semantics";
    MIGRATION_EXECUTION_COMMIT_TARGET_MISMATCH = "migration_execution_commit_target_mismatch", Integrity, "commit succeeded but exact target state was not observed";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_DEADLINE_EXCEEDED = "migration_execution_deadline_exceeded", ResourceLimit, "Migration execution deadline exceeded";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_EMPTY_PLAN = "migration_execution_empty_plan", InvalidContract, "Migration execution empty plan";
    MIGRATION_EXECUTION_FENCE_EXHAUSTED = "migration_execution_fence_exhausted", ResourceLimit, "migration execution fence range is exhausted";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_FOREIGN_APPLIED_PROGRESS = "migration_execution_foreign_applied_progress", Integrity, "Migration execution foreign applied progress";
    MIGRATION_EXECUTION_FOREIGN_GROUP = "migration_execution_foreign_group", Integrity, "transaction group does not belong to the supplied verified manifest";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_FOREIGN_GROUP_EVENT = "migration_execution_foreign_group_event", Integrity, "Migration execution foreign group event";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_FUTURE_MANIFEST_PROGRESS = "migration_execution_future_manifest_progress", Integrity, "Migration execution future manifest progress";
    MIGRATION_EXECUTION_GROUP_ASSERTION_MISSING = "migration_execution_group_assertion_missing", Integrity, "stored transaction group lost validated assertion evidence";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_GROUP_EVENT_MISMATCH = "migration_execution_group_event_mismatch", Integrity, "Migration execution group event mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_GROUP_LIMIT = "migration_execution_group_limit", ResourceLimit, "Migration execution group limit";
    MIGRATION_EXECUTION_GROUP_LOWERING_MISSING = "migration_execution_group_lowering_missing", Integrity, "transaction group delta has no verified lowering";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_GROUP_POSITION_LIMIT = "migration_execution_group_position_limit", ResourceLimit, "Migration execution group position limit";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_GROUP_POSITION_MISMATCH = "migration_execution_group_position_mismatch", Integrity, "Migration execution group position mismatch";
    MIGRATION_EXECUTION_GROUP_STEP_KIND_MISMATCH = "migration_execution_group_step_kind_mismatch", Integrity, "transaction group does not terminate in a schema delta";
    MIGRATION_EXECUTION_INVALID_EVENT_TRANSITION = "migration_execution_invalid_event_transition", Integrity, "group journal event order is not a valid commit state machine";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_INVALID_FORMAL_ADVANCE = "migration_execution_invalid_formal_advance", InvalidContract, "Migration execution invalid formal advance";
    MIGRATION_EXECUTION_INVALID_HOLDER = "migration_execution_invalid_holder", InvalidContract, "lease holder must be bounded non-empty ASCII [A-Za-z0-9._-]";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_INVALID_OPEN_PLAN = "migration_execution_invalid_open_plan", Integrity, "Migration execution invalid open plan";
    MIGRATION_EXECUTION_INVALID_TIMEOUT = "migration_execution_invalid_timeout", InvalidInput, "timeout exceeds the monotonic clock range";
    MIGRATION_EXECUTION_LEASE_RELEASE_UNCERTAIN = "migration_execution_lease_release_uncertain", Integrity, "migration execution lease release was not acknowledged; lease ownership is uncertain";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_MANIFEST_TARGET_MISMATCH = "migration_execution_manifest_target_mismatch", Integrity, "Migration execution manifest target mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_NON_PREFIX_APPLIED_PROGRESS = "migration_execution_non_prefix_applied_progress", Integrity, "Migration execution non prefix applied progress";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_NON_PREFIX_GROUP_PROGRESS = "migration_execution_non_prefix_group_progress", Integrity, "Migration execution non prefix group progress";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_OPEN_PLAN_FENCE_MISMATCH = "migration_execution_open_plan_fence_mismatch", Integrity, "Migration execution open plan fence mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_OPEN_PLAN_IDENTITY_MISMATCH = "migration_execution_open_plan_identity_mismatch", Integrity, "Migration execution open plan identity mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_PLAN_BINDING_MISMATCH = "migration_execution_plan_binding_mismatch", Integrity, "Migration execution plan binding mismatch";
    MIGRATION_EXECUTION_POSITION_LIMIT = "migration_execution_position_limit", ResourceLimit, "migration transaction position exceeds the canonical u32 range";
    MIGRATION_EXECUTION_ROLLBACK_CLEANUP_UNCERTAIN = "migration_execution_rollback_cleanup_uncertain", Integrity, "prepared migration transaction rollback was not acknowledged; live state requires fresh observation";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_ROLLBACK_STEP_POSITION = "migration_execution_rollback_step_position", Integrity, "Migration execution rollback step position";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_SCOPE_MISMATCH = "migration_execution_scope_mismatch", Integrity, "Migration execution scope mismatch";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_STALE_APPLIED_SET = "migration_execution_stale_applied_set", Integrity, "Migration execution stale applied set";
    // Several sites use this code with different texts.
    MIGRATION_EXECUTION_STALE_FENCE = "migration_execution_stale_fence", Integrity, "Migration execution stale fence";
    MIGRATION_EXECUTION_STALE_SOURCE_STATE = "migration_execution_stale_source_state", Integrity, "live managed state differs from the planned source; rebuild the plan";
    MIGRATION_EXECUTION_UNEXPECTED_BACKFILL_COMPLETION = "migration_execution_unexpected_backfill_completion", InvalidContract, "only a committed backfill event may carry terminal evidence";
    MIGRATION_EXECUTION_UNEXPECTED_OBSERVATION = "migration_execution_unexpected_observation", InvalidContract, "only committed events may carry observed target semantics";
    MIGRATION_EXECUTION_UNMATCHED_RETIREMENT = "migration_execution_unmatched_retirement", Integrity, "retirement record matches no active applied record before it";
    MIGRATION_EXECUTION_ZERO_FENCE = "migration_execution_zero_fence", InvalidContract, "migration execution fences must be non-zero";
    MIGRATION_EXECUTION_ZERO_SEQUENCE = "migration_execution_zero_sequence", InvalidContract, "journal sequence numbers must be non-zero";
    MIGRATION_GENERATION_DUPLICATE_NAME = "migration_generation_duplicate_name", InvalidContract, "allocated migration identity already exists in verified history";
    MIGRATION_GENERATION_FOREIGN_APP_LABEL = "migration_generation_foreign_app_label", InvalidContract, "history contains a migration from a different application lineage";
    MIGRATION_GENERATION_RESERVED_NAME = "migration_generation_reserved_name", InvalidContract, "migration names ending in -arm- followed by digits are reserved for generated merge arms";
    MIGRATION_GENERATION_RESOLUTION_FAILED = "migration_generation_resolution_failed", Integrity, "assertion source resolution failed without a diagnostic";
    MIGRATION_GENERATION_WRITE_CONFLICT = "migration_generation_write_conflict", InvalidContract, "generated migration file already exists in the target directory";
    MIGRATION_GENERATION_WRITE_FAILED = "migration_generation_write_failed", Integrity, "generated migration file could not be created";
    MIGRATION_HISTORY_AMBIGUOUS_DEFAULT_HEAD = "migration_history_ambiguous_default_head", Integrity, "implicit default head is ambiguous in a multi-head history";
    MIGRATION_HISTORY_APPLIED_NOT_DOWNWARD_CLOSED = "migration_history_applied_not_downward_closed", Integrity, "applied set omits an ancestor of an applied migration";
    MIGRATION_HISTORY_AUTHORITY_BYTES_CHANGED = "migration_history_authority_bytes_changed", Integrity, "canonical migration file bytes changed after discovery";
    MIGRATION_HISTORY_AUTHORITY_DIGEST_CHANGED = "migration_history_authority_digest_changed", Integrity, "canonical migration file digest changed after discovery";
    MIGRATION_HISTORY_AUTHORITY_MEMBERSHIP_CHANGED = "migration_history_authority_membership_changed", Integrity, "canonical migration file membership changed after discovery";
    MIGRATION_HISTORY_AUTHORITY_REVALIDATION_FAILED = "migration_history_authority_revalidation_failed", Integrity, "canonical migration authority cannot be revalidated through its retained directory";
    MIGRATION_HISTORY_BUNDLE_FINGERPRINT_MISMATCH = "migration_history_bundle_fingerprint_mismatch", Integrity, "migration history bundle content does not match its fingerprint";
    MIGRATION_HISTORY_BUNDLE_GRAPH_MISMATCH = "migration_history_bundle_graph_mismatch", Integrity, "bundled ordering, heads, or identity differ from the reconstructed graph";
    MIGRATION_HISTORY_BUNDLE_INTERNAL_CODEC_FAILURE = "migration_history_bundle_internal_codec_failure", Integrity, "verified canonical migration material could not be reconstructed";
    MIGRATION_HISTORY_BUNDLE_MANIFEST_DIGEST_MISMATCH = "migration_history_bundle_manifest_digest_mismatch", Integrity, "bundled manifest bytes do not match their detached digest";
    MIGRATION_HISTORY_BUNDLE_MISSING_MANIFEST = "migration_history_bundle_missing_manifest", Integrity, "verified graph order names a missing manifest";
    MIGRATION_HISTORY_BUNDLE_NONCANONICAL = "migration_history_bundle_noncanonical", Integrity, "migration history bundle bytes are not the unique canonical encoding";
    MIGRATION_HISTORY_BUNDLE_STALE_FINGERPRINT = "migration_history_bundle_stale_fingerprint", Integrity, "history bundle fingerprint differs from its exact content";
    MIGRATION_HISTORY_BUNDLE_TARGET_SCHEMA_MISMATCH = "migration_history_bundle_target_schema_mismatch", Integrity, "bundled target schema differs from replay-derived manifest output";
    // Several sites use this code with different texts.
    MIGRATION_HISTORY_CYCLE = "migration_history_cycle", Integrity, "Migration history cycle";
    MIGRATION_HISTORY_DUPLICATE_ID = "migration_history_duplicate_id", Integrity, "migration history contains a duplicate compound identity";
    MIGRATION_HISTORY_JOIN_WITHOUT_APPLIED_PARENT = "migration_history_join_without_applied_parent", Integrity, "an applied join has no applied parent";
    MIGRATION_HISTORY_MISSING_PARENT = "migration_history_missing_parent", Integrity, "migration history references a missing parent";
    MIGRATION_HISTORY_MULTIPLE_LEGACY_BRIDGES = "migration_history_multiple_legacy_bridges", Integrity, "migration history contains more than one legacy-frontier bridge";
    MIGRATION_HISTORY_MULTIPLE_PROFILE_BRIDGES = "migration_history_multiple_profile_bridges", Integrity, "migration history crosses more than one profile-upgrade bridge";
    MIGRATION_HISTORY_OLD_PROFILE_NOT_BRIDGE_ANCESTOR = "migration_history_old_profile_not_bridge_ancestor", Integrity, "every migration on the old profile must be an ancestor of the profile bridge";
    MIGRATION_HISTORY_PARENT_STATE_MISMATCH = "migration_history_parent_state_mismatch", Integrity, "a migration does not start at its parent's verified target state";
    MIGRATION_HISTORY_PROFILE_BRIDGE_PARENT_MISMATCH = "migration_history_profile_bridge_parent_mismatch", Integrity, "a profile bridge must move from its parent's exact profile";
    MIGRATION_HISTORY_PROFILE_BRIDGE_STATE_MISMATCH = "migration_history_profile_bridge_state_mismatch", Integrity, "a profile bridge must start at its parent's verified target state";
    MIGRATION_HISTORY_PROFILE_CHANGE_WITHOUT_BRIDGE = "migration_history_profile_change_without_bridge", Integrity, "a migration changes profile from its parent without a profile bridge";
    MIGRATION_HISTORY_PROFILE_NOT_WORKSPACE = "migration_history_profile_not_workspace", Integrity, "a migration history head is not on the workspace semantic profile";
    MIGRATION_HISTORY_PROFILE_UPGRADE_REQUIRED = "migration_history_profile_upgrade_required", Integrity, "the migration history is on an older TypeDB profile than the workspace";
    MIGRATION_HISTORY_REMAINING_APPLIED_DESCENDANT = "migration_history_remaining_applied_descendant", Integrity, "rollback would leave an applied descendant without its ancestor";
    MIGRATION_HISTORY_ROLLBACK_NOT_APPLIED = "migration_history_rollback_not_applied", Integrity, "rollback target is not in the applied set";
    MIGRATION_HISTORY_ROOT_BESIDE_LEGACY_BRIDGE = "migration_history_root_beside_legacy_bridge", Integrity, "a bridged lineage admits no root other than its legacy bridge";
    MIGRATION_HISTORY_ROOT_BESIDE_PROFILE_BRIDGE = "migration_history_root_beside_profile_bridge", Integrity, "a bridged lineage admits no new-profile migration outside the bridge's descendants";
    MIGRATION_HISTORY_SELF_PARENT = "migration_history_self_parent", Integrity, "migration history contains a self-parent edge";
    MIGRATION_HISTORY_UNKNOWN_APPLIED_ID = "migration_history_unknown_applied_id", Integrity, "applied set contains an identity outside verified history";
    MIGRATION_HISTORY_UNKNOWN_APPLY_TARGET = "migration_history_unknown_apply_target", Integrity, "apply target is outside verified history";
    MIGRATION_HISTORY_UNKNOWN_ROLLBACK_TARGET = "migration_history_unknown_rollback_target", Integrity, "rollback target is outside verified history";
    MIGRATION_IMPORT_CONTROL_IDENTITY = "migration_import_control_identity", Integrity, "control fact identity cannot be inspected";
    MIGRATION_IMPORT_CONTROL_PROVENANCE = "migration_import_control_provenance", Integrity, "control fact has no source provenance";
    MIGRATION_IMPORT_CONTROL_SCHEMA_INVALID = "migration_import_control_schema_invalid", Integrity, "frozen import schema cannot be decoded";
    MIGRATION_IMPORT_CONTROL_SCHEMA_MISMATCH = "migration_import_control_schema_mismatch", Integrity, "retained legacy control schema differs from the frozen managed partition";
    MIGRATION_JOURNAL_IMPORT_INVALID = "migration_journal_import_invalid", Integrity, "The legacy migration journal cannot be imported";
    MIGRATION_JOURNAL_IMPORT_PENDING = "migration_journal_import_pending", Integrity, "run migration apply, rollback or upgrade-profile to import the legacy journal";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_ADOPTED_GENESIS_MISSING = "migration_legacy_adopted_genesis_missing", InvalidContract, "Migration legacy adopted genesis missing";
    MIGRATION_LEGACY_APPLIED_SET_DIGEST_INVALID = "migration_legacy_applied_set_digest_invalid", InvalidContract, "legacy applied-set digest must be 64 lowercase hexadecimal characters";
    MIGRATION_LEGACY_APPLIED_SET_DUPLICATE = "migration_legacy_applied_set_duplicate", InvalidContract, "legacy applied-set digest contains a duplicate migration identity";
    MIGRATION_LEGACY_APPLIED_SET_EMPTY = "migration_legacy_applied_set_empty", InvalidContract, "legacy applied-set digest requires at least one migration";
    MIGRATION_LEGACY_APPLIED_SET_MISSING = "migration_legacy_applied_set_missing", InvalidContract, "verified legacy bridge has no complete applied-set binding";
    MIGRATION_LEGACY_APPLIED_SET_TOO_LARGE = "migration_legacy_applied_set_too_large", InvalidContract, "legacy applied-set digest exceeds the canonical byte ceiling";
    MIGRATION_LEGACY_APPLIED_SET_TOO_MANY_ROWS = "migration_legacy_applied_set_too_many_rows", InvalidContract, "legacy applied-set digest exceeds the canonical collection ceiling";
    MIGRATION_LEGACY_APPLIED_SET_UNREADABLE = "migration_legacy_applied_set_unreadable", InvalidContract, "The legacy applied-migration set cannot be read";
    MIGRATION_LEGACY_BASIS_LOAD_AND_RELEASE_FAILED = "migration_legacy_basis_load_and_release_failed", Integrity, "applied-basis loading and lease release both failed";
    MIGRATION_LEGACY_BASIS_MANIFEST_MISSING = "migration_legacy_basis_manifest_missing", InvalidContract, "applied frontier references a missing verified manifest";
    MIGRATION_LEGACY_BASIS_STATE_DIVERGENT = "migration_legacy_basis_state_divergent", InvalidContract, "applied frontier does not identify one exact managed state";
    MIGRATION_LEGACY_BASIS_STATE_UNAVAILABLE = "migration_legacy_basis_state_unavailable", InvalidContract, "applied basis cannot be bound to an exact managed state";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_BINDING_GUARD_UNAVAILABLE = "migration_legacy_binding_guard_unavailable", InvalidContract, "Migration legacy binding guard unavailable";
    MIGRATION_LEGACY_BINDING_READ_UNAVAILABLE = "migration_legacy_binding_read_unavailable", InvalidContract, "read-only verification cannot open a managed snapshot";
    MIGRATION_LEGACY_BINDING_REQUIRED = "migration_legacy_binding_required", InvalidContract, "a bridge-rooted rollback requires the runner's validated cutover binding";
    MIGRATION_LEGACY_BOUNDARY_AND_RELEASE_FAILED = "migration_legacy_boundary_and_release_failed", Integrity, "legacy pair validation and lease release both failed";
    MIGRATION_LEGACY_BOUNDARY_LIVE_EXPORT_FAILED = "migration_legacy_boundary_live_export_failed", InvalidContract, "managed schema cannot be exported inside the guarded pair boundary";
    MIGRATION_LEGACY_BOUNDARY_LIVE_STATE_MISMATCH = "migration_legacy_boundary_live_state_mismatch", InvalidContract, "guarded pair boundary did not observe the exact current managed state";
    MIGRATION_LEGACY_CHECKPOINT_LIVE_EXPORT_FAILED = "migration_legacy_checkpoint_live_export_failed", InvalidContract, "managed schema cannot be exported inside the terminal checkpoint guard";
    MIGRATION_LEGACY_CHECKPOINT_LIVE_STATE_MISMATCH = "migration_legacy_checkpoint_live_state_mismatch", InvalidContract, "terminal checkpoint guard did not observe the exact committed managed state";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_CHECKPOINT_RECORD_MISMATCH = "migration_legacy_checkpoint_record_mismatch", InvalidContract, "Migration legacy checkpoint record mismatch";
    MIGRATION_LEGACY_CHECKSUM_INVALID = "migration_legacy_checksum_invalid", InvalidContract, "legacy checksum must be exactly 16 lowercase hexadecimal characters";
    MIGRATION_LEGACY_CUTOVER_SENTINEL_INVALID = "migration_legacy_cutover_sentinel_invalid", InvalidContract, "managed legacy ledger violates the exact V2 cutover-sentinel contract";
    MIGRATION_LEGACY_IDENTITY_COMPONENT_INVALID = "migration_legacy_identity_component_invalid", InvalidContract, "legacy migration identity components must be nonempty bounded UTF-8";
    MIGRATION_LEGACY_IMPORT_ANCHOR_DUPLICATE = "migration_legacy_import_anchor_duplicate", InvalidContract, "managed database carries multiple legacy cutover anchors";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_IMPORT_ANCHOR_FOREIGN = "migration_legacy_import_anchor_foreign", InvalidContract, "Migration legacy import anchor foreign";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_IMPORT_ANCHOR_MALFORMED = "migration_legacy_import_anchor_malformed", InvalidContract, "Migration legacy import anchor malformed";
    MIGRATION_LEGACY_IMPORT_ANCHOR_MISMATCH = "migration_legacy_import_anchor_mismatch", InvalidContract, "managed database carries a different legacy cutover anchor";
    MIGRATION_LEGACY_IMPORT_ANCHOR_MISSING = "migration_legacy_import_anchor_missing", InvalidContract, "active legacy bridge has no managed-side cutover anchor";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_IMPORT_ANCHOR_PROVIDER_CONTRACT = "migration_legacy_import_anchor_provider_contract", InvalidContract, "Migration legacy import anchor provider contract";
    MIGRATION_LEGACY_IMPORT_ANCHOR_TYPEQL_SHAPE = "migration_legacy_import_anchor_typeql_shape", InvalidContract, "legacy anchor query cannot be lowered to TypeQL";
    MIGRATION_LEGACY_IMPORT_ANCHOR_UNREADABLE = "migration_legacy_import_anchor_unreadable", InvalidContract, "managed legacy cutover anchor cannot be read";
    MIGRATION_LEGACY_IMPORT_ANCHOR_WITHOUT_BRIDGE = "migration_legacy_import_anchor_without_bridge", InvalidContract, "managed database carries a cutover anchor without an active bridge";
    MIGRATION_LEGACY_IMPORT_GENESIS_OVERSIZED = "migration_legacy_import_genesis_oversized", InvalidContract, "stored adopted genesis exceeds the schema byte ceiling";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_IMPORT_GENESIS_UNREADABLE = "migration_legacy_import_genesis_unreadable", InvalidContract, "Migration legacy import genesis unreadable";
    MIGRATION_LEGACY_IMPORT_GUARD_PLAN_MISMATCH = "migration_legacy_import_guard_plan_mismatch", InvalidContract, "legacy binding requires the verified bridge manifest";
    MIGRATION_LEGACY_IMPORT_INTERNAL_CONTRACT_INVALID = "migration_legacy_import_internal_contract_invalid", InvalidContract, "frozen canonical control schema cannot be normalized";
    MIGRATION_LEGACY_IMPORT_LEDGER_UNREADABLE = "migration_legacy_import_ledger_unreadable", InvalidContract, "legacy applied ledger cannot be read from a managed read-only snapshot";
    MIGRATION_LEGACY_IMPORT_MISSING_CHECKSUM = "migration_legacy_import_missing_checksum", InvalidContract, "legacy migration carries no recorded checksum";
    // Several sites use this code with different texts.
    MIGRATION_LEGACY_IMPORT_REQUIRED = "migration_legacy_import_required", InvalidContract, "Migration legacy import required";
    MIGRATION_LEGACY_READ_GUARD_CLEANUP_UNCERTAIN = "migration_legacy_read_guard_cleanup_uncertain", InvalidContract, "read-only legacy binding snapshot termination was not acknowledged";
    MIGRATION_LEGACY_SCHEMA_GUARD_CLEANUP_UNCERTAIN = "migration_legacy_schema_guard_cleanup_uncertain", InvalidContract, "managed schema guard termination was not acknowledged; a fresh runner must recover";
    MIGRATION_LEGACY_V2_BASIS_CHANGED = "migration_legacy_v2_basis_changed", InvalidContract, "companion-journal applied basis changed across the guarded boundary";
    MIGRATION_LEGACY_V2_BASIS_DUPLICATE = "migration_legacy_v2_basis_duplicate", InvalidContract, "companion journal contains a duplicate active migration identity";
    MIGRATION_LEGACY_VERIFY_MIXED_TIME = "migration_legacy_verify_mixed_time", InvalidContract, "migration authority changed while the live schema was exported";
    MIGRATION_MANIFEST_ASSERTION_BEFORE_BACKFILL = "migration_manifest_assertion_before_backfill", InvalidContract, "assertion steps must be immediately followed by a schema delta";
    MIGRATION_MANIFEST_ASSERTION_BEFORE_DATA = "migration_manifest_assertion_before_data", InvalidContract, "assertion steps must be immediately followed by a schema delta";
    // Several sites use this code with different texts.
    MIGRATION_MANIFEST_ASSERTION_CONTRACT_MISMATCH = "migration_manifest_assertion_contract_mismatch", Integrity, "Migration manifest assertion contract mismatch";
    MIGRATION_MANIFEST_ASSERTION_KIND_MISMATCH = "migration_manifest_assertion_kind_mismatch", InvalidContract, "persisted assertion kind or expectation is not supported";
    MIGRATION_MANIFEST_ASSERTION_ORDER_MISMATCH = "migration_manifest_assertion_order_mismatch", InvalidContract, "assertion coverage contains a non-assertion step";
    MIGRATION_MANIFEST_ASSERTION_PLAN_MISMATCH = "migration_manifest_assertion_plan_mismatch", Integrity, "persisted assertion does not equal verifier-derived canonical plan";
    MIGRATION_MANIFEST_ASSERTION_RESOLUTION_FAILED = "migration_manifest_assertion_resolution_failed", Integrity, "assertion source resolution failed without a diagnostic";
    MIGRATION_MANIFEST_BACKFILL_ATTRIBUTE_NOT_OWNED = "migration_manifest_backfill_attribute_not_owned", InvalidContract, "backfill attribute is not effectively owned by the historical owner";
    MIGRATION_MANIFEST_BACKFILL_CONTRACT_MISMATCH = "migration_manifest_backfill_contract_mismatch", Integrity, "backfill step claims do not match the trusted plan-derived contract";
    MIGRATION_MANIFEST_BACKFILL_KIND_MISMATCH = "migration_manifest_backfill_kind_mismatch", InvalidContract, "persisted backfill kind is not supported";
    MIGRATION_MANIFEST_BACKFILL_OWNER_MISSING = "migration_manifest_backfill_owner_missing", InvalidContract, "backfill owner does not exist in the historical intermediate schema";
    MIGRATION_MANIFEST_BACKFILL_PARTITION_NOT_KEY = "migration_manifest_backfill_partition_not_key", InvalidContract, "backfill partition attribute must be an effective key of the historical owner";
    MIGRATION_MANIFEST_BACKFILL_RESOLUTION_FAILED = "migration_manifest_backfill_resolution_failed", Integrity, "backfill historical schema resolution failed without a diagnostic";
    MIGRATION_MANIFEST_BACKFILL_SCHEMA_MISMATCH = "migration_manifest_backfill_schema_mismatch", Integrity, "backfill plan does not bind the exact historical intermediate schema";
    MIGRATION_MANIFEST_BRIDGE_NOT_ZERO_OPERATION = "migration_manifest_bridge_not_zero_operation", InvalidContract, "a legacy-frontier bridge carries no steps and no canonical parents";
    MIGRATION_MANIFEST_CONTRACT_MISMATCH = "migration_manifest_contract_mismatch", InvalidContract, "manifest contract metadata is not supported";
    MIGRATION_MANIFEST_DEPENDENCY_PLAN_INVALID = "migration_manifest_dependency_plan_invalid", Integrity, "schema step cannot be reproduced by the dependency planner";
    MIGRATION_MANIFEST_DEPENDENCY_PLAN_MISMATCH = "migration_manifest_dependency_plan_mismatch", Integrity, "schema step operations are not in the canonical dependency plan";
    MIGRATION_MANIFEST_DUPLICATE_LEGACY_PARENT = "migration_manifest_duplicate_legacy_parent", InvalidContract, "legacy-frontier bridge names a legacy identity twice";
    MIGRATION_MANIFEST_DUPLICATE_PARENT = "migration_manifest_duplicate_parent", InvalidContract, "migration draft contains a duplicate parent identity";
    MIGRATION_MANIFEST_DUPLICATE_STEP_ID = "migration_manifest_duplicate_step_id", InvalidContract, "migration draft contains a duplicate step identity";
    MIGRATION_MANIFEST_EMPTY_LEGACY_FRONTIER = "migration_manifest_empty_legacy_frontier", InvalidContract, "a legacy-frontier bridge must name at least one legacy parent";
    MIGRATION_MANIFEST_EMPTY_PROGRAM = "migration_manifest_empty_program", InvalidContract, "a migration without schema steps is valid only as a legacy-frontier or profile bridge";
    MIGRATION_MANIFEST_EXTRA_ASSERTION = "migration_manifest_extra_assertion", InvalidContract, "schema delta has no verifier-derived assertion requirement";
    MIGRATION_MANIFEST_INVALID_RESOLVED_SAFETY = "migration_manifest_invalid_resolved_safety", Integrity, "verifier resolution targets an operation outside the resolvable safety classes";
    MIGRATION_MANIFEST_INVERSE_PLAN_INVALID = "migration_manifest_inverse_plan_invalid", Integrity, "schema step inverse has no dependency-safe plan";
    // Several sites use this code with different texts.
    MIGRATION_MANIFEST_INVERSE_REPLAY_MISMATCH = "migration_manifest_inverse_replay_mismatch", Integrity, "Migration manifest inverse replay mismatch";
    MIGRATION_MANIFEST_JOIN_SHAPE = "migration_manifest_join_shape", InvalidContract, "a join carries at least two parents, no steps and no bridge members";
    MIGRATION_MANIFEST_LEGACY_APPLIED_SET_CONTRACT = "migration_manifest_legacy_applied_set_contract", InvalidContract, "legacy applied-set binding carries unsupported digest vocabulary";
    MIGRATION_MANIFEST_LEGACY_APPLIED_SET_MISSING = "migration_manifest_legacy_applied_set_missing", InvalidContract, "a legacy-frontier bridge requires its complete applied-set digest";
    MIGRATION_MANIFEST_LEGACY_APPLIED_SET_WITHOUT_BRIDGE = "migration_manifest_legacy_applied_set_without_bridge", InvalidContract, "an ordinary migration cannot carry a legacy applied-set digest";
    MIGRATION_MANIFEST_LEGACY_CHECKSUM_ALGORITHM = "migration_manifest_legacy_checksum_algorithm", InvalidContract, "legacy parent checksum carries an unsupported algorithm tag";
    MIGRATION_MANIFEST_LEGACY_FRONTIER_TOO_LARGE = "migration_manifest_legacy_frontier_too_large", InvalidContract, "legacy-frontier bridge exceeds the canonical collection ceiling";
    MIGRATION_MANIFEST_MISSING_ASSERTION = "migration_manifest_missing_assertion", InvalidContract, "conditional schema work is missing verifier-derived assertions";
    MIGRATION_MANIFEST_MISSING_STEP_KIND = "migration_manifest_missing_step_kind", InvalidContract, "migration step requires a closed kind discriminator";
    MIGRATION_MANIFEST_ORPHAN_ASSERTION = "migration_manifest_orphan_assertion", InvalidContract, "assertion steps must be immediately followed by a schema delta";
    MIGRATION_MANIFEST_PROFILE_BRIDGE_NOT_UPGRADE = "migration_manifest_profile_bridge_not_upgrade", InvalidContract, "a profile bridge must move from a strictly older profile than its own";
    MIGRATION_MANIFEST_PROFILE_BRIDGE_SHAPE = "migration_manifest_profile_bridge_shape", InvalidContract, "a profile bridge carries no steps, no legacy parents and exactly one parent";
    MIGRATION_MANIFEST_PROFILE_BRIDGE_UNSUPPORTED_PROFILE = "migration_manifest_profile_bridge_unsupported_profile", UnsupportedCapability, "a profile bridge names a profile without a schema-transition registry";
    MIGRATION_MANIFEST_RESOURCES_NOT_EMPTY = "migration_manifest_resources_not_empty", InvalidContract, "schema-only manifest resources must be exactly empty";
    MIGRATION_MANIFEST_REVERSE_REQUIRES_ASSERTIONS = "migration_manifest_reverse_requires_assertions", InvalidContract, "claimed reverse requires assertions that are not represented";
    MIGRATION_MANIFEST_REVERSE_UNRESOLVED_SAFETY = "migration_manifest_reverse_unresolved_safety", InvalidContract, "claimed reverse has unresolved non-assertion migration work";
    MIGRATION_MANIFEST_SCHEMA_VERIFICATION_FAILED = "migration_manifest_schema_verification_failed", Integrity, "schema verification failed without a diagnostic";
    // Several sites use this code with different texts.
    MIGRATION_MANIFEST_SCOPE_MISMATCH = "migration_manifest_scope_mismatch", Integrity, "Migration manifest scope mismatch";
    MIGRATION_MANIFEST_SELF_PARENT = "migration_manifest_self_parent", InvalidContract, "migration draft cannot name itself as a parent";
    MIGRATION_MANIFEST_STEP_CHAIN_MISMATCH = "migration_manifest_step_chain_mismatch", Integrity, "schema step source does not chain from the preceding verified target";
    MIGRATION_MANIFEST_STEP_CONTRACT_MISMATCH = "migration_manifest_step_contract_mismatch", Integrity, "schema step claims do not match the trusted delta-derived contract";
    MIGRATION_MANIFEST_STEP_LIMIT = "migration_manifest_step_limit", ResourceLimit, "migration draft exceeds the canonical step-count ceiling";
    MIGRATION_MANIFEST_UNKNOWN_SAFETY = "migration_manifest_unknown_safety", InvalidContract, "manifest safety classification is not in the closed eight-class vocabulary";
    MIGRATION_MANIFEST_UNKNOWN_STEP_KIND = "migration_manifest_unknown_step_kind", InvalidContract, "migration step kind is not in the closed step vocabulary";
    MIGRATION_MANIFEST_UNRESOLVABLE_CONDITIONAL_ASSERTION = "migration_manifest_unresolvable_conditional_assertion", InvalidContract, "conditional schema work has no canonical assertion representation";
    MIGRATION_MANIFEST_UNRESOLVED_SAFETY = "migration_manifest_unresolved_safety", InvalidContract, "migration manifest cannot carry unresolved backfill, opaque, or unsupported work";
    MIGRATION_MANIFEST_VERIFICATION_MISMATCH = "migration_manifest_verification_mismatch", Integrity, "manifest claims do not equal the replay-derived verified encoding";
    MIGRATION_MERGE_AMBIGUOUS_BASE = "migration_merge_ambiguous_base", Integrity, "the merged heads have several latest common ancestors with different schemas";
    MIGRATION_MERGE_AMBIGUOUS_KEY = "migration_merge_ambiguous_key", InvalidContract, "a merged schema declares one label twice or one type with two supertypes";
    MIGRATION_MERGE_ARM_UNREPRESENTABLE = "migration_merge_arm_unrepresentable", InvalidContract, "no schema delta can bring the arm to the workspace schema";
    MIGRATION_MERGE_COMMON_CUT_UNPROVEN = "migration_merge_common_cut_unproven", Integrity, "the verified common history has no safe supported split";
    MIGRATION_MERGE_DROPPED_CHANGE = "migration_merge_dropped_change", InvalidContract, "the workspace schema loses changes of the merged heads it was not proven unable to keep";
    MIGRATION_MERGE_HEADS_REQUIRED = "migration_merge_heads_required", InvalidContract, "a merge joins exactly two distinct history heads";
    MIGRATION_MERGE_JOIN_PROVENANCE_UNVERIFIED = "migration_merge_join_provenance_unverified", Integrity, "the merge route cannot establish the origin of its work";
    MIGRATION_MERGE_NOT_DIVERGENT = "migration_merge_not_divergent", InvalidContract, "the history has at most one head; there is nothing to merge";
    MIGRATION_MERGE_PROFILE_DIVERGENCE = "migration_merge_profile_divergence", InvalidContract, "a merged head is on another semantic profile than the workspace";
    MIGRATION_MERGE_STEP_ID_TOO_LONG = "migration_merge_step_id_too_long", ResourceLimit, "adding the transplant prefix makes the generated step ID exceed 255 bytes";
    MIGRATION_MERGE_STEP_UNBINDABLE = "migration_merge_step_unbindable", InvalidContract, "a transplanted step cannot be bound to the merged schema";
    MIGRATION_MERGE_UNKNOWN_ACCEPTED_DROP = "migration_merge_unknown_accepted_drop", InvalidContract, "an accepted drop names no dropped, undecided or unresolved entry";
    MIGRATION_MERGE_UNKNOWN_HEAD = "migration_merge_unknown_head", InvalidContract, "merge head is outside verified history";
    MIGRATION_OLD_WRITER_AFTER_IMPORT = "migration_old_writer_after_import", Integrity, "the old journal changed after import; stop old migration runners and reconcile history";
    // Several sites use this code with different texts.
    MIGRATION_POLICY_FORBIDDEN_ALLOW = "migration_policy_forbidden_allow", InvalidContract, "Migration policy forbidden allow";
    MIGRATION_POLICY_UNRESOLVABLE_CLASS = "migration_policy_unresolvable_class", InvalidContract, "unsupported work cannot be admitted by policy";
    MIGRATION_PREVIEW_NOT_A_JOIN = "migration_preview_not_a_join", InvalidContract, "join preview requested for a migration that is not a join in history";
    MIGRATION_PREVIEW_SCHEMA_REPLAY_FAILED = "migration_preview_schema_replay_failed", Integrity, "Migration preview schema replay failed";
    MIGRATION_PROVIDER_TEST_FAILED = "migration_provider_test_failed", InvalidContract, "migration provider operation failed";
    MIGRATION_REBASE_BRANCH_APPLIED = "migration_rebase_branch_applied", InvalidContract, "an environment holds a migration of the rebased branch, applied or in an open plan";
    MIGRATION_REBASE_HEADS_REQUIRED = "migration_rebase_heads_required", InvalidContract, "a rebase moves one history head onto another";
    MIGRATION_REBASE_NONLINEAR_BRANCH = "migration_rebase_nonlinear_branch", InvalidContract, "a rebased branch is a chain of single-parent ordinary migrations";
    MIGRATION_REBASE_UNKNOWN_MIGRATION = "migration_rebase_unknown_migration", InvalidContract, "rebase names a migration outside verified history";
    MIGRATION_ROLLBACK_APPROVAL_REQUIRED = "migration_rollback_approval_required", InvalidContract, "reverse program requires an approval bound to this exact rollback";
    MIGRATION_ROLLBACK_BACKFILL_SCHEMA_MISMATCH = "migration_rollback_backfill_schema_mismatch", Integrity, "backfill reverse is not bound to the current historical schema";
    MIGRATION_ROLLBACK_CAPABILITY_CONTEXT_MISMATCH = "migration_rollback_capability_context_mismatch", InvalidContract, "schema and lowering contexts must expose the same capability set";
    MIGRATION_ROLLBACK_EMPTY_APPLIED = "migration_rollback_empty_applied", InvalidContract, "rollback requires at least one applied migration";
    // Several sites use this code with different texts.
    MIGRATION_ROLLBACK_IRREVERSIBLE = "migration_rollback_irreversible", InvalidContract, "Migration rollback irreversible";
    MIGRATION_ROLLBACK_IRREVERSIBLE_BACKFILL = "migration_rollback_irreversible_backfill", InvalidContract, "backfill step carries no verified reverse program";
    MIGRATION_ROLLBACK_IRREVERSIBLE_DATA = "migration_rollback_irreversible_data", InvalidContract, "data step has no reverse program";
    MIGRATION_ROLLBACK_LEGACY_BRIDGE_PERMANENT = "migration_rollback_legacy_bridge_permanent", InvalidContract, "the legacy cutover bridge is a permanent lineage root and cannot be rolled back";
    MIGRATION_ROLLBACK_LOWERING_PROFILE_MISMATCH = "migration_rollback_lowering_profile_mismatch", InvalidContract, "manifest lowering profile differs from the explicit execution binding";
    MIGRATION_ROLLBACK_MISSING_REVERSE_STEP = "migration_rollback_missing_reverse_step", Integrity, "rollback step names a forward step without a verified reverse program";
    MIGRATION_ROLLBACK_MISSING_VERIFIED_MANIFEST = "migration_rollback_missing_verified_manifest", Integrity, "rollback planning returned an identity without a verified manifest";
    MIGRATION_ROLLBACK_PREVIEW_NOT_EXECUTABLE = "migration_rollback_preview_not_executable", InvalidContract, "a provider-free rollback preview carries no execution authority";
    // Several sites use this code with different texts.
    MIGRATION_ROLLBACK_PROFILE_BRIDGE = "migration_rollback_profile_bridge", InvalidContract, "Migration rollback profile bridge";
    MIGRATION_ROLLBACK_REVERSE_REPLAY_MISMATCH = "migration_rollback_reverse_replay_mismatch", Integrity, "independent reverse replay does not restore the exact step source";
    MIGRATION_ROLLBACK_SAFETY_POLICY_REJECTED = "migration_rollback_safety_policy_rejected", InvalidContract, "explicit policy rejects the reverse program classification";
    MIGRATION_ROLLBACK_STATE_CHAIN_MISMATCH = "migration_rollback_state_chain_mismatch", Integrity, "manifest target state does not continue the rollback chain";
    MIGRATION_STEP_CONTRACT_MISMATCH = "migration_step_contract_mismatch", Integrity, "migration step claims differ from constructor-derived claims";
    MIGRATION_TRANSACTION_ENGINE_OWNED = "migration_transaction_engine_owned", Transaction, "Only the migration engine may commit, roll back or close this transaction";
    MIGRATION_TYPEDB_ABANDON_PLAN_UNSAFE = "migration_typedb_abandon_plan_unsafe", Integrity, "open plan has unresolved commit, backfill, data, or uncheckpointed schema evidence; restore its manifests and resume";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_APPLIED_MANIFEST_UNKNOWN = "migration_typedb_applied_manifest_unknown", Integrity, "Migration typedb applied manifest unknown";
    MIGRATION_TYPEDB_APPLIED_RECORD_CONFLICT = "migration_typedb_applied_record_conflict", Integrity, "applied migration identity already exists with different evidence";
    MIGRATION_TYPEDB_ASSERTION_FAILED = "migration_typedb_assertion_failed", Integrity, "migration assertion execution failed against live provider data";
    MIGRATION_TYPEDB_BACKFILL_ANSWER_COUNT_OVERFLOW = "migration_typedb_backfill_answer_count_overflow", ResourceLimit, "backfill provider answer count exceeded the supported range";
    MIGRATION_TYPEDB_BACKFILL_ANSWER_SHAPE = "migration_typedb_backfill_answer_shape", Integrity, "native backfill must return exactly one row answer";
    MIGRATION_TYPEDB_BACKFILL_BATCH_OVERFLOW = "migration_typedb_backfill_batch_overflow", Integrity, "TypeDB returned more backfill answers than the canonical batch bound";
    MIGRATION_TYPEDB_BACKFILL_COUNT_OVERFLOW = "migration_typedb_backfill_count_overflow", ResourceLimit, "backfill changed-row count exceeded the supported range";
    MIGRATION_TYPEDB_BACKFILL_DECLARED_AUTHORITY_MISSING = "migration_typedb_backfill_declared_authority_missing", Integrity, "native backfill requires matching planning schema authority";
    MIGRATION_TYPEDB_BACKFILL_DESTINATION_CONFLICT = "migration_typedb_backfill_destination_conflict", InvalidContract, "backfill destination contains a value different from its source";
    MIGRATION_TYPEDB_BACKFILL_GROUP_COUNT_OVERFLOW = "migration_typedb_backfill_group_count_overflow", ResourceLimit, "backfill transaction-group count exceeded the supported range";
    MIGRATION_TYPEDB_BACKFILL_NATIVE_AUTHORITY = "migration_typedb_backfill_native_authority", InvalidContract, "The native backfill does not match its schema authority";
    MIGRATION_TYPEDB_BACKFILL_POSTCONDITION_FAILED = "migration_typedb_backfill_postcondition_failed", Integrity, "backfill mutation ended without satisfying its exact postcondition";
    MIGRATION_TYPEDB_CANDIDATE_PROFILE_MISSING = "migration_typedb_candidate_profile_missing", InvalidContract, "candidate managed state carries no semantic-profile identity";
    MIGRATION_TYPEDB_CATALOG_MULTIPLE_PROFILE_BRIDGES = "migration_typedb_catalog_multiple_profile_bridges", InvalidContract, "verified migration catalog crosses more than one profile-upgrade bridge";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_CONTROL_SCHEMA_MISMATCH = "migration_typedb_control_schema_mismatch", Integrity, "Migration typedb control schema mismatch";
    MIGRATION_TYPEDB_DATA_PLAN_SHAPE = "migration_typedb_data_plan_shape", InvalidContract, "migration data program contradicts its frozen schema";
    MIGRATION_TYPEDB_DATABASE_AUTHORITY_MISMATCH = "migration_typedb_database_authority_mismatch", InvalidContract, "managed and journal databases must share one provider connection authority";
    MIGRATION_TYPEDB_DATABASE_PAIR_ALIAS = "migration_typedb_database_pair_alias", InvalidContract, "managed and journal databases must be distinct";
    MIGRATION_TYPEDB_DECLARED_AUTHORITY_MISSING = "migration_typedb_declared_authority_missing", Integrity, "assertion execution requires the exact planning schema authority";
    MIGRATION_TYPEDB_DIRECTORY_UNREADABLE = "migration_typedb_directory_unreadable", InvalidContract, "canonical migration directory cannot be opened";
    MIGRATION_TYPEDB_DUPLICATE_CATALOG_ID = "migration_typedb_duplicate_catalog_id", InvalidContract, "verified migration catalog contains a duplicate migration identity";
    MIGRATION_TYPEDB_DUPLICATE_CONTROL_ROW = "migration_typedb_duplicate_control_row", Integrity, "migration scope has more than one control row";
    MIGRATION_TYPEDB_DUPLICATE_JOURNAL_IDENTITY = "migration_typedb_duplicate_journal_identity", Integrity, "migration journal contains duplicate sequence or record identities";
    MIGRATION_TYPEDB_DUPLICATE_MANAGED_FENCE = "migration_typedb_duplicate_managed_fence", Integrity, "managed database has more than one fence mirror row";
    MIGRATION_TYPEDB_DYNAMIC_FUNCTION_REFERENCE = "migration_typedb_dynamic_function_reference", InvalidContract, "function body supplies a type position dynamically and cannot be proven free of the reserved control namespace";
    MIGRATION_TYPEDB_EMPTY_PLAN_UNSUPPORTED = "migration_typedb_empty_plan_unsupported", InvalidContract, "persistent execution store requires a non-empty apply plan";
    MIGRATION_TYPEDB_EMPTY_PROJECTION_INVALID = "migration_typedb_empty_projection_invalid", Integrity, "empty writer-authority projection cannot form a declared schema";
    MIGRATION_TYPEDB_EXECUTION_BINDING_MISMATCH = "migration_typedb_execution_binding_mismatch", InvalidContract, "migration lease belongs to a different TypeDB execution binding";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_EXPORT_INVALID = "migration_typedb_export_invalid", Integrity, "Migration typedb export invalid";
    MIGRATION_TYPEDB_EXPORT_INVALID_PROVENANCE = "migration_typedb_export_invalid_provenance", InvalidContract, "normalized TypeDB export provenance exceeds the host byte range";
    MIGRATION_TYPEDB_EXPORT_MISSING_PROVENANCE = "migration_typedb_export_missing_provenance", Integrity, "normalized TypeDB export fact has no source provenance";
    MIGRATION_TYPEDB_EXPORT_UNREADABLE = "migration_typedb_export_unreadable", InvalidContract, "managed database schema export failed during verification";
    MIGRATION_TYPEDB_FACT_IDENTITY_ENCODE_FAILED = "migration_typedb_fact_identity_encode_failed", InvalidContract, "schema fact identity cannot be inspected for reserved labels";
    MIGRATION_TYPEDB_FOREIGN_MANAGED_SCOPE = "migration_typedb_foreign_managed_scope", Integrity, "managed database is already bound to a different migration scope";
    MIGRATION_TYPEDB_FOREIGN_RETIREMENT = "migration_typedb_foreign_retirement", Integrity, "retirement identity and digest are absent from the open rollback plan";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_FROZEN_SCHEMA_INVALID = "migration_typedb_frozen_schema_invalid", InvalidContract, "Migration typedb frozen schema invalid";
    MIGRATION_TYPEDB_IDENTITY_MISMATCH = "migration_typedb_identity_mismatch", Integrity, "persisted migration record does not match independently verified execution evidence";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_JOURNAL_CONTROL_SCHEMA_ABSENT = "migration_typedb_journal_control_schema_absent", Integrity, "Migration typedb journal control schema absent";
    MIGRATION_TYPEDB_JOURNAL_DATABASE_NAME_MISMATCH = "migration_typedb_journal_database_name_mismatch", InvalidContract, "journal database name is not the one-to-one derivative of the managed database";
    MIGRATION_TYPEDB_JOURNAL_DATABASE_NOT_EXCLUSIVE = "migration_typedb_journal_database_not_exclusive", Integrity, "journal database contains non-journal schema and will not be claimed or modified";
    MIGRATION_TYPEDB_JOURNAL_OWNER_MISMATCH = "migration_typedb_journal_owner_mismatch", Integrity, "journal database owner identity is missing, duplicated, or bound to another managed database or scope";
    MIGRATION_TYPEDB_JOURNAL_OWNER_SCOPE_MISMATCH = "migration_typedb_journal_owner_scope_mismatch", InvalidContract, "migration operation scope differs from the journal database owner identity";
    MIGRATION_TYPEDB_JOURNAL_TYPEQL_SHAPE = "migration_typedb_journal_typeql_shape", InvalidContract, "journal query cannot be lowered to TypeQL";
    MIGRATION_TYPEDB_LEGACY_LEDGER_MISMATCH = "migration_typedb_legacy_ledger_mismatch", Integrity, "legacy migration-ledger facts differ from the frozen v1 contract";
    MIGRATION_TYPEDB_LOWERING_PROFILE_MISMATCH = "migration_typedb_lowering_profile_mismatch", Integrity, "verified migration lowering differs from its manifest profile binding";
    MIGRATION_TYPEDB_MANAGED_FENCE_NOT_MONOTONIC = "migration_typedb_managed_fence_not_monotonic", Integrity, "managed fence mirror is not older than the acquired authoritative fence";
    MIGRATION_TYPEDB_MANAGED_PAIR_INCOMPLETE = "migration_typedb_managed_pair_incomplete", Integrity, "managed database carries TypeBridge control state but its journal is absent; to finish an interrupted pair deletion, use bare Database.delete_database()";
    MIGRATION_TYPEDB_MANIFEST_LOWERING_PROFILE_MISMATCH = "migration_typedb_manifest_lowering_profile_mismatch", InvalidContract, "a profile bridge ancestor differs from the lowering profile the bridge moves from";
    MIGRATION_TYPEDB_MANIFEST_SCOPE_MISMATCH = "migration_typedb_manifest_scope_mismatch", InvalidContract, "verified migration manifest differs from the store execution scope";
    MIGRATION_TYPEDB_MANIFEST_SEMANTIC_PROFILE_MISMATCH = "migration_typedb_manifest_semantic_profile_mismatch", InvalidContract, "verified migration manifest differs from the store semantic profile";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_MULTIPLE_OPEN_PLANS = "migration_typedb_multiple_open_plans", Integrity, "Migration typedb multiple open plans";
    MIGRATION_TYPEDB_OBSERVATION_AMBIGUOUS = "migration_typedb_observation_ambiguous", Integrity, "live managed schema state matches contradictory candidates";
    MIGRATION_TYPEDB_OBSERVATION_NO_CANDIDATE_MATCH = "migration_typedb_observation_no_candidate_match", Integrity, "live managed schema state equals neither supplied candidate";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_OBSERVATION_REBUILD_FAILED = "migration_typedb_observation_rebuild_failed", Integrity, "Migration typedb observation rebuild failed";
    MIGRATION_TYPEDB_OPEN_PLAN = "migration_typedb_open_plan", Integrity, "journal contains an open execution plan; restore its manifests and retry, or use migration abandon-plan";
    MIGRATION_TYPEDB_OPEN_PLAN_EXISTS = "migration_typedb_open_plan_exists", InvalidContract, "migration scope already has an open execution plan";
    MIGRATION_TYPEDB_OPEN_PLAN_MISSING = "migration_typedb_open_plan_missing", InvalidContract, "migration journal write requires one open execution plan";
    MIGRATION_TYPEDB_PAIR_CHANGED_AFTER_DELETE_PREVIEW = "migration_typedb_pair_changed_after_delete_preview", Integrity, "database pair changed after destructive admission; inspect and approve again";
    MIGRATION_TYPEDB_PAYLOAD_DIGEST_MISMATCH = "migration_typedb_payload_digest_mismatch", Integrity, "migration journal payload digest does not match its bytes";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_PLAN_CONTEXT_MISSING = "migration_typedb_plan_context_missing", InvalidContract, "Migration typedb plan context missing";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_PLAN_MANIFEST_MISMATCH = "migration_typedb_plan_manifest_mismatch", Integrity, "Migration typedb plan manifest mismatch";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_PLAN_MANIFEST_MISSING = "migration_typedb_plan_manifest_missing", Integrity, "Migration typedb plan manifest missing";
    MIGRATION_TYPEDB_PREPARE_SOURCE_MISMATCH = "migration_typedb_prepare_source_mismatch", Integrity, "live managed state is not the exact transaction-group source";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_PROVIDER_ERROR = "migration_typedb_provider_error", InvalidContract, "Migration typedb provider error";
    MIGRATION_TYPEDB_QUERY_RETURNED_NO_DOCUMENTS = "migration_typedb_query_returned_no_documents", Integrity, "TypeDB control query returned no document result";
    MIGRATION_TYPEDB_RECORD_EVENT_KIND_UNKNOWN = "migration_typedb_record_event_kind_unknown", InvalidContract, "persisted migration record event kind is unsupported";
    MIGRATION_TYPEDB_RECORD_FENCE_INVALID = "migration_typedb_record_fence_invalid", InvalidContract, "persisted migration record has no canonical fence";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_RECORD_HEADER_INVALID = "migration_typedb_record_header_invalid", InvalidContract, "Migration typedb record header invalid";
    MIGRATION_TYPEDB_RECORD_IDENTITY_MISMATCH = "migration_typedb_record_identity_mismatch", Integrity, "persisted migration record does not match independently verified execution evidence";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_RECORD_KIND_UNKNOWN = "migration_typedb_record_kind_unknown", InvalidContract, "Migration typedb record kind unknown";
    MIGRATION_TYPEDB_RECORD_NOT_UTF8 = "migration_typedb_record_not_utf8", InvalidContract, "canonical migration record bytes are not UTF-8";
    MIGRATION_TYPEDB_RECORD_VERSION_UNSUPPORTED = "migration_typedb_record_version_unsupported", InvalidContract, "persisted migration record format is unsupported";
    MIGRATION_TYPEDB_RETIREMENT_CONFLICT = "migration_typedb_retirement_conflict", Integrity, "retirement target is not active in the applied ledger";
    MIGRATION_TYPEDB_ROW_MALFORMED = "migration_typedb_row_malformed", InvalidContract, "TypeDB migration control row is missing a canonical scalar field";
    // Several sites use this code with different texts.
    MIGRATION_TYPEDB_SCHEMA_GUARD_CLEANUP_UNCERTAIN = "migration_typedb_schema_guard_cleanup_uncertain", Integrity, "Migration typedb schema guard cleanup uncertain";
    MIGRATION_TYPEDB_SEMANTIC_PROFILE_UNSUPPORTED = "migration_typedb_semantic_profile_unsupported", InvalidContract, "semantic profile cannot run connected TypeDB migrations; expected one of";
    MIGRATION_TYPEDB_SEQUENCE_OVERFLOW = "migration_typedb_sequence_overflow", ResourceLimit, "migration journal sequence exhausted the u64 domain";
    MIGRATION_TYPEDB_SERVER_VERSION_UNKNOWN = "migration_typedb_server_version_unknown", InvalidContract, "migration execution requires a negotiated TypeDB server version";
    MIGRATION_TYPEDB_STATE_SCOPE_MISMATCH = "migration_typedb_state_scope_mismatch", InvalidContract, "managed migration state differs from the provider execution scope";
    MIGRATION_TYPEDB_STATE_SEMANTIC_PROFILE_MISMATCH = "migration_typedb_state_semantic_profile_mismatch", InvalidContract, "managed migration state differs from the provider semantic profile";
    MIGRATION_TYPEDB_TRANSACTION_GROUP_MISSING_DELTA = "migration_typedb_transaction_group_missing_delta", Integrity, "verified transaction group does not end in schema-delta evidence";
    MIGRATION_TYPEDB_TRANSACTION_GROUP_OUT_OF_BOUNDS = "migration_typedb_transaction_group_out_of_bounds", Integrity, "verified transaction group does not name a plan step";
    MIGRATION_UPGRADE_PROFILE_BRIDGE_MISSING = "migration_upgrade_profile_bridge_missing", InvalidContract, "the canonical history carries no profile-upgrade bridge to record";
    MIGRATION_UPGRADE_PROFILE_DIVERGENT_HEADS = "migration_upgrade_profile_divergent_heads", InvalidContract, "a profile upgrade needs one history head; merge the heads first";
    MIGRATION_UPGRADE_PROFILE_DOWNGRADE = "migration_upgrade_profile_downgrade", InvalidContract, "the migration history is on a newer profile than the workspace";
    MIGRATION_UPGRADE_PROFILE_EMPTY_HISTORY = "migration_upgrade_profile_empty_history", InvalidContract, "an empty migration history has no TypeDB line to upgrade from";
    MIGRATION_UPGRADE_PROFILE_LEDGER_NOT_AT_BRIDGE_PARENT = "migration_upgrade_profile_ledger_not_at_bridge_parent", InvalidContract, "the applied ledger does not stand at the last migration before the profile bridge";
    MIGRATION_UPGRADE_PROFILE_LIVE_DRIFT = "migration_upgrade_profile_live_drift", InvalidContract, "live managed schema differs from the history head it is upgraded from";
    MIGRATION_UPGRADE_PROFILE_LIVE_EXPORT_FAILED = "migration_upgrade_profile_live_export_failed", InvalidContract, "managed database schema cannot be exported for the profile upgrade";
    MIGRATION_UPGRADE_PROFILE_RETIRED_HISTORY = "migration_upgrade_profile_retired_history", UnsupportedCapability, "the migration history is on the retired profile typedb-3.12.1/v1; this release cannot bridge it";
    MIGRATION_UPGRADE_PROFILE_SAME_PROFILE = "migration_upgrade_profile_same_profile", InvalidContract, "the migration history is already on the workspace profile";
    MIGRATION_UPGRADE_PROFILE_TARGET_MISMATCH = "migration_upgrade_profile_target_mismatch", InvalidContract, "the profile bridge does not move to a newer profile equal to the execution profile";
    MIGRATION_UPGRADE_PROFILE_TARGET_NOT_WORKSPACE_PROFILE = "migration_upgrade_profile_target_not_workspace_profile", InvalidContract, "The upgrade target is not the workspace semantic profile";
    MIGRATION_UPGRADE_PROFILE_UNSUPPORTED_HISTORY = "migration_upgrade_profile_unsupported_history", InvalidContract, "the migration history is on a profile with no migration registry";
    MIGRATION_UPGRADE_PROFILE_UNSUPPORTED_TARGET = "migration_upgrade_profile_unsupported_target", InvalidContract, "the workspace semantic profile is not a migration profile";
    // Several sites use this code with different texts.
    MIGRATION_USER_STEP_DUPLICATE = "migration_user_step_duplicate", InvalidContract, "Migration user step duplicate";
    // Several sites use this code with different texts.
    MIGRATION_USER_STEP_FAILED = "migration_user_step_failed", InvalidContract, "Migration user step failed";
    MIGRATION_USER_STEP_PANICKED = "migration_user_step_panicked", InvalidContract, "user migration callback panicked; its transaction will be rolled back";
    MIGRATION_USER_STEP_UNREGISTERED = "migration_user_step_unregistered", InvalidContract, "user data step requires a registered callback in an SDK migration catalog; CLI apply cannot execute user code";
    MISSING_C_PROJECTION_IDENTIFIER = "missing_c_projection_identifier", InvalidContract, "C projection omits a required create, reference, query-token, player-union, or plays identifier";
    MISSING_C_SYMBOL_PREFIX = "missing_c_symbol_prefix", InvalidContract, "C projection configuration omits its symbol prefix";
    MISSING_COLLECTION_MEMBER = "missing_collection_member", Integrity, "A collection member has no evidence";
    MISSING_CONCRETE_TYPE = "missing_concrete_type", Integrity, "A provider row omitted its concrete type";
    MISSING_FIELD_EVIDENCE = "missing_field_evidence", InvalidInput, "Required field evidence is absent";
    MISSING_HYDRATED_CONCEPT = "missing_hydrated_concept", ResultDecode, "batched hydration omitted a requested binding/IID pair";
    MISSING_IID = "missing_iid", Integrity, "A provider row omitted its IID";
    MISSING_LOWERED_ATTRIBUTE = "missing_lowered_attribute", InvalidPlan, "validated field is no longer owned by its descriptor";
    MISSING_LOWERED_FIELD_DESCRIPTOR = "missing_lowered_field_descriptor", InvalidPlan, "validated field owner is no longer registered";
    MISSING_ORDER_VALUE = "missing_order_value", ResultDecode, "provider omitted a value required by stable ordering";
    MISSING_PAGE_ROOT = "missing_page_root", InvalidPlan, "page root must appear exactly once as a singular output slot";
    MISSING_PAGE_TOTAL = "missing_page_total", ResultDecode, "provider omitted a requested same-snapshot page total";
    // Several sites use this code with different texts.
    MISSING_PLAYER_IID = "missing_player_iid", Integrity, "A provider role player omitted its IID";
    MISSING_PLAYER_TYPE = "missing_player_type", Integrity, "A provider role player omitted its concrete type";
    MISSING_PROVIDER_BINDING = "missing_provider_binding", ResultDecode, "Missing provider binding";
    MISSING_PROVIDER_CAPABILITY = "missing_provider_capability", UnsupportedCapability, "provider does not advertise every capability required by this request";
    MISSING_PROVIDER_CONCEPT_ID = "missing_provider_concept_id", ResultDecode, "TypeDB selected binding did not contain an IID";
    MISSING_REFERENCE_IDENTITY = "missing_reference_identity", InvalidInput, "A projected reference requires a canonical IID or one projected key";
    MISSING_REMOTE_CAPABILITY = "missing_remote_capability", UnsupportedCapability, "the remote executor does not advertise one required capability";
    MISSING_REQUIRED_FIELD = "missing_required_field", InvalidInput, "A required projected ownership has no value";
    MISSING_REQUIRED_MEMBER = "missing_required_member", InvalidInput, "Missing required member";
    MISSING_REQUIRED_ROLE = "missing_required_role", InvalidInput, "A required projected role has no player";
    MISSING_REQUIRED_STRUCT_MEMBER = "missing_required_struct_member", InvalidInput, "A required struct member has no value";
    MISSING_ROLE_EVIDENCE = "missing_role_evidence", InvalidInput, "Required relation role evidence is missing";
    MISSING_RUST_PROJECTION_IDENTIFIER = "missing_rust_projection_identifier", InvalidContract, "Rust projection omits a required create, reference, query-token, player-union, or plays identifier";
    MISSING_SCHEMA_DOCUMENT_KEY = "missing_schema_document_key", InvalidContract, "required schema key is missing";
    MISSING_TARGET_PROJECTION_HANDLER = "missing_target_projection_handler", InvalidContract, "projection fingerprint inputs omit the target's generator handler";
    MISSING_TYPEQL_FUNCTION_BODY_SPAN = "missing_typeql_function_body_span", InvalidContract, "TypeQL parser did not retain the function body span";
    MISSING_VALUE_ORDER_UNSUPPORTED = "missing_value_order_unsupported", UnsupportedCapability, "the selected provider cannot preserve first/last missing-value ordering";
    MIXED_RANGE_ANNOTATION_DOMAIN = "mixed_range_annotation_domain", InvalidContract, "range bounds require one exact scalar domain";
    MIXED_VALUES_ANNOTATION_DOMAIN = "mixed_values_annotation_domain", InvalidContract, "values annotations require one exact scalar domain";
    // Several sites use this code with different texts.
    MODEL_NOT_CONSTRUCTIBLE = "model_not_constructible", InvalidInput, "Model not constructible";
    // Several sites use this code with different texts.
    MODEL_NOT_CREATABLE = "model_not_creatable", InvalidInput, "Model not creatable";
    // Several sites use this code with different texts.
    MODEL_NOT_PROJECTED = "model_not_projected", InvalidInput, "Model not projected";
    MULTIPLE_DIRECT_SCHEMA_PARENTS = "multiple_direct_schema_parents", InvalidContract, "schema type has more than one direct parent";
    MULTIPLE_REFERENCE_KEYS_WITHOUT_IID = "multiple_reference_keys_without_iid", InvalidInput, "Multiple reference keys without iid";
    MULTIPLE_TYPE_PARENTS = "multiple_type_parents", InvalidContract, "a schema type has more than one same-kind parent";
    MULTIPLE_YAML_DOCUMENTS = "multiple_yaml_documents", InvalidContract, "a schema source must contain exactly one YAML document";
    MUTATION_REHYDRATION_MISSING = "mutation_rehydration_missing", Integrity, "The exact mutation did not produce one rehydratable provider row";
    NAMED_DECLARATION_CARDINALITY_MISMATCH = "named_declaration_cardinality_mismatch", InvalidPlan, "named row field annotation does not match its selected cardinality";
    NAMED_DECLARATION_DESCRIPTOR_MISMATCH = "named_declaration_descriptor_mismatch", InvalidPlan, "named row field annotation does not match its selected descriptor";
    NAMED_DECLARATION_LENGTH_MISMATCH = "named_declaration_length_mismatch", InvalidPlan, "named row declaration and selected output must have equal length";
    NAMED_DECLARATION_NAME_MISMATCH = "named_declaration_name_mismatch", InvalidPlan, "declared named row field does not match selected field";
    NO_RESULT = "no_result", Cardinality, "The query selected no result where exactly one was required";
    NON_CANONICAL_BINDING_ID = "non_canonical_binding_id", InvalidPlan, "binding IDs must be contiguous in canonical plan order";
    NON_CANONICAL_CROSS_JOIN = "non_canonical_cross_join", InvalidPlan, "cross-join pairs must contain two distinct bindings in ascending order";
    NON_CANONICAL_DECLARED_SCHEMA = "non_canonical_declared_schema", InvalidContract, "declared schema bytes normalize after trusted reconstruction";
    NON_CANONICAL_DIAGNOSTIC = "non_canonical_diagnostic", InvalidPlan, "diagnostic bytes are valid JSON but not the canonical encoding";
    NON_CANONICAL_FIELD = "non_canonical_field", InvalidPlan, "field identity is not canonical";
    // Several sites use this code with different texts.
    NON_CANONICAL_GENERATED_DESCRIPTOR = "non_canonical_generated_descriptor", InvalidContract, "Non canonical generated descriptor";
    NON_CANONICAL_INTEGER_VALUE = "non_canonical_integer_value", InvalidContract, "integer annotation value is not canonically spelled";
    NON_CANONICAL_JSON = "non_canonical_json", InvalidContract, "input is valid JSON but not the canonical encoding";
    NON_CANONICAL_REACHABLE_RELATION = "non_canonical_reachable_relation", InvalidPlan, "bounded reachability relation identity is not canonical";
    NON_CANONICAL_ROLE = "non_canonical_role", InvalidPlan, "role identity is not canonical";
    NON_CANONICAL_ROLE_EDGE_IDS = "non_canonical_role_edge_ids", InvalidPlan, "role-edge IDs must be unique and contiguous from zero";
    NON_CANONICAL_RUNTIME_PROJECTION = "non_canonical_runtime_projection", InvalidContract, "runtime projection bytes normalize after trusted reconstruction";
    NON_CANONICAL_SCHEMA_DELTA = "non_canonical_schema_delta", InvalidContract, "schema delta bytes normalize after trusted reconstruction";
    NON_CANONICAL_UNSIGNED_INTEGER = "non_canonical_unsigned_integer", InvalidContract, "unsigned integer is not canonically spelled";
    NON_SCALAR_ORDER_EVIDENCE = "non_scalar_order_evidence", ResultDecode, "provider returned multiple values for a validated scalar order field";
    NON_SCALAR_ORDER_FIELD = "non_scalar_order_field", InvalidPlan, "order fields must be scalar descriptor ownerships";
    NON_SCALAR_REDUCE_FIELD = "non_scalar_reduce_field", InvalidPlan, "reducer inputs must be scalar descriptor ownerships";
    NON_STRING_YAML_KEY = "non_string_yaml_key", InvalidContract, "schema document mapping keys must be strings";
    NONCANONICAL_DATE = "noncanonical_date", InvalidInput, "Noncanonical date";
    NONCANONICAL_DATETIME = "noncanonical_datetime", InvalidInput, "Noncanonical datetime";
    NONCANONICAL_DATETIME_TZ = "noncanonical_datetime_tz", InvalidInput, "Noncanonical datetime tz";
    NONCANONICAL_DECIMAL = "noncanonical_decimal", InvalidInput, "Noncanonical decimal";
    NONCANONICAL_DOUBLE = "noncanonical_double", InvalidInput, "Noncanonical double";
    NONCANONICAL_DURATION = "noncanonical_duration", InvalidInput, "Noncanonical duration";
    NONCANONICAL_HYDRATED_IID = "noncanonical_hydrated_iid", Integrity, "The hydrated thing IID is not canonical TypeDB identity text";
    // Several sites use this code with different texts.
    NONCANONICAL_IID = "noncanonical_iid", InvalidInput, "Noncanonical iid";
    NONCANONICAL_PLAYER_IID = "noncanonical_player_iid", InvalidInput, "A relation reference IID must be canonical";
    NONEXISTENT_NAMED_TIMEZONE_LOCAL_DATETIME = "nonexistent_named_timezone_local_datetime", InvalidContract, "named timezone local datetime does not map to a UTC instant";
    NOT_UNIQUE = "not_unique", Cardinality, "The query selected more than one distinct result where exactly one was required";
    NULLABLE_ORDER_FIELD_UNSUPPORTED = "nullable_order_field_unsupported", UnsupportedCapability, "the selected provider cannot window by a nullable order field without filtering missing roots";
    OPERATION_REJECTED = "operation_rejected", InvalidInput, "The operation was rejected before provider completion";
    OPTIONAL_FUNCTION_RETURN_UNSUPPORTED = "optional_function_return_unsupported", InvalidPlan, "generated match functions require a non-optional scalar return";
    ORDER_ON_SINGULAR_SELECTION = "order_on_singular_selection", InvalidPlan, "collection-member ordering applies only to collection selections";
    ORDER_SCOPE_MISMATCH = "order_scope_mismatch", InvalidPlan, "order field is outside the operation's permitted binding scope";
    ORDER_VALUE_TYPE_MISMATCH = "order_value_type_mismatch", ResultDecode, "provider order values are not mutually comparable";
    ORDERED_DISTINCT_DUPLICATE = "ordered_distinct_duplicate", InvalidInput, "The ordered-distinct projected collection contains a duplicate canonical member";
    ORDERED_PLAYING_PROJECTION = "ordered_playing_projection", InvalidContract, "playing multiplicity must remain unordered";
    OVERLAPPING_SCHEMA_SOURCE_PATTERNS = "overlapping_schema_source_patterns", InvalidContract, "schema source is selected by more than one pattern";
    OWNS_CONSTRAINT_NOT_NARROWING = "owns_constraint_not_narrowing", InvalidContract, "Owns constraint not narrowing";
    PAGE_OPERATION_MISMATCH = "page_operation_mismatch", ResultDecode, "typed page plan does not belong to a PageBy operation";
    PAGE_REMATCH_ANSWER_KIND = "page_rematch_answer_kind", ResultDecode, "page re-match returned a row instead of a hydrated document";
    PAGE_ROOT_MISMATCH = "page_root_mismatch", ResultDecode, "provider page root does not match the validated operation";
    PAGE_TOTAL_LENGTH_MISMATCH = "page_total_length_mismatch", ResultDecode, "provider page length is inconsistent with its same-snapshot total and window";
    PAGE_WINDOW_EXCEEDED = "page_window_exceeded", ResourceLimit, "root selection returned more distinct roots than the validated page window permits";
    PAGE_WINDOW_MISMATCH = "page_window_mismatch", ResultDecode, "provider page window does not match the validated operation";
    PARTIAL_OR_BINDING = "partial_or_binding", InvalidPlan, "every OR branch must definitely bind the same variables";
    PENDING_RESPONSE_SNAPSHOT_LIMIT = "pending_response_snapshot_limit", ResourceLimit, "Pending response snapshot limit";
    PLAN_ALREADY_BUILT = "plan_already_built", InvalidPlan, "The plan was already built; build a new recording for each plan";
    PLAN_BATCH_REQUIRES_STAGING = "plan_batch_requires_staging", ResultDecode, "bulk model proofs require the staged group path";
    PLAN_BATCH_SPLIT = "plan_batch_split", InvalidContract, "a split or empty bulk has no single wire plan";
    PLAN_BUILDER_BULK_PROJECTION = "plan_builder_bulk_projection", InvalidPlan, "Model bulk writes answer matched counts or fetched documents";
    PLAN_BUILDER_BULK_SCALAR_OWNERSHIPS = "plan_builder_bulk_scalar_ownerships", InvalidPlan, "Generated bulk writes require scalar ownerships";
    PLAN_BUILDER_BULK_SPLIT_REQUIRED = "plan_builder_bulk_split_required", InvalidPlan, "Finalize model bulk writes with build_plans";
    PLAN_BUILDER_DUPLICATE_BULK_FIELD = "plan_builder_duplicate_bulk_field", InvalidContract, "a bulk row assigns one field twice";
    // Several sites use this code with different texts.
    PLAN_BUILDER_EXPR_INVALID = "plan_builder_expr_invalid", InvalidContract, "Plan builder expr invalid";
    PLAN_BUILDER_HANDLE_UNKNOWN = "plan_builder_handle_unknown", InvalidContract, "a plan handle does not belong to this builder";
    // Several sites use this code with different texts.
    PLAN_BUILDER_MIXED_INPUTS = "plan_builder_mixed_inputs", InvalidContract, "Plan builder mixed inputs";
    // Several sites use this code with different texts.
    PLAN_BUILDER_MODEL_PROJECTION = "plan_builder_model_projection", InvalidPlan, "A model result requires fetched documents";
    PLAN_BUILDER_ROW_ARITY = "plan_builder_row_arity", InvalidContract, "Plan builder row arity";
    PLAN_BUILDER_UNKNOWN_SITE = "plan_builder_unknown_site", InvalidContract, "an implicit input site must name an existing binding";
    PLAN_CELL_KIND_MISMATCH = "plan_cell_kind_mismatch", InvalidInput, "The selected cell does not have the requested model or scalar domain";
    PLAN_CELL_MODEL_MISMATCH = "plan_cell_model_mismatch", InvalidInput, "The selected model column has another declared model type";
    PLAN_COLUMN_OUT_OF_RANGE = "plan_column_out_of_range", InvalidInput, "The requested column is outside this result";
    PLAN_CONTEXT_ASYNC = "plan_context_async", InvalidPlan, "Plan.build requires a synchronous callback";
    PLAN_CONTEXT_MISSING = "plan_context_missing", InvalidPlan, "Generated plan helpers require an open plan recording";
    PLAN_DUPLICATE_MATCH_FIELD = "plan_duplicate_match_field", InvalidInput, "a named match field was supplied more than once";
    PLAN_FETCH_ROLES_INVALID = "plan_fetch_roles_invalid", InvalidContract, "each role needs its required flag";
    PLAN_INPUT_DUPLICATE = "plan_input_duplicate", InvalidContract, "an input row gives one column twice";
    PLAN_LITERAL_INVALID = "plan_literal_invalid", InvalidInput, "a plan literal is not a canonical value";
    PLAN_MODEL_REGISTRY_INVALID = "plan_model_registry_invalid", InvalidInput, "The captured model registry is invalid";
    PLAN_NOT_BUILT = "plan_not_built", InvalidPlan, "Build the template before binding rows";
    PLAN_RESULT_DECODER_REQUIRED = "plan_result_decoder_required", InvalidContract, "a typed template needs its result decoder";
    PLAN_RESULT_NOT_MODELS = "plan_result_not_models", InvalidInput, "This terminal does not select models";
    PLAN_RESULT_NOT_ROWS = "plan_result_not_rows", InvalidInput, "This terminal does not select tuple rows";
    PLAN_RESULT_SELECTION_UNKNOWN = "plan_result_selection_unknown", InvalidContract, "the result selection is unknown";
    PLAN_RESULT_SHAPE = "plan_result_shape", ResultDecode, "the committed answer does not match the selected result";
    PLAN_RETURNING_EMPTY = "plan_returning_empty", InvalidInput, "A rows plan requires at least one result column";
    PLAN_RETURNING_MODELS_AFTER_WRITE = "plan_returning_models_after_write", Integrity, "Plan returning models after write";
    PLAN_RETURNING_MODELS_BINDING_LIMIT = "plan_returning_models_binding_limit", Integrity, "partition IID grouping exceeds the native binding ceiling";
    PLAN_RETURNING_MODELS_DESCRIPTOR = "plan_returning_models_descriptor", Integrity, "Model descriptors cannot be fingerprinted";
    PLAN_RETURNING_MODELS_GIVEN_WINDOW = "plan_returning_models_given_window", UnsupportedCapability, "Splitting distinct model selections across several given rows is unsupported";
    PLAN_RETURNING_MODELS_SHAPE = "plan_returning_models_shape", Integrity, "the authored plan cannot be split into a complete static model projection";
    PLAN_RETURNING_MODELS_SLOT_LIMIT = "plan_returning_models_slot_limit", Integrity, "model projection exceeds the supported model slot count";
    PLAN_ROW_OUT_OF_RANGE = "plan_row_out_of_range", InvalidInput, "The requested row is outside this result";
    PLAN_SCHEMA_MISMATCH = "plan_schema_mismatch", InvalidPlan, "One plan uses one generated schema package";
    PLAYER_NOT_ALLOWED = "player_not_allowed", InvalidInput, "The selected player is outside the role";
    PLAYER_NOT_CONSTRUCTIBLE = "player_not_constructible", InvalidInput, "The selected player is not constructible";
    PLAYER_NOT_PROJECTED = "player_not_projected", InvalidInput, "The selected player is not projected";
    PLAYER_REFERENCE_NOT_PROJECTED = "player_reference_not_projected", InvalidInput, "The selected player has no projected reference target";
    PREDICATE_EVIDENCE_MISMATCH = "predicate_evidence_mismatch", ResultDecode, "provider hydration does not contain a witness for each authored comparison";
    PREDICATE_LIMIT_EXCEEDED = "predicate_limit_exceeded", ResourceLimit, "predicate tree exceeds canonical size or depth limits";
    // Several sites use this code with different texts.
    PREDICATE_VALUE_TYPE_MISMATCH = "predicate_value_type_mismatch", ResultDecode, "Predicate value type mismatch";
    PROCESSED_ITEM_COUNTER_OVERFLOW = "processed_item_counter_overflow", ResourceLimit, "processed provider item counter overflowed";
    PROCESSED_ITEM_LIMIT = "processed_item_limit", ResourceLimit, "Processed item limit exceeded";
    PROJECTED_ARCHIVE_FINGERPRINT_MISMATCH = "projected_archive_fingerprint_mismatch", Integrity, "projected archive content differs from its envelope or fingerprint";
    PROJECTED_ARCHIVE_RECORD_LIMIT = "projected_archive_record_limit", ResourceLimit, "projected archive record count is outside the supported range";
    PROJECTED_ARCHIVE_SCHEMA_MISMATCH = "projected_archive_schema_mismatch", InvalidContract, "every projected archive record must use one schema and semantic profile";
    // Several sites use this code with different texts.
    PROJECTED_ATTRIBUTE_DOMAIN_MISSING = "projected_attribute_domain_missing", Integrity, "Projected attribute domain missing";
    PROJECTED_ATTRIBUTE_IDENTITY_INVALID = "projected_attribute_identity_invalid", Integrity, "The projected ownership has an invalid attribute identity";
    PROJECTED_ATTRIBUTE_VALUE_SLOT_UNINITIALIZED = "projected_attribute_value_slot_uninitialized", InvalidInput, "Projected field attribute storage is not initialized";
    // Several sites use this code with different texts.
    PROJECTED_BATCH_ALLOCATION_EXHAUSTED = "projected_batch_allocation_exhausted", ResourceLimit, "Projected batch allocation exhausted";
    PROJECTED_BATCH_ALLOCATION_FAILED = "projected_batch_allocation_failed", ResourceLimit, "Projected batch executor could not reserve bounded owned storage";
    // Several sites use this code with different texts.
    PROJECTED_BATCH_ANSWER_KIND_INVALID = "projected_batch_answer_kind_invalid", Integrity, "Projected batch answer kind invalid";
    // Several sites use this code with different texts.
    PROJECTED_BATCH_COMPILATION_COMPLEXITY_LIMIT = "projected_batch_compilation_complexity_limit", ResourceLimit, "Projected batch compilation complexity limit";
    PROJECTED_BATCH_DELETE_IDENTITY_CHANGED = "projected_batch_delete_identity_changed", Integrity, "A projected delete returned a different or malformed target IID";
    PROJECTED_BATCH_HYDRATION_DUPLICATE = "projected_batch_hydration_duplicate", Integrity, "Provider hydration repeated one root within its input row";
    PROJECTED_BATCH_HYDRATION_TARGET_MISSING = "projected_batch_hydration_target_missing", Integrity, "Provider hydration omitted its mutation identity";
    PROJECTED_BATCH_INPUT_UNIT_BYTE_LIMIT = "projected_batch_input_unit_byte_limit", ResourceLimit, "One complete input ordinal exceeds the canonical input ceiling";
    PROJECTED_BATCH_MUTATION_IDENTITY_INVALID = "projected_batch_mutation_identity_invalid", Integrity, "A projected batch mutation returned a malformed IID field";
    PROJECTED_BATCH_MUTATION_RESULT_DUPLICATE = "projected_batch_mutation_result_duplicate", Integrity, "A projected batch mutation repeated one input ordinal";
    // Several sites use this code with different texts.
    PROJECTED_BATCH_ORDINAL_INVALID = "projected_batch_ordinal_invalid", Integrity, "Projected batch ordinal invalid";
    PROJECTED_BATCH_OUTPUT_BYTE_LIMIT = "projected_batch_output_byte_limit", ResourceLimit, "Projected batch output byte limit";
    PROJECTED_BATCH_OUTPUT_RESOURCE_LIMIT = "projected_batch_output_resource_limit", ResourceLimit, "Projected batch output exceeds a captured resource ceiling";
    PROJECTED_BATCH_PREPARATION_ALLOCATION_LIMIT = "projected_batch_preparation_allocation_limit", ResourceLimit, "Projected batch GivenRows preparation exceeds the captured byte ceiling";
    PROJECTED_BATCH_PROVIDER_VALUE_INVALID = "projected_batch_provider_value_invalid", Integrity, "Provider evidence omitted a required scalar string";
    PROJECTED_BATCH_REFERENCE_AMBIGUOUS = "projected_batch_reference_ambiguous", Integrity, "A projected role-player reference resolved more than one exact thing";
    PROJECTED_BATCH_REFERENCE_MISSING = "projected_batch_reference_missing", Integrity, "A projected role-player reference did not resolve exactly once";
    PROJECTED_BATCH_TRANSPORT_UNSUPPORTED = "projected_batch_transport_unsupported", UnsupportedCapability, "Projected batch execution requires TypeDB 3.12 or newer";
    PROJECTED_BATCH_UPDATE_IDENTITY_CHANGED = "projected_batch_update_identity_changed", Integrity, "A projected update returned a different exact target IID";
    PROJECTED_CODEC_CANCELLED = "projected_codec_cancelled", Cancelled, "Canonical projected codec work was cancelled before publication";
    PROJECTED_CODEC_COLLECTION_MODE_MISMATCH = "projected_codec_collection_mode_mismatch", InvalidContract, "record collection order differs from installed projection";
    PROJECTED_CODEC_CREATE_KIND = "projected_codec_create_kind", InvalidContract, "projected create has a non-thing type";
    PROJECTED_CODEC_CREATE_PLAYER_FORM = "projected_codec_create_player_form", InvalidContract, "create roles require reference players";
    PROJECTED_CODEC_DEADLINE_EXCEEDED = "projected_codec_deadline_exceeded", ResourceLimit, "Canonical projected codec work exceeded its absolute deadline";
    PROJECTED_CODEC_DECLARED_AUTHORITY_MISSING = "projected_codec_declared_authority_missing", InvalidContract, "canonical record operations require installed declared-schema authority";
    PROJECTED_CODEC_DECLARED_SCHEMA_MISMATCH = "projected_codec_declared_schema_mismatch", InvalidContract, "record declared-schema identity differs from installed authority";
    PROJECTED_CODEC_DEPTH_LIMIT = "projected_codec_depth_limit", ResourceLimit, "Canonical projected codec work exceeded a tightened resource limit";
    PROJECTED_CODEC_FIELD_MISSING = "projected_codec_field_missing", InvalidContract, "record field is not projected";
    PROJECTED_CODEC_FIELD_SET_MISMATCH = "projected_codec_field_set_mismatch", InvalidContract, "record fields do not exactly cover the installed projection";
    PROJECTED_CODEC_INPUT_LIMIT = "projected_codec_input_limit", ResourceLimit, "Canonical projected codec work exceeded a tightened resource limit";
    PROJECTED_CODEC_MEMBER_LIMIT = "projected_codec_member_limit", ResourceLimit, "Canonical projected codec work exceeded a tightened resource limit";
    // Several sites use this code with different texts.
    PROJECTED_CODEC_MODEL_MISSING = "projected_codec_model_missing", InvalidContract, "Projected codec model missing";
    PROJECTED_CODEC_OUTPUT_LIMIT = "projected_codec_output_limit", ResourceLimit, "Canonical projected codec work exceeded a tightened resource limit";
    PROJECTED_CODEC_REQUIRED_STRUCT_MEMBER_MISSING = "projected_codec_required_struct_member_missing", InvalidContract, "required struct member is absent";
    // Several sites use this code with different texts.
    PROJECTED_CODEC_ROLE_MISSING = "projected_codec_role_missing", InvalidContract, "Projected codec role missing";
    // Several sites use this code with different texts.
    PROJECTED_CODEC_ROLE_SET_MISMATCH = "projected_codec_role_set_mismatch", InvalidContract, "Projected codec role set mismatch";
    PROJECTED_CODEC_SEMANTIC_PROFILE_MISMATCH = "projected_codec_semantic_profile_mismatch", InvalidContract, "record semantic profile differs from installed authority";
    PROJECTED_CODEC_SEMANTIC_PROFILE_MISSING = "projected_codec_semantic_profile_missing", InvalidContract, "installed semantic authority has no profile";
    PROJECTED_CODEC_SNAPSHOT_KIND = "projected_codec_snapshot_kind", InvalidContract, "projected snapshot has a non-thing type";
    PROJECTED_CODEC_STRUCT_KIND = "projected_codec_struct_kind", InvalidContract, "projected struct value requires a struct type";
    PROJECTED_CODEC_STRUCT_MEMBER_COUNT = "projected_codec_struct_member_count", InvalidContract, "struct member count differs from installed projection";
    PROJECTED_CODEC_STRUCT_MEMBER_DOMAIN = "projected_codec_struct_member_domain", InvalidContract, "struct member has the wrong canonical scalar domain";
    PROJECTED_CODEC_STRUCT_MEMBER_ORDER = "projected_codec_struct_member_order", InvalidContract, "struct members differ from installed declaration order";
    PROJECTED_CODEC_STRUCT_MISSING = "projected_codec_struct_missing", InvalidContract, "struct type is absent from installed projection";
    PROJECTED_COLLECTION_CONTAINER_MISMATCH = "projected_collection_container_mismatch", InvalidInput, "Projected sequence input must use the generated exact tuple container";
    PROJECTED_CREATE_ROLE_MISSING = "projected_create_role_missing", Integrity, "The create facet refers to an absent projected role";
    PROJECTED_CRUD_ANSWER_ALLOCATION_EXHAUSTED = "projected_crud_answer_allocation_exhausted", ResourceLimit, "controlled CRUD could not reserve bounded provider-answer storage";
    PROJECTED_CRUD_BATCH_RESULT_INVALID = "projected_crud_batch_result_invalid", Integrity, "The common batch executor returned an invalid single-CRUD result shape";
    PROJECTED_CRUD_INPUT_BYTE_LIMIT = "projected_crud_input_byte_limit", ResourceLimit, "Controlled CRUD input exceeds the captured byte ceiling";
    PROJECTED_CRUD_OUTPUT_BYTE_LIMIT = "projected_crud_output_byte_limit", ResourceLimit, "Controlled CRUD projected output exceeds the captured byte ceiling";
    PROJECTED_CRUD_OUTPUT_RESOURCE_LIMIT = "projected_crud_output_resource_limit", ResourceLimit, "Controlled CRUD output exceeds a captured resource ceiling";
    // Several sites use this code with different texts.
    PROJECTED_CRUD_SINGLE_ROW_REQUIRED = "projected_crud_single_row_required", InvalidInput, "Projected crud single row required";
    // Several sites use this code with different texts.
    PROJECTED_FIELD_TOKEN_MISSING = "projected_field_token_missing", Integrity, "Projected field token missing";
    PROJECTED_FIELD_VALUE_FORM_MISMATCH = "projected_field_value_form_mismatch", InvalidInput, "Projected field values must use an exact complete attribute wrapper";
    PROJECTED_MEMBER_UNKNOWN = "projected_member_unknown", InvalidInput, "The member is not a field or role of the projected model";
    PROJECTED_MODEL_BYTE_LIMIT_EXCEEDED = "projected_model_byte_limit_exceeded", ResourceLimit, "The projected model value exceeds its total byte ceiling";
    PROJECTED_MODEL_MEMBER_LIMIT_EXCEEDED = "projected_model_member_limit_exceeded", ResourceLimit, "The projected model value exceeds its total member ceiling";
    PROJECTED_MULTIPLICITY_MISMATCH = "projected_multiplicity_mismatch", InvalidContract, "create, complete-read, and query-token facets require exact multiplicity equality";
    PROJECTED_PLAYER_TYPE_AMBIGUOUS = "projected_player_type_ambiguous", Integrity, "The provider role player label does not select one projected type";
    PROJECTED_QUERY_ALLOCATION_EXHAUSTED = "projected_query_allocation_exhausted", ResourceLimit, "The projected query result could not reserve bounded materialization storage";
    PROJECTED_QUERY_ATTRIBUTE_LIMIT = "projected_query_attribute_limit", ResourceLimit, "The projected query result exceeds its materialization ceiling";
    PROJECTED_QUERY_BYTE_LIMIT = "projected_query_byte_limit", ResourceLimit, "The projected query result exceeds its materialization ceiling";
    PROJECTED_QUERY_CELL_LIMIT = "projected_query_cell_limit", ResourceLimit, "The projected query result exceeds its materialization ceiling";
    PROJECTED_QUERY_RESULT_MISMATCH = "projected_query_result_mismatch", Integrity, "Typed query evidence cannot be projected as the validated result shape";
    PROJECTED_QUERY_ROW_LIMIT = "projected_query_row_limit", ResourceLimit, "The projected query result exceeds its materialization ceiling";
    PROJECTED_QUERY_THING_LIMIT = "projected_query_thing_limit", ResourceLimit, "The projected query result exceeds its materialization ceiling";
    PROJECTED_RANGE_DOMAIN_MISMATCH = "projected_range_domain_mismatch", Integrity, "The installed range constraint has a different scalar domain";
    PROJECTED_RECORD_DECODED_WEIGHT_LIMIT = "projected_record_decoded_weight_limit", ResourceLimit, "projected record decoded object weight exceeds its ceiling";
    PROJECTED_RECORD_DUPLICATE_FIELD = "projected_record_duplicate_field", InvalidContract, "projected record fields must be unique";
    PROJECTED_RECORD_DUPLICATE_REFERENCE_KEY = "projected_record_duplicate_reference_key", InvalidContract, "projected reference keys must be unique";
    PROJECTED_RECORD_DUPLICATE_ROLE = "projected_record_duplicate_role", InvalidContract, "projected record roles must be unique";
    PROJECTED_RECORD_DUPLICATE_STRUCT_MEMBER = "projected_record_duplicate_struct_member", InvalidContract, "projected struct members must be unique";
    PROJECTED_RECORD_FIELD_OWNER_MISMATCH = "projected_record_field_owner_mismatch", InvalidContract, "projected field identity belongs to a different owner type";
    PROJECTED_RECORD_FINGERPRINT_MISMATCH = "projected_record_fingerprint_mismatch", Integrity, "projected record content differs from its fingerprint";
    PROJECTED_RECORD_INVALID_FIELD_OWNER = "projected_record_invalid_field_owner", InvalidContract, "projected field owners must be entity or relation types";
    PROJECTED_RECORD_INVALID_REFERENCE_TYPE = "projected_record_invalid_reference_type", InvalidContract, "projected references require entity or relation types";
    PROJECTED_RECORD_KEY_LIMIT = "projected_record_key_limit", ResourceLimit, "Projected record key limit";
    PROJECTED_RECORD_MEMBER_LIMIT = "projected_record_member_limit", ResourceLimit, "Projected record member limit";
    PROJECTED_RECORD_MISSING_REFERENCE_IDENTITY = "projected_record_missing_reference_identity", InvalidContract, "a key-backed projected reference requires exactly one key";
    PROJECTED_RECORD_NONCANONICAL_IID = "projected_record_noncanonical_iid", InvalidContract, "projected record IID is not canonical";
    PROJECTED_RECORD_REFERENCE_KEY_OWNER_MISMATCH = "projected_record_reference_key_owner_mismatch", InvalidContract, "projected reference key belongs to a different thing type";
    PROJECTED_RECORD_ROLE_OWNER_MISMATCH = "projected_record_role_owner_mismatch", InvalidContract, "projected role identity belongs to a different relation type";
    PROJECTED_RECORD_ROLE_PLAYER_LIMIT = "projected_record_role_player_limit", ResourceLimit, "Projected record role player limit";
    PROJECTED_RECORD_SCHEMA_MISMATCH = "projected_record_schema_mismatch", InvalidInput, "Canonical projected record schema identity does not match the package";
    PROJECTED_RECORD_TYPE_KIND_MISMATCH = "projected_record_type_kind_mismatch", InvalidContract, "projected record type kind does not match its record kind";
    PROJECTED_RECORD_VALUE_LIMIT = "projected_record_value_limit", ResourceLimit, "Projected record value limit";
    PROJECTED_REGEX_DOMAIN_MISMATCH = "projected_regex_domain_mismatch", Integrity, "The installed regular-expression constraint has a different scalar domain";
    PROJECTED_ROLE_CANDIDATE_MISSING = "projected_role_candidate_missing", Integrity, "A validated projected role reference has no concrete provider candidate";
    // Several sites use this code with different texts.
    PROJECTED_ROLE_DESCRIPTOR_MISMATCH = "projected_role_descriptor_mismatch", Integrity, "Projected role descriptor mismatch";
    PROJECTED_ROLE_PLAYER_FORM_MISMATCH = "projected_role_player_form_mismatch", InvalidInput, "Projected role player uses a generated model form outside this exact role";
    PROJECTED_ROLE_PLAYER_KIND_MISMATCH = "projected_role_player_kind_mismatch", InvalidInput, "Projected role players must use an exact entity or relation model";
    PROJECTED_ROLE_PLAYER_VALUES_SLOT_UNINITIALIZED = "projected_role_player_values_slot_uninitialized", InvalidInput, "Projected role-player runtime values storage is not initialized";
    PROJECTED_ROLE_PLAYER_VALUES_TYPE_MISMATCH = "projected_role_player_values_type_mismatch", InvalidInput, "Projected role-player runtime values must be an exact dictionary";
    // Several sites use this code with different texts.
    PROJECTED_ROLE_TOKEN_MISSING = "projected_role_token_missing", Integrity, "Projected role token missing";
    PROJECTED_SNAPSHOT_DETACHED = "projected_snapshot_detached", InvalidInput, "A decoded canonical snapshot is detached and cannot authorize a mutation";
    PROJECTED_VALUES_DOMAIN_MISMATCH = "projected_values_domain_mismatch", Integrity, "The installed allowed-values constraint has a different scalar domain";
    PROJECTION_ABSTRACT_ATTRIBUTE_OWNERSHIP = "projection_abstract_attribute_ownership", UnsupportedCapability, "owns abstract attribute; generated models must own its concrete subtypes instead";
    // Several sites use this code with different texts.
    PROJECTION_CONFIG_TARGET_MISMATCH = "projection_config_target_mismatch", InvalidContract, "Projection config target mismatch";
    PROJECTION_DECLARATION_LIMIT_EXCEEDED = "projection_declaration_limit_exceeded", ResourceLimit, "Projection declaration limit exceeded";
    PROJECTION_EMISSION_LIMIT_EXCEEDED = "projection_emission_limit_exceeded", ResourceLimit, "Projection emission limit exceeded";
    PROJECTION_EVIDENCE_MISMATCH = "projection_evidence_mismatch", Integrity, "Generated projection evidence does not match the verified schema package";
    // Several sites use this code with different texts.
    PROJECTION_NAME_COLLISION = "projection_name_collision", InvalidContract, "Projection name collision";
    PROJECTION_READ_LIMIT_EXCEEDED = "projection_read_limit_exceeded", ResourceLimit, "Projection read limit exceeded";
    PROJECTION_ROLE_UPCAST_LIMIT_EXCEEDED = "projection_role_upcast_limit_exceeded", ResourceLimit, "projection role-upcast ancestors exceed the canonical collection limit";
    PROJECTION_SEMANTIC_PROFILE_MISSING = "projection_semantic_profile_missing", InvalidContract, "semantic schema fingerprint does not carry its semantic profile";
    PROVIDER_BINDING_MISMATCH = "provider_binding_mismatch", ResultDecode, "Provider binding mismatch";
    PROVIDER_CANCELLED = "provider_cancelled", Cancelled, "The data operation was cancelled";
    // Several sites use this code with different texts.
    PROVIDER_COUNT_CARDINALITY_INVALID = "provider_count_cardinality_invalid", Integrity, "Provider count cardinality invalid";
    PROVIDER_DATETIME_TZ_EVIDENCE_OFFSET_MISMATCH = "provider_datetime_tz_evidence_offset_mismatch", InvalidContract, "provider datetime-tz evidence offset does not match the named timezone";
    PROVIDER_DATETIME_TZ_LITERAL_OFFSET_PRECISION = "provider_datetime_tz_literal_offset_precision", InvalidContract, "TypeDB TypeQL literals cannot represent fixed offsets with seconds";
    PROVIDER_DATETIME_TZ_OFFSET_MISMATCH = "provider_datetime_tz_offset_mismatch", InvalidContract, "named timezone effective offset does not match the pinned provider resolution";
    PROVIDER_DATETIME_TZ_OUT_OF_RANGE = "provider_datetime_tz_out_of_range", InvalidContract, "datetime-tz instant is outside the pinned provider implementation range";
    // Several sites use this code with different texts.
    PROVIDER_DURATION_OUT_OF_RANGE = "provider_duration_out_of_range", InvalidInput, "Provider duration out of range";
    PROVIDER_EVIDENCE_BYTE_LIMIT = "provider_evidence_byte_limit", ResourceLimit, "provider evidence byte counter overflowed";
    PROVIDER_FREE_ROLE_PLAYER_DATABASE_ORIGIN_PRESENT = "provider_free_role_player_database_origin_present", Integrity, "A provider-free projected thing cannot contain a database-bound role player";
    PROVIDER_HYDRATION_FAILED = "provider_hydration_failed", Integrity, "Provider evidence could not be hydrated as the projected model";
    // Several sites use this code with different texts.
    PROVIDER_IDENTITY_ANSWER_INVALID = "provider_identity_answer_invalid", Integrity, "Provider identity answer invalid";
    // Several sites use this code with different texts.
    PROVIDER_IDENTITY_MISMATCH = "provider_identity_mismatch", Integrity, "Provider identity mismatch";
    PROVIDER_OPERATION_FAILED = "provider_operation_failed", Provider, "The database provider could not complete the requested operation";
    // Several sites use this code with different texts.
    PROVIDER_SCALAR_INVALID = "provider_scalar_invalid", Integrity, "Provider scalar invalid";
    PROVIDER_STATEMENT_COUNTER_OVERFLOW = "provider_statement_counter_overflow", ResourceLimit, "provider connection statement counter overflowed";
    PROVIDER_STATEMENT_FAILED = "provider_statement_failed", Provider, "provider statement failed before complete typed match evidence was produced";
    PROVIDER_STREAM_NOT_EXHAUSTED = "provider_stream_not_exhausted", ResultDecode, "provider stopped before the bounded typed statement reached its terminal frame";
    PROVIDER_TRANSACTION_CLOSE_FAILED = "provider_transaction_close_failed", Provider, "provider transaction could not be closed after typed match execution";
    PROVIDER_TRANSACTION_OPEN_FAILED = "provider_transaction_open_failed", Provider, "provider transaction could not be opened for typed match execution";
    PROVIDER_VERSION_UNSUPPORTED = "provider_version_unsupported", UnsupportedCapability, "The provider version is outside the supported execution window";
    PROXY_ADMISSION_WINDOW_INVALID = "proxy_admission_window_invalid", InvalidInput, "The proxy admission window is a positive number of milliseconds";
    PROXY_AUTHORITY_RESPONSE_INVALID = "proxy_authority_response_invalid", Integrity, "The proxy did not answer with its schema authority";
    PROXY_AUTHORITY_ROUTE_UNSUPPORTED = "proxy_authority_route_unsupported", UnsupportedCapability, "The proxy route does not reach the schema authority endpoints";
    PROXY_ENDPOINT_INVALID = "proxy_endpoint_invalid", InvalidInput, "Proxy endpoint invalid";
    PROXY_EXCHANGE_CALLER_OWNED = "proxy_exchange_caller_owned", InvalidInput, "This proxy connection's exchange is performed by the caller";
    PROXY_HEADER_INVALID = "proxy_header_invalid", InvalidInput, "a header name is set by the client itself";
    PROXY_HTTP_STATUS = "proxy_http_status", Provider, "The proxy route answered with an unexpected HTTP status";
    PROXY_RESPONSE_TOO_LARGE = "proxy_response_too_large", ResourceLimit, "Proxy response too large";
    PROXY_TRANSPORT_FAILED = "proxy_transport_failed", Provider, "Proxy transport failed";
    PROXY_TRANSPORT_FAILURE = "proxy_transport_failure", Provider, "The caller-owned proxy transport failed";
    PYTHON_EMITTER_EVIDENCE_MISMATCH = "python_emitter_evidence_mismatch", InvalidContract, "projection target, handler, or resource evidence does not match this emitter";
    PYTHON_EMITTER_FACET_MISMATCH = "python_emitter_facet_mismatch", InvalidContract, "Python emitter facet mismatch";
    PYTHON_EMITTER_NAME_COLLISION = "python_emitter_name_collision", InvalidContract, "Python emitter name collision";
    PYTHON_NAMING_POLICY_REQUIRES_REGENERATION = "python_naming_policy_requires_regeneration", InvalidContract, "this Python package uses naming policy v1; regenerate it with the current generator";
    QUERY_ADAPTER_COLLECTION_ORDER_PROOF = "query_adapter_collection_order_proof", Integrity, "validated collection output lacks its stable-order proof";
    // Several sites use this code with different texts.
    QUERY_ADAPTER_DESCRIPTOR_MALFORMED = "query_adapter_descriptor_malformed", Integrity, "Query adapter descriptor malformed";
    QUERY_ADAPTER_FUNCTION_SCOPE = "query_adapter_function_scope", Integrity, "schema-function predicates must remain in the root conjunction";
    QUERY_ADAPTER_FUNCTION_STATE = "query_adapter_function_state", Integrity, "schema-function predicates require native plan adaptation";
    QUERY_ADAPTER_LITERAL_BYTE_LIMIT = "query_adapter_literal_byte_limit", ResourceLimit, "a predicate literal exceeds the canonical artifact byte ceiling";
    QUERY_ADAPTER_LITERAL_STATE = "query_adapter_literal_state", Integrity, "validated literal adaptation produced no canonical or released value";
    // Several sites use this code with different texts.
    QUERY_ADAPTER_REGISTRY_AUTHORITY_MISMATCH = "query_adapter_registry_authority_mismatch", Integrity, "Query adapter registry authority mismatch";
    // Several sites use this code with different texts.
    QUERY_ADAPTER_REGISTRY_PROJECTION = "query_adapter_registry_projection", Integrity, "Query adapter registry projection";
    QUERY_ADAPTER_ROLE_OWNER = "query_adapter_role_owner", Integrity, "validated role owner is not relation-kind";
    // Several sites use this code with different texts.
    QUERY_ADAPTER_SCHEMA_MISMATCH = "query_adapter_schema_mismatch", Integrity, "Query adapter schema mismatch";
    // Several sites use this code with different texts.
    QUERY_ADAPTER_UNKNOWN_BINDING = "query_adapter_unknown_binding", Integrity, "Query adapter unknown binding";
    QUERY_ADAPTER_VALIDATED_LITERAL_MALFORMED = "query_adapter_validated_literal_malformed", Integrity, "a validated V1 literal no longer satisfies its released scalar domain";
    QUERY_AST_LOWERING = "query_ast_lowering", Integrity, "validated query cannot be represented by the TypeQL adapter";
    QUERY_BORROWED_TRANSACTION_NOT_READ = "query_borrowed_transaction_not_read", InvalidInput, "Typed query terminals require a borrowed read transaction";
    QUERY_BUILDER_SCALAR_HOST_TYPE = "query_builder_scalar_host_type", InvalidContract, "host scalar kind does not match the declared canonical value type";
    QUERY_BUILDER_SCALAR_INTEGER_RANGE = "query_builder_scalar_integer_range", InvalidContract, "long scalar must fit the exact signed 64-bit domain";
    QUERY_BUILDER_SCALAR_UNICODE = "query_builder_scalar_unicode", InvalidContract, "string scalar must be valid Unicode without surrogate code points";
    QUERY_BUILDER_VALUE_TYPE = "query_builder_value_type", InvalidContract, "integer plan values use the spelling integer";
    QUERY_DEADLINE_EXCEEDED = "query_deadline_exceeded", ResourceLimit, "Query deadline exceeded";
    QUERY_FIXTURE = "query_fixture", InvalidContract, "fixture diagnostic";
    // Several sites use this code with different texts.
    QUERY_GIVEN_VALUE_UNSUPPORTED = "query_given_value_unsupported", InvalidContract, "Query given value unsupported";
    QUERY_HOST_STRING_TYPE = "query_host_string_type", InvalidContract, "host string input must be a string value";
    QUERY_HOST_STRING_UNICODE = "query_host_string_unicode", InvalidContract, "host string input must be valid Unicode without surrogate code points";
    // Several sites use this code with different texts.
    QUERY_INVOCATION_INPUT_BYTE_LIMIT = "query_invocation_input_byte_limit", ResourceLimit, "Query invocation input byte limit";
    // Several sites use this code with different texts.
    QUERY_INVOCATION_INPUTS_UNENCODABLE = "query_invocation_inputs_unencodable", InvalidContract, "Query invocation inputs unencodable";
    QUERY_INVOCATION_MISSING_INPUTS = "query_invocation_missing_inputs", InvalidContract, "the plan declares input columns and requires at least one row";
    QUERY_INVOCATION_MISSING_VALUE = "query_invocation_missing_value", InvalidContract, "a required input column carries no value";
    // Several sites use this code with different texts.
    QUERY_INVOCATION_ROW_ARITY = "query_invocation_row_arity", InvalidContract, "Query invocation row arity";
    QUERY_INVOCATION_ROW_LIMIT = "query_invocation_row_limit", ResourceLimit, "invocation input row count exceeds the structural ceiling";
    // Several sites use this code with different texts.
    QUERY_INVOCATION_UNEXPECTED_INPUTS = "query_invocation_unexpected_inputs", InvalidPlan, "Query invocation unexpected inputs";
    QUERY_INVOCATION_VALUE_TYPE = "query_invocation_value_type", InvalidContract, "input value type differs from the declared column type";
    QUERY_LIMITS_AFTER_BINDING = "query_limits_after_binding", InvalidPlan, "Query limits must be set before the session creates a binding";
    QUERY_LIMITS_INVALID = "query_limits_invalid", InvalidInput, "Query limits invalid";
    // Several sites use this code with different texts.
    QUERY_MISSING_INPUT_VALUE = "query_missing_input_value", InvalidContract, "Query missing input value";
    // Several sites use this code with different texts.
    QUERY_MODEL_ATTRIBUTE_LIMIT = "query_model_attribute_limit", ResourceLimit, "Query model attribute limit";
    QUERY_MODEL_BYTE_LIMIT = "query_model_byte_limit", ResourceLimit, "provider answer exceeded the response-byte ceiling";
    QUERY_MODEL_COLLECTION_LIMIT = "query_model_collection_limit", ResourceLimit, "collected slots exceed the collection budget";
    QUERY_MODEL_COMPLETE_ROWS_EXCEEDED = "query_model_complete_rows_exceeded", ResourceLimit, "more distinct rows matched than the complete fetch accepts";
    QUERY_MODEL_CONTRACT_MISSING = "query_model_contract_missing", InvalidContract, "untrusted detail";
    QUERY_MODEL_COUNT_OVERFLOW = "query_model_count_overflow", ResourceLimit, "untrusted detail";
    QUERY_MODEL_EXACTLY_ONE = "query_model_exactly_one", Cardinality, "The query did not select exactly one result";
    QUERY_MODEL_FUTURE_UNMAPPED_CODE = "query_model_future_unmapped_code", Integrity, "mapping probe";
    // Several sites use this code with different texts.
    QUERY_MODEL_GRAPH_LIMIT = "query_model_graph_limit", ResourceLimit, "Query model graph limit";
    QUERY_MODEL_HYDRATION_ATTRIBUTES = "query_model_hydration_attributes", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_AUTHORITY = "query_model_hydration_authority", InvalidContract, "validated hydration authority contains duplicate identities";
    QUERY_MODEL_HYDRATION_BINDING = "query_model_hydration_binding", Integrity, "provider hydration references an unknown binding";
    QUERY_MODEL_HYDRATION_CONFLICT = "query_model_hydration_conflict", Integrity, "Query model hydration conflict";
    // Several sites use this code with different texts.
    QUERY_MODEL_HYDRATION_DESCRIPTOR = "query_model_hydration_descriptor", Integrity, "Query model hydration descriptor";
    QUERY_MODEL_HYDRATION_DOCUMENT = "query_model_hydration_document", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_IID = "query_model_hydration_iid", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_KIND = "query_model_hydration_kind", Integrity, "model hydration projection contains a non-thing descriptor";
    QUERY_MODEL_HYDRATION_LIMIT = "query_model_hydration_limit", ResourceLimit, "provider result exceeded the hydrated-thing ceiling";
    QUERY_MODEL_HYDRATION_MISSING = "query_model_hydration_missing", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_ROLE_PLAYER = "query_model_hydration_role_player", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_ROLES = "query_model_hydration_roles", Integrity, "Query model hydration roles";
    QUERY_MODEL_HYDRATION_STATE = "query_model_hydration_state", InvalidContract, "hydration merge lost an existing provider identity";
    QUERY_MODEL_HYDRATION_VALUE_ORDER = "query_model_hydration_value_order", Integrity, "mapping probe";
    QUERY_MODEL_HYDRATION_VALUE_TYPE = "query_model_hydration_value_type", Integrity, "mapping probe";
    QUERY_MODEL_ITEM_LIMIT = "query_model_item_limit", ResourceLimit, "Query model item limit";
    QUERY_MODEL_ORDER_MISSING = "query_model_order_missing", Integrity, "Query model order missing";
    QUERY_MODEL_ORDER_NON_SCALAR = "query_model_order_non_scalar", Integrity, "Query model order non scalar";
    QUERY_MODEL_ORDER_VALUE_TYPE = "query_model_order_value_type", Integrity, "Query model order value type";
    QUERY_MODEL_PAGE_KIND = "query_model_page_kind", ResultDecode, "page re-match returned a row instead of a hydrated document";
    QUERY_MODEL_PAGE_TOTAL_PLAN = "query_model_page_total_plan", InvalidContract, "untrusted detail";
    QUERY_MODEL_PREDICATE_EQUAL_TYPE = "query_model_predicate_equal_type", Integrity, "Query model predicate equal type";
    // Several sites use this code with different texts.
    QUERY_MODEL_PREDICATE_EVIDENCE = "query_model_predicate_evidence", Integrity, "Query model predicate evidence";
    QUERY_MODEL_PREDICATE_ORDER_TYPE = "query_model_predicate_order_type", Integrity, "Query model predicate order type";
    QUERY_MODEL_PREDICATE_STRING_TYPE = "query_model_predicate_string_type", Integrity, "Query model predicate string type";
    QUERY_MODEL_PROVIDER_NOT_EXHAUSTED = "query_model_provider_not_exhausted", ResultDecode, "provider stopped before the bounded typed statement reached its terminal frame";
    QUERY_MODEL_PROVIDER_PLAN_MISMATCH = "query_model_provider_plan_mismatch", InvalidContract, "untrusted detail";
    QUERY_MODEL_PROVIDER_PLAN_MISSING = "query_model_provider_plan_missing", InvalidContract, "untrusted detail";
    QUERY_MODEL_REGEX = "query_model_regex", InvalidContract, "validated compatibility predicate contains an invalid regular expression";
    // Several sites use this code with different texts.
    QUERY_MODEL_ROLE_PLAYER_LIMIT = "query_model_role_player_limit", ResourceLimit, "Query model role player limit";
    QUERY_MODEL_ROOT_KIND = "query_model_root_kind", ResultDecode, "distinct-root scan returned a document instead of a row";
    QUERY_MODEL_ROOT_MALFORMED = "query_model_root_malformed", ResultDecode, "distinct-root row does not match the typed evidence shape";
    QUERY_MODEL_ROWS_COLLECTION = "query_model_rows_collection", InvalidContract, "untrusted detail";
    QUERY_MODEL_SOLUTION_BINDING = "query_model_solution_binding", Integrity, "mapping probe";
    QUERY_MODEL_SOLUTION_DUPLICATE_BINDING = "query_model_solution_duplicate_binding", ResultDecode, "provider solution assigns one binding more than once";
    QUERY_MODEL_SOLUTION_KIND = "query_model_solution_kind", ResultDecode, "selected solution scan returned a document instead of a row";
    QUERY_MODEL_SOLUTION_LIMIT = "query_model_solution_limit", ResourceLimit, "provider solution ceiling was reached before result completeness was proven";
    QUERY_MODEL_SOLUTION_MALFORMED = "query_model_solution_malformed", ResultDecode, "Query model solution malformed";
    QUERY_MODEL_TUPLE_PLAN = "query_model_tuple_plan", InvalidContract, "untrusted detail";
    QUERY_MODEL_UNSTABLE_PROVIDER_ORDER = "query_model_unstable_provider_order", Integrity, "mapping probe";
    QUERY_PLAN_ABSTRACT_EXACT_OWNERSHIP = "query_plan_abstract_exact_ownership", InvalidPlan, "abstract ownership labels require isa, not isa!";
    // Several sites use this code with different texts.
    QUERY_PLAN_ABSTRACT_EXACT_READ = "query_plan_abstract_exact_read", InvalidPlan, "Query plan abstract exact read";
    QUERY_PLAN_ABSTRACT_INSERT = "query_plan_abstract_insert", InvalidPlan, "insert and put require concrete types";
    QUERY_PLAN_ADAPTER_BINDING = "query_plan_adapter_binding", Integrity, "Match bindings are not dense";
    QUERY_PLAN_ADAPTER_FUNCTION = "query_plan_adapter_function", Integrity, "A schema function is absent from the registry authority";
    QUERY_PLAN_ADAPTER_INPUT = "query_plan_adapter_input", Integrity, "Adapter inputs exceed the protocol range";
    QUERY_PLAN_ADAPTER_LITERAL = "query_plan_adapter_literal", Integrity, "A validated literal cannot be canonicalized";
    QUERY_PLAN_ADAPTER_REDUCTION = "query_plan_adapter_reduction", Integrity, "Witness reduction evidence cannot be validated";
    QUERY_PLAN_ADAPTER_ROLE = "query_plan_adapter_role", Integrity, "effective role has no declared schema token";
    QUERY_PLAN_ADAPTER_WITNESS = "query_plan_adapter_witness", Integrity, "A match witness the adapter needs is absent";
    QUERY_PLAN_ANSWER_SHAPE = "query_plan_answer_shape", Integrity, "a plan pipeline answered without a row stream";
    QUERY_PLAN_ATTACH_OPERAND_TYPE = "query_plan_attach_operand_type", InvalidPlan, "optional attachment requires a typed scalar";
    QUERY_PLAN_ATTRIBUTE_SELF_COMPARISON = "query_plan_attribute_self_comparison", InvalidPlan, "TypeDB 3.12-3.14 crash on an attribute variable compared with itself; compare two independent witnesses or drop the tautology";
    // Several sites use this code with different texts.
    QUERY_PLAN_BATCH_ANSWER = "query_plan_batch_answer", ResultDecode, "Query plan batch answer";
    QUERY_PLAN_BATCH_INPUT = "query_plan_batch_input", InvalidPlan, "batch inputs do not match their typed native columns";
    // Several sites use this code with different texts.
    QUERY_PLAN_BINDING_LIMIT = "query_plan_binding_limit", ResourceLimit, "Query plan binding limit";
    QUERY_PLAN_BINDINGS_NOT_DENSE = "query_plan_bindings_not_dense", InvalidPlan, "plan binding IDs must be ordered dense zero-based ordinals";
    // Several sites use this code with different texts.
    QUERY_PLAN_BUILDER_BINDING_LIMIT = "query_plan_builder_binding_limit", ResourceLimit, "Query plan builder binding limit";
    QUERY_PLAN_BUILDER_DUPLICATE_NAME = "query_plan_builder_duplicate_name", InvalidPlan, "Query plan builder duplicate name";
    QUERY_PLAN_BUILDER_FETCH_ONCE = "query_plan_builder_fetch_once", InvalidPlan, "Query plan builder fetch once";
    QUERY_PLAN_BUILDER_NOT_CREATED = "query_plan_builder_not_created", InvalidPlan, "fields and players attach only to an inserted or put thing";
    QUERY_PLAN_BUILDER_SCOPE = "query_plan_builder_scope", InvalidPlan, "A nested pattern scope is not opened and closed in order";
    QUERY_PLAN_BUILDER_TERMINAL_CONFLICT = "query_plan_builder_terminal_conflict", InvalidPlan, "Query plan builder terminal conflict";
    QUERY_PLAN_BUILDER_UNTYPED_RELATION = "query_plan_builder_untyped_relation", InvalidPlan, "links requires a matched relation binding";
    QUERY_PLAN_BUILDER_WRITE_OPERATION = "query_plan_builder_write_operation", InvalidPlan, "Query plan builder write operation";
    QUERY_PLAN_CAPABILITY_CLAIM_MISMATCH = "query_plan_capability_claim_mismatch", InvalidPlan, "staged capabilities must be syntax-derived";
    QUERY_PLAN_COMPARE_REGEX_LITERAL = "query_plan_compare_regex_literal", InvalidPlan, "like requires a literal or bound string input";
    QUERY_PLAN_COMPARE_STRING_TYPE = "query_plan_compare_string_type", InvalidPlan, "string comparisons require string operands";
    QUERY_PLAN_COMPATIBILITY_VALUE_CHUNKS = "query_plan_compatibility_value_chunks", InvalidPlan, "compatibility value chunks are not in canonical UTF-8 boundaries";
    QUERY_PLAN_COMPATIBILITY_VALUE_LEXICAL = "query_plan_compatibility_value_lexical", InvalidPlan, "compatibility value is invalid or has an ordinary canonical representation";
    QUERY_PLAN_COMPATIBILITY_VALUE_LIMIT = "query_plan_compatibility_value_limit", ResourceLimit, "compatibility value bytes overflow the bounded artifact domain";
    QUERY_PLAN_DELETE_OWNERSHIP_VALUE_TYPE = "query_plan_delete_ownership_value_type", InvalidPlan, "selective ownership deletion requires a bound attribute of the field type or a subtype";
    QUERY_PLAN_DELETE_UNTYPED_THING = "query_plan_delete_untyped_thing", InvalidPlan, "thing deletion requires a typed thing binding";
    QUERY_PLAN_DISJUNCTION_TERM_LIMIT = "query_plan_disjunction_term_limit", ResourceLimit, "disjunction branches are empty or exceed the boolean-term ceiling";
    QUERY_PLAN_DUPLICATE_LOCAL_FUNCTION = "query_plan_duplicate_local_function", InvalidPlan, "plan-local function names must be unique";
    // Several sites use this code with different texts.
    QUERY_PLAN_DUPLICATE_OUTPUT_COLUMN = "query_plan_duplicate_output_column", InvalidPlan, "Query plan duplicate output column";
    QUERY_PLAN_DUPLICATE_OWNERSHIP_DELETE = "query_plan_duplicate_ownership_delete", InvalidPlan, "an ownership value cannot be deleted twice";
    QUERY_PLAN_DUPLICATE_SORT_BINDING = "query_plan_duplicate_sort_binding", InvalidPlan, "sort references one binding twice";
    // Several sites use this code with different texts.
    QUERY_PLAN_DUPLICATE_VARIABLE = "query_plan_duplicate_variable", InvalidPlan, "Query plan duplicate variable";
    QUERY_PLAN_DURATION_RANGE = "query_plan_duration_range", InvalidPlan, "durations are not totally ordered; compare a derived numeric value or use equality";
    // Several sites use this code with different texts.
    QUERY_PLAN_EMPTY_PIPELINE = "query_plan_empty_pipeline", InvalidPlan, "Query plan empty pipeline";
    QUERY_PLAN_EMPTY_STAGE_SET = "query_plan_empty_stage_set", InvalidPlan, "A plan stage names no bindings";
    QUERY_PLAN_EXPRESSION_ARITY = "query_plan_expression_arity", InvalidPlan, "builtin has the wrong argument count";
    QUERY_PLAN_EXPRESSION_BINDING = "query_plan_expression_binding", InvalidPlan, "an expression needs a scalar bound in its scope. For arithmetic local to an or or not branch, compute it in a separate read";
    QUERY_PLAN_EXPRESSION_LIMIT = "query_plan_expression_limit", ResourceLimit, "expression exceeds the structural ceiling";
    QUERY_PLAN_EXPRESSION_OPTIONAL_INPUT = "query_plan_expression_optional_input", InvalidPlan, "expression requires a present input";
    QUERY_PLAN_EXPRESSION_TYPE = "query_plan_expression_type", InvalidPlan, "Query plan expression type";
    QUERY_PLAN_FETCH_DELETE_OPERATION = "query_plan_fetch_delete_operation", InvalidPlan, "a deletion snapshot requires write returning rows";
    QUERY_PLAN_FETCH_DELETE_PREFIX = "query_plan_fetch_delete_prefix", InvalidPlan, "a deletion snapshot requires a read-only prefix";
    QUERY_PLAN_FETCH_DELETE_TARGET = "query_plan_fetch_delete_target", InvalidPlan, "a deletion snapshot captures exactly the thing being deleted";
    QUERY_PLAN_FETCH_DUPLICATE_ROLE = "query_plan_fetch_duplicate_role", InvalidPlan, "a thing fetch lists each role once";
    QUERY_PLAN_FETCH_NOT_LAST = "query_plan_fetch_not_last", InvalidPlan, "a thing fetch is terminal or immediately precedes a terminal delete";
    QUERY_PLAN_FETCH_ORDERED_ROLE = "query_plan_fetch_ordered_role", InvalidPlan, "collected role documents require unordered roles";
    QUERY_PLAN_FETCH_OUTPUT = "query_plan_fetch_output", InvalidPlan, "a thing fetch answers rows with an empty declared output";
    QUERY_PLAN_FETCH_SCALAR_BINDING = "query_plan_fetch_scalar_binding", InvalidPlan, "scalar fetch fields require a present scalar or bound entity/relation IID";
    QUERY_PLAN_FETCH_SCALAR_KEY = "query_plan_fetch_scalar_key", InvalidPlan, "scalar fetch keys must be unique and distinct from hydration keys";
    QUERY_PLAN_FETCH_UNTYPED_THING = "query_plan_fetch_untyped_thing", InvalidPlan, "a thing fetch requires a present entity or relation binding";
    QUERY_PLAN_FORMAT_UNSUPPORTED = "query_plan_format_unsupported", InvalidPlan, "staged decoding requires the exact staged discriminator";
    QUERY_PLAN_FUNCTION_ARGUMENT_LIMIT = "query_plan_function_argument_limit", ResourceLimit, "function call arguments exceed the term ceiling";
    QUERY_PLAN_FUNCTION_IN_NEGATION = "query_plan_function_in_negation", InvalidPlan, "function calls are admitted only in the root conjunction";
    QUERY_PLAN_GIVEN_ROWS_MISSING = "query_plan_given_rows_missing", InvalidPlan, "a plan with input columns executes only with bound given rows";
    QUERY_PLAN_GIVEN_TRANSPORT_UNSUPPORTED = "query_plan_given_transport_unsupported", InvalidPlan, "this plan requires the native given transport capability";
    QUERY_PLAN_HYDRATION_CONFLICT = "query_plan_hydration_conflict", ResultDecode, "Query plan hydration conflict";
    // Several sites use this code with different texts.
    QUERY_PLAN_HYDRATION_DECLARED = "query_plan_hydration_declared", ResultDecode, "Query plan hydration declared";
    QUERY_PLAN_HYDRATION_DOCUMENT = "query_plan_hydration_document", ResultDecode, "model hydration failed";
    // Several sites use this code with different texts.
    QUERY_PLAN_HYDRATION_FETCH = "query_plan_hydration_fetch", ResultDecode, "Query plan hydration fetch";
    QUERY_PLAN_HYDRATION_IID = "query_plan_hydration_iid", Integrity, "mapping probe";
    QUERY_PLAN_HYDRATION_ORDERED_ROLE = "query_plan_hydration_ordered_role", ResultDecode, "populated ordered roles require provider fetch ordinals";
    QUERY_PLAN_HYDRATION_ROLES = "query_plan_hydration_roles", Integrity, "mapping probe";
    QUERY_PLAN_HYDRATION_SCHEMA = "query_plan_hydration_schema", ResultDecode, "fetch plan and model registry have different schema authority";
    QUERY_PLAN_HYDRATION_TYPE = "query_plan_hydration_type", Integrity, "mapping probe";
    QUERY_PLAN_IID_OPERAND_TYPE = "query_plan_iid_operand_type", InvalidPlan, "IID comparisons require a present string operand";
    // Several sites use this code with different texts.
    QUERY_PLAN_IID_UNTYPED_THING = "query_plan_iid_untyped_thing", InvalidPlan, "Query plan iid untyped thing";
    QUERY_PLAN_INPUT_AFTER_REDUCE = "query_plan_input_after_reduce", InvalidPlan, "a stage after a reduce reads a plan input, which the reduce dropped";
    QUERY_PLAN_INPUT_LIMIT = "query_plan_input_limit", ResourceLimit, "Query plan input limit";
    QUERY_PLAN_INPUTS_NOT_DENSE = "query_plan_inputs_not_dense", InvalidPlan, "input column IDs must be ordered dense zero-based ordinals";
    QUERY_PLAN_INSERT_ATTRIBUTE_TYPE = "query_plan_insert_attribute_type", InvalidPlan, "insert and put require an entity or relation type";
    // Several sites use this code with different texts.
    QUERY_PLAN_INSERT_RELATION_PLAYERS = "query_plan_insert_relation_players", InvalidPlan, "Query plan insert relation players";
    // Several sites use this code with different texts.
    QUERY_PLAN_INVALID_IID = "query_plan_invalid_iid", InvalidPlan, "Query plan invalid iid";
    QUERY_PLAN_INVALID_LIMITS = "query_plan_invalid_limits", ResourceLimit, "plan limits are outside the supported protocol range";
    // Several sites use this code with different texts.
    QUERY_PLAN_KEY_UPDATE = "query_plan_key_update", InvalidPlan, "Query plan key update";
    QUERY_PLAN_LET_BINDING_NOT_FRESH = "query_plan_let_binding_not_fresh", InvalidPlan, "let requires a fresh value binding";
    QUERY_PLAN_LITERAL_CONTROL_CHARACTER = "query_plan_literal_control_character", InvalidPlan, "a plan literal cannot carry a control character";
    QUERY_PLAN_LITERAL_PARAMETER = "query_plan_literal_parameter", InvalidPlan, "IID parameter must identify a distinct IID pattern";
    QUERY_PLAN_LOCAL_FUNCTION_BODY_UNSUPPORTED = "query_plan_local_function_body_unsupported", InvalidPlan, "local bodies admit only isa, has, links, and value patterns";
    QUERY_PLAN_LOCAL_FUNCTION_LIMIT = "query_plan_local_function_limit", ResourceLimit, "plan-local function count exceeds the structural ceiling";
    QUERY_PLAN_LOCAL_FUNCTION_PARAMETERS = "query_plan_local_function_parameters", InvalidPlan, "parameters must be a non-empty prefix of the local bindings";
    QUERY_PLAN_LOCAL_FUNCTION_RETURN_PARTIAL = "query_plan_local_function_return_partial", InvalidPlan, "local returns admit only reducers total on empty streams";
    QUERY_PLAN_LOCAL_FUNCTION_RETURN_TYPE = "query_plan_local_function_return_type", InvalidPlan, "declared return type does not fit the reducer";
    // Several sites use this code with different texts.
    QUERY_PLAN_LOWERED_TYPEQL_BYTE_LIMIT = "query_plan_lowered_typeql_byte_limit", ResourceLimit, "Query plan lowered typeql byte limit";
    QUERY_PLAN_MANAGED_SEMANTIC_MISMATCH = "query_plan_managed_semantic_mismatch", InvalidPlan, "The plan was built under another schema authority";
    // Several sites use this code with different texts.
    QUERY_PLAN_MATCH_NOT_FIRST = "query_plan_match_not_first", InvalidPlan, "Query plan match not first";
    QUERY_PLAN_MATCHED_PROJECTION = "query_plan_matched_projection", InvalidPlan, "matched writes have no projected output";
    QUERY_PLAN_NAME_LIMIT = "query_plan_name_limit", ResourceLimit, "A plan output name exceeds its byte limit";
    QUERY_PLAN_NEGATED_GIVEN_IID_UNSUPPORTED = "query_plan_negated_given_iid_unsupported", InvalidPlan, "This provider cannot safely execute nonliteral IID predicates under negation";
    QUERY_PLAN_NEGATION_TERM_LIMIT = "query_plan_negation_term_limit", ResourceLimit, "negation is empty or exceeds the boolean-term ceiling";
    QUERY_PLAN_OPERATION_WRITE_MISMATCH = "query_plan_operation_write_mismatch", InvalidPlan, "read operations require read stages; write requires a write stage";
    QUERY_PLAN_ORDERED_COLLECTION_UNSUPPORTED = "query_plan_ordered_collection_unsupported", UnsupportedCapability, "Supported TypeDB providers do not implement ordered list DML";
    QUERY_PLAN_OUTPUT_LIMIT = "query_plan_output_limit", ResourceLimit, "output column count is empty or exceeds the structural ceiling";
    // Several sites use this code with different texts.
    QUERY_PLAN_OUTPUT_NOT_VISIBLE = "query_plan_output_not_visible", InvalidPlan, "Query plan output not visible";
    QUERY_PLAN_OWNERSHIP_DOMAIN_EMPTY = "query_plan_ownership_domain_empty", InvalidPlan, "ownership mode and schema leave no compatible owner and attribute types";
    // Several sites use this code with different texts.
    QUERY_PLAN_PATTERN_DEPTH_LIMIT = "query_plan_pattern_depth_limit", ResourceLimit, "Query plan pattern depth limit";
    QUERY_PLAN_PATTERN_LIMIT = "query_plan_pattern_limit", ResourceLimit, "plan root conjunction is empty or exceeds the term ceiling";
    // Several sites use this code with different texts.
    QUERY_PLAN_PATTERN_NODE_LIMIT = "query_plan_pattern_node_limit", ResourceLimit, "Query plan pattern node limit";
    QUERY_PLAN_REACHABLE_BOUNDS = "query_plan_reachable_bounds", InvalidPlan, "reachability minimum depth must not exceed its maximum depth";
    QUERY_PLAN_REACHABLE_DEPTH = "query_plan_reachable_depth", ResourceLimit, "reachability requires a finite hop bound within the depth ceiling";
    // Several sites use this code with different texts.
    QUERY_PLAN_REACHABLE_EXPANSION_LIMIT = "query_plan_reachable_expansion_limit", ResourceLimit, "Query plan reachable expansion limit";
    QUERY_PLAN_REACHABLE_NOT_ROOT = "query_plan_reachable_not_root", InvalidPlan, "bounded reachability is admitted only in the root conjunction";
    // Several sites use this code with different texts.
    QUERY_PLAN_READ_ONLY = "query_plan_read_only", InvalidPlan, "Query plan read only";
    QUERY_PLAN_REDUCE_ASSIGNED_BOUND = "query_plan_reduce_assigned_bound", InvalidPlan, "a binding is declared as another category or type than it has: a name keeps its category for the whole plan (an entity or relation, an attribute, or a value), and a declaration without stated types takes its category from its position; a reduce assigns a visible binding; or a dropped attribute comes back stating other types";
    QUERY_PLAN_REDUCE_DROPPED_BINDING = "query_plan_reduce_dropped_binding", InvalidPlan, "match cannot reuse a binding dropped by reduce";
    QUERY_PLAN_REDUCE_INPUT_TYPE = "query_plan_reduce_input_type", InvalidPlan, "the reducer does not take the input's value type: sum, mean, median and std take integer, double or decimal; min and max take those, string, date, datetime and datetime-tz";
    QUERY_PLAN_REDUCE_MISSING_INPUT = "query_plan_reduce_missing_input", InvalidPlan, "this reducer consumes an input binding";
    QUERY_PLAN_REDUCE_REQUIRES_GROUPS = "query_plan_reduce_requires_groups", InvalidPlan, "reducers undefined on empty streams require group bindings";
    QUERY_PLAN_REDUCE_TERM_LIMIT = "query_plan_reduce_term_limit", ResourceLimit, "reduce has no assignments or exceeds the term ceiling";
    QUERY_PLAN_REQUIRE_OPTIONAL_RESERVED = "query_plan_require_optional_reserved", InvalidPlan, "requiring an optional binding is reserved in this vocabulary";
    QUERY_PLAN_REQUIRED_FIELD_DELETE = "query_plan_required_field_delete", InvalidPlan, "required ownerships must be replaced in the same plan";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_COUNT = "query_plan_result_count", Integrity, "Query plan result count";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_DOCUMENTS = "query_plan_result_documents", ResultDecode, "Query plan result documents";
    QUERY_PLAN_RESULT_EXISTS = "query_plan_result_exists", Integrity, "existence plan returned the wrong answer kind";
    QUERY_PLAN_RESULT_OPERATION = "query_plan_result_operation", Integrity, "hydrated rows answer a different match operation";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_REDUCTION = "query_plan_result_reduction", Integrity, "Query plan result reduction";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_ROWS = "query_plan_result_rows", Integrity, "Query plan result rows";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_STACK = "query_plan_result_stack", ResultDecode, "Query plan result stack";
    QUERY_PLAN_RESULT_STATE = "query_plan_result_state", Integrity, "pure plan result validation returned a provider failure";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_TYPE = "query_plan_result_type", Integrity, "Query plan result type";
    // Several sites use this code with different texts.
    QUERY_PLAN_RESULT_WINDOW = "query_plan_result_window", Integrity, "Query plan result window";
    QUERY_PLAN_ROLE_PLAYER_LIMIT = "query_plan_role_player_limit", ResourceLimit, "links pattern has no players or exceeds the term ceiling";
    QUERY_PLAN_ROWS_DOCUMENT_OUTPUT = "query_plan_rows_document_output", InvalidPlan, "row operations require row output; use a native fetch stage for documents";
    QUERY_PLAN_SORT_TERM_LIMIT = "query_plan_sort_term_limit", ResourceLimit, "sort has no terms or exceeds the term ceiling";
    QUERY_PLAN_SORT_UNORDERED_VALUE = "query_plan_sort_unordered_value", InvalidPlan, "sort requires an ordered value type; durations have no total order";
    QUERY_PLAN_STAGE_LIMIT = "query_plan_stage_limit", ResourceLimit, "plan stages exceed the structural ceiling";
    QUERY_PLAN_STAGE_SET_NOT_CANONICAL = "query_plan_stage_set_not_canonical", InvalidPlan, "stage binding sets must be strictly ascending";
    // Several sites use this code with different texts.
    QUERY_PLAN_STAGE_UNKNOWN_BINDING = "query_plan_stage_unknown_binding", InvalidPlan, "Query plan stage unknown binding";
    // Several sites use this code with different texts.
    QUERY_PLAN_STAGE_UNSUPPORTED = "query_plan_stage_unsupported", UnsupportedCapability, "Query plan stage unsupported";
    QUERY_PLAN_STEP_COLLECT_SCOPE = "query_plan_step_collect_scope", InvalidPlan, "a collected thing is read only by its own column and joins only things its row keeps";
    QUERY_PLAN_STEP_COLLECT_WRITE = "query_plan_step_collect_write", InvalidPlan, "a collected column is read only by a plan that does not write";
    QUERY_PLAN_STEP_EMPTY_SET = "query_plan_step_empty_set", InvalidPlan, "a condition that matches nothing, such as an empty set of IIDs, is answered without TypeDB only in a statement's leading match and not by a reduce without groups: TypeQL has no empty or";
    QUERY_PLAN_STEP_GET_NON_KEY = "query_plan_step_get_non_key", InvalidPlan, "get requires a key attribute of the matched type";
    QUERY_PLAN_STEP_HANDLES_UNSETTLED = "query_plan_step_handles_unsettled", Internal, "the handles' bindings did not settle within the recording bound";
    QUERY_PLAN_STEP_NARROWED_EARLY = "query_plan_step_narrowed_early", InvalidPlan, "first and one narrow only the last step of a plan; use limit to narrow before another step";
    QUERY_PLAN_STEP_NOT_CREATED = "query_plan_step_not_created", InvalidPlan, "a step uses a thing before the step that inserts or puts it";
    QUERY_PLAN_STEP_OPTIONAL_CREATED = "query_plan_step_optional_created", InvalidPlan, "an optional column's thing is matched; select a created thing as a model";
    QUERY_PLAN_STEP_REFINEMENT_SCOPE = "query_plan_step_refinement_scope", InvalidPlan, "a refinement of a thing matched in an enclosing not or any must be read in that scope";
    QUERY_PLAN_STEP_RESULT_EARLY = "query_plan_step_result_early", InvalidPlan, "an exists decides the result only as the last step of a plan";
    QUERY_PLAN_STEP_ROWS_ALONE = "query_plan_step_rows_alone", InvalidPlan, "insert_many and put_many are a statement of their own";
    QUERY_PLAN_STEP_ROWS_LITERAL = "query_plan_step_rows_literal", InvalidPlan, "insert_many and put_many rows hold literal fields only";
    QUERY_PLAN_STEP_THING_VALUE = "query_plan_step_thing_value", InvalidPlan, "a thing is a value only as a reduce's group or a schema function's argument";
    QUERY_PLAN_STEP_TIE_BREAK_WITHOUT_SORT = "query_plan_step_tie_break_without_sort", InvalidPlan, "a tie-break orders the sort right before it; write it right after sort";
    QUERY_PLAN_STEP_VALUE_UNBOUND = "query_plan_step_value_unbound", InvalidPlan, "a sorted, selected, grouped, reduced or computed value must read a thing";
    // Several sites use this code with different texts.
    QUERY_PLAN_TRY_BINDING_SHARED = "query_plan_try_binding_shared", InvalidPlan, "Query plan try binding shared";
    QUERY_PLAN_TRY_BODY_UNSUPPORTED = "query_plan_try_body_unsupported", InvalidPlan, "the first optional vocabulary admits only isa, has, links, and value patterns";
    QUERY_PLAN_TRY_NOT_ROOT = "query_plan_try_not_root", InvalidPlan, "optional blocks are admitted only in the root conjunction";
    QUERY_PLAN_TRY_TERM_LIMIT = "query_plan_try_term_limit", ResourceLimit, "optional block is empty or exceeds the boolean-term ceiling";
    QUERY_PLAN_TYPE_MATCH_MODE = "query_plan_type_match_mode", InvalidPlan, "type-match mode must be explicit: isa or isa!";
    QUERY_PLAN_UNDECLARED_OWNS = "query_plan_undeclared_owns", InvalidPlan, "ownership is not declared for this type";
    QUERY_PLAN_UNDECLARED_PLAYS = "query_plan_undeclared_plays", InvalidPlan, "player type does not declare the written role";
    // Several sites use this code with different texts.
    QUERY_PLAN_UNDECLARED_RELATES = "query_plan_undeclared_relates", InvalidPlan, "Query plan undeclared relates";
    QUERY_PLAN_UNKNOWN_BINDING = "query_plan_unknown_binding", InvalidPlan, "pattern references an undeclared binding";
    QUERY_PLAN_UNKNOWN_FUNCTION = "query_plan_unknown_function", InvalidPlan, "expression references an undeclared function";
    QUERY_PLAN_UNKNOWN_INPUT = "query_plan_unknown_input", InvalidPlan, "write references an undeclared input";
    QUERY_PLAN_UNKNOWN_INPUT_COLUMN = "query_plan_unknown_input_column", InvalidPlan, "pattern references an undeclared input column";
    QUERY_PLAN_UNKNOWN_TYPE = "query_plan_unknown_type", InvalidPlan, "plan references an undeclared schema type";
    QUERY_PLAN_UPDATE_CARDINALITY = "query_plan_update_cardinality", InvalidPlan, "update requires a single-valued ownership; clear and attach collection values instead";
    QUERY_PLAN_VALUE_TYPE_MISMATCH = "query_plan_value_type_mismatch", InvalidPlan, "comparison operands belong to incompatible scalar domains";
    QUERY_PLAN_WIRE_MISMATCH = "query_plan_wire_mismatch", InvalidPlan, "staged reconstruction changes canonical bytes";
    QUERY_PLAN_WRITE_BINDING_NOT_FRESH = "query_plan_write_binding_not_fresh", InvalidPlan, "insert and put assign fresh declared bindings";
    QUERY_PLAN_WRITE_EMPTY = "query_plan_write_empty", InvalidPlan, "a write stage requires at least one term";
    QUERY_PLAN_WRITE_OPTIONAL_OPERAND = "query_plan_write_optional_operand", InvalidPlan, "write operands require present values";
    QUERY_PLAN_WRITE_TERM_LIMIT = "query_plan_write_term_limit", ResourceLimit, "write terms exceed the structural ceiling";
    QUERY_PLAN_WRITE_UNBOUND_TARGET = "query_plan_write_unbound_target", InvalidPlan, "write references an unbound or deleted binding";
    // Several sites use this code with different texts.
    QUERY_PLAN_WRITE_UNTYPED_TARGET = "query_plan_write_untyped_target", InvalidPlan, "Query plan write untyped target";
    // Several sites use this code with different texts.
    QUERY_PLAN_WRITE_VALUE_TYPE = "query_plan_write_value_type", InvalidPlan, "Query plan write value type";
    QUERY_PLAN_WRONG_OWNS_OWNER = "query_plan_wrong_owns_owner", InvalidPlan, "ownership does not belong to the bound owner type";
    QUERY_PLAN_WRONG_ROLE_OWNER = "query_plan_wrong_role_owner", InvalidPlan, "role does not belong to the relation type";
    // Several sites use this code with different texts.
    QUERY_PREPARED_CONTROL_INVALID = "query_prepared_control_invalid", Integrity, "Query prepared control invalid";
    QUERY_PREPARED_CONTROL_UNAVAILABLE = "query_prepared_control_unavailable", Integrity, "the executor could not read managed control authority";
    QUERY_PREPARED_MANAGED_SCOPE_MISMATCH = "query_prepared_managed_scope_mismatch", Integrity, "the executor database is bound to a different managed scope";
    QUERY_PREPARED_MIGRATION_IN_PROGRESS = "query_prepared_migration_in_progress", Integrity, "the executor database has an active or invalid migration fence";
    QUERY_PREPARED_SCHEMA_REJECTED = "query_prepared_schema_rejected", InvalidContract, "the declared schema does not resolve under this profile";
    QUERY_REACHABLE_SCOPE = "query_reachable_scope", Integrity, "a validated reachable pattern appears outside the root query scope";
    QUERY_REACHABLE_SOURCE_DOMAIN = "query_reachable_source_domain", Integrity, "a validated reachable source has no schema-derived domain";
    QUERY_REMOTE_ADMISSION_WINDOW = "query_remote_admission_window", InvalidContract, "request admission window exceeds the supported range";
    QUERY_REMOTE_ADVERTISEMENT_MISMATCH = "query_remote_advertisement_mismatch", InvalidContract, "the staged advertisement's executor or reply key differs from the connection's";
    // Several sites use this code with different texts.
    QUERY_REMOTE_ANSWER_CONCEPT = "query_remote_answer_concept", Integrity, "Query remote answer concept";
    // Several sites use this code with different texts.
    QUERY_REMOTE_ANSWER_COUNT = "query_remote_answer_count", InvalidContract, "Query remote answer count";
    QUERY_REMOTE_ANSWER_DIMENSIONS = "query_remote_answer_dimensions", ResourceLimit, "aggregate staged evidence exceeds its semantic answer budget";
    QUERY_REMOTE_ANSWER_INVALID = "query_remote_answer_invalid", InvalidContract, "a staged reply row value cannot be represented";
    // Several sites use this code with different texts.
    QUERY_REMOTE_ANSWER_KIND = "query_remote_answer_kind", ResultDecode, "Query remote answer kind";
    QUERY_REMOTE_ANSWER_LIMITS = "query_remote_answer_limits", InvalidContract, "advertised answer limits are invalid";
    QUERY_REMOTE_ANSWER_ROWS = "query_remote_answer_rows", InvalidContract, "an answer row range applies to a plan answering rows or documents, with min at most max";
    QUERY_REMOTE_AUTHORITY_MISMATCH = "query_remote_authority_mismatch", Integrity, "the published schema authority is not the executor's authority";
    QUERY_REMOTE_AUTHORITY_UNPUBLISHED = "query_remote_authority_unpublished", Integrity, "the executor does not publish its schema authority";
    QUERY_REMOTE_BINDING_MISMATCH = "query_remote_binding_mismatch", Integrity, "staged reply does not bind the expected request";
    QUERY_REMOTE_CAPABILITIES_LIMITS_INVALID = "query_remote_capabilities_limits_invalid", InvalidContract, "remote capability limits are unknown, redundant, or unsupported";
    QUERY_REMOTE_CAPABILITIES_WIRE_MISMATCH = "query_remote_capabilities_wire_mismatch", Integrity, "remote capability bytes normalize after trusted reconstruction";
    QUERY_REMOTE_CLOCK = "query_remote_clock", Integrity, "remote request clock is unavailable";
    QUERY_REMOTE_DEADLINE_LIMIT = "query_remote_deadline_limit", ResourceLimit, "remote deadline exceeds the maximum supported duration";
    QUERY_REMOTE_DIAGNOSTIC = "query_remote_diagnostic", InvalidContract, "staged reply has an invalid SDK diagnostic projection";
    QUERY_REMOTE_DIAGNOSTIC_CATEGORY_INVALID = "query_remote_diagnostic_category_invalid", InvalidContract, "V2 diagnostic category is not its code's table category";
    QUERY_REMOTE_DIAGNOSTIC_DETAIL_KEY_INVALID = "query_remote_diagnostic_detail_key_invalid", InvalidContract, "V2 diagnostic detail keys must be canonical snake-case identifiers";
    QUERY_REMOTE_DIAGNOSTIC_LIMIT = "query_remote_diagnostic_limit", ResourceLimit, "SDK diagnostic exceeds its byte ceiling";
    // Several sites use this code with different texts.
    QUERY_REMOTE_DIAGNOSTIC_LONG_INVALID = "query_remote_diagnostic_long_invalid", InvalidContract, "Query remote diagnostic long invalid";
    // Several sites use this code with different texts.
    QUERY_REMOTE_DIAGNOSTIC_TOO_LARGE = "query_remote_diagnostic_too_large", ResourceLimit, "Query remote diagnostic too large";
    QUERY_REMOTE_DOCUMENT_ATTRIBUTE = "query_remote_document_attribute", InvalidContract, "fetch document contradicts its validated schema shape";
    QUERY_REMOTE_DOCUMENT_KEY = "query_remote_document_key", ResultDecode, "Query remote document key";
    QUERY_REMOTE_DOCUMENT_ROLE = "query_remote_document_role", ResultDecode, "fetch document contradicts its validated schema shape";
    QUERY_REMOTE_DOCUMENT_TYPE = "query_remote_document_type", ResultDecode, "fetch document contradicts its validated schema shape";
    // Several sites use this code with different texts.
    QUERY_REMOTE_DOCUMENT_VALUE = "query_remote_document_value", Integrity, "Query remote document value";
    QUERY_REMOTE_ENVELOPE_OVERSIZED = "query_remote_envelope_oversized", ResourceLimit, "remote request envelope exceeds the transport byte ceiling";
    QUERY_REMOTE_EVIDENCE_MISMATCH = "query_remote_evidence_mismatch", Integrity, "Remote query evidence does not match the request";
    QUERY_REMOTE_EXECUTION_TIMELINE = "query_remote_execution_timeline", InvalidContract, "Execution timeline has invalid phase records";
    QUERY_REMOTE_EXECUTION_TIMELINE_LIMIT = "query_remote_execution_timeline_limit", ResourceLimit, "Execution timeline exceeds the request statement bound";
    QUERY_REMOTE_EXECUTOR_INVALID = "query_remote_executor_invalid", InvalidContract, "executor identity and epoch are 16-128 safe ASCII bytes";
    QUERY_REMOTE_EXPIRED = "query_remote_expired", InvalidContract, "staged request is expired or prepared beyond the clock-skew allowance";
    QUERY_REMOTE_FAILURE_BINDING = "query_remote_failure_binding", InvalidContract, "invalid pre-request failure format or binding";
    QUERY_REMOTE_FAILURE_UNEXPECTED_BINDING = "query_remote_failure_unexpected_binding", InvalidContract, "a pre-request failure must not carry a request fingerprint";
    QUERY_REMOTE_FAILURE_WIRE_MISMATCH = "query_remote_failure_wire_mismatch", Integrity, "staged failure bytes normalize after trusted reconstruction";
    // Several sites use this code with different texts.
    QUERY_REMOTE_FORMAT = "query_remote_format", InvalidContract, "Query remote format";
    // Several sites use this code with different texts.
    QUERY_REMOTE_FORMAT_UNSUPPORTED = "query_remote_format_unsupported", InvalidContract, "Query remote format unsupported";
    QUERY_REMOTE_GIVEN_MISMATCH = "query_remote_given_mismatch", InvalidContract, "bound plan rows differ from staged invocation rows";
    QUERY_REMOTE_INTERNAL_FAILURE = "query_remote_internal_failure", Integrity, "executor could not encode the original staged remote failure";
    // Several sites use this code with different texts.
    QUERY_REMOTE_KIND = "query_remote_kind", InvalidInput, "Query remote kind";
    QUERY_REMOTE_LIMIT_INVALID = "query_remote_limit_invalid", InvalidContract, "remote limits are unsigned 64-bit integers";
    QUERY_REMOTE_LIMITS = "query_remote_limits", ResourceLimit, "staged budgets exceed the supported range";
    // Several sites use this code with different texts.
    QUERY_REMOTE_MODEL_CLAIM_STATE = "query_remote_model_claim_state", Integrity, "Query remote model claim state";
    // Several sites use this code with different texts.
    QUERY_REMOTE_NONCANONICAL = "query_remote_noncanonical", InvalidContract, "Query remote noncanonical";
    QUERY_REMOTE_NONCE = "query_remote_nonce", InvalidContract, "staged nonce is outside its canonical grammar";
    QUERY_REMOTE_PARTIAL_ANSWERS = "query_remote_partial_answers", InvalidContract, "failed transactions do not expose partial answers";
    QUERY_REMOTE_PLAN_BYTES = "query_remote_plan_bytes", InvalidContract, "embedded plan bytes are not canonical lowercase hexadecimal";
    QUERY_REMOTE_PLAN_LIMIT = "query_remote_plan_limit", ResourceLimit, "staged plan count exceeds its budget";
    QUERY_REMOTE_POLICY_REJECTED = "query_remote_policy_rejected", Integrity, "the executor policy rejected the request";
    QUERY_REMOTE_PROVIDER_FAILED = "query_remote_provider_failed", Provider, "Query remote provider failed";
    // Several sites use this code with different texts.
    QUERY_REMOTE_PROVIDER_UNAVAILABLE = "query_remote_provider_unavailable", Integrity, "Query remote provider unavailable";
    // Several sites use this code with different texts.
    QUERY_REMOTE_QUERY_LIMITS = "query_remote_query_limits", InvalidContract, "Query remote query limits";
    QUERY_REMOTE_REGISTRY_SNAPSHOT_FAILED = "query_remote_registry_snapshot_failed", Integrity, "descriptor registry cannot be fenced for model execution";
    QUERY_REMOTE_REPLAY = "query_remote_replay", Integrity, "the request nonce was already consumed";
    QUERY_REMOTE_REPLAY_CAPACITY = "query_remote_replay_capacity", ResourceLimit, "the replay registry cannot admit another request";
    QUERY_REMOTE_REPLAY_UNAVAILABLE = "query_remote_replay_unavailable", Integrity, "the replay registry could not prove nonce uniqueness";
    QUERY_REMOTE_REPLY_MALFORMED = "query_remote_reply_malformed", InvalidContract, "remote reply is not a signed JSON envelope";
    QUERY_REMOTE_REPLY_REPLAYED = "query_remote_reply_replayed", Integrity, "pending model query already consumed a reply";
    // Several sites use this code with different texts.
    QUERY_REMOTE_REPLY_SHAPE = "query_remote_reply_shape", InvalidContract, "Query remote reply shape";
    QUERY_REMOTE_SEMANTIC_PROFILE_MISMATCH = "query_remote_semantic_profile_mismatch", Integrity, "the executor TypeDB semantic profile differs from its declared authority";
    QUERY_REMOTE_SERVER_IDENTITY_UNAVAILABLE = "query_remote_server_identity_unavailable", Integrity, "the executor cannot prove the exact TypeDB semantic profile";
    QUERY_REMOTE_SERVER_PROFILE_UNSUPPORTED = "query_remote_server_profile_unsupported", Integrity, "the executor TypeDB version has no supported semantic profile";
    QUERY_REMOTE_SIGNATURE_INVALID = "query_remote_signature_invalid", Integrity, "remote reply signature or trusted executor binding is invalid";
    QUERY_REMOTE_SIGNER_MISMATCH = "query_remote_signer_mismatch", Integrity, "shared executor advertisement does not bind the supplied reply signer";
    QUERY_REMOTE_TIME = "query_remote_time", InvalidContract, "staged request lifetime is invalid";
    QUERY_REMOTE_TRANSACTION_CLOSE_FAILED = "query_remote_transaction_close_failed", Integrity, "the executor could not close its startup authority transaction";
    QUERY_REMOTE_UNEXPECTED_ROWS = "query_remote_unexpected_rows", InvalidContract, "a plan without columns has no invocation rows";
    // Several sites use this code with different texts.
    QUERY_RESOURCE_CLOSED = "query_resource_closed", InvalidInput, "Query resource closed";
    // Several sites use this code with different texts.
    QUERY_STAGE_HYDRATION_ANSWER = "query_stage_hydration_answer", ResultDecode, "Query stage hydration answer";
    QUERY_STAGE_HYDRATION_BUDGET = "query_stage_hydration_budget", InvalidPlan, "Partitions of one selection must share one provider byte budget";
    QUERY_STAGE_HYDRATION_COLUMN = "query_stage_hydration_column", Integrity, "expected a selected thing column";
    QUERY_STAGE_HYDRATION_EMPTY = "query_stage_hydration_empty", InvalidContract, "an empty selection has no hydration statement";
    // Several sites use this code with different texts.
    QUERY_STAGE_HYDRATION_SOURCE = "query_stage_hydration_source", InvalidPlan, "Query stage hydration source";
    // Several sites use this code with different texts.
    QUERY_STAGE_HYDRATION_TEMPLATE = "query_stage_hydration_template", InvalidContract, "Query stage hydration template";
    QUERY_STAGE_HYDRATION_TYPE = "query_stage_hydration_type", InvalidPlan, "Hydration requires a typed document root";
    QUERY_STAGE_HYDRATION_UNRESOLVED = "query_stage_hydration_unresolved", InvalidContract, "hydration requires selected identities from the staged transaction";
    // Several sites use this code with different texts.
    QUERY_STAGE_RESULT_REF_ANSWER = "query_stage_result_ref_answer", Integrity, "Query stage result ref answer";
    QUERY_STAGE_RESULT_REF_BOUND = "query_stage_result_ref_bound", InvalidContract, "a referenced input template requires an unbound plan";
    QUERY_STAGE_RESULT_REF_COLUMN = "query_stage_result_ref_column", InvalidContract, "Query stage result ref column";
    QUERY_STAGE_RESULT_REF_INPUT = "query_stage_result_ref_input", InvalidContract, "result references are malformed";
    // Several sites use this code with different texts.
    QUERY_STAGE_RESULT_REF_MISSING = "query_stage_result_ref_missing", Integrity, "Query stage result ref missing";
    QUERY_STAGE_RESULT_REF_ORDER = "query_stage_result_ref_order", ResultDecode, "a result reference must name an earlier plan";
    QUERY_STAGE_RESULT_REF_ROWS = "query_stage_result_ref_rows", Integrity, "result references require a singleton source, one template row, or equal counts";
    QUERY_STAGE_RESULT_REF_SOURCES = "query_stage_result_ref_sources", InvalidContract, "one plan cannot reference different result sources";
    QUERY_STAGE_RESULT_REF_TEMPLATE = "query_stage_result_ref_template", InvalidContract, "result reference cells cannot carry authored values";
    QUERY_STAGE_RESULT_REF_TYPE = "query_stage_result_ref_type", InvalidContract, "source IID types are incompatible with the referenced input";
    QUERY_STAGE_RESULT_REF_UNRESOLVED = "query_stage_result_ref_unresolved", InvalidContract, "result references must bind inside the staged transaction";
    QUERY_STRING_VALUE_BYTE_LIMIT = "query_string_value_byte_limit", ResourceLimit, "a string value exceeds the configured byte ceiling";
    QUERY_UNKNOWN_BINDING = "query_unknown_binding", Integrity, "validated plan references an unknown binding";
    RANGE_CONSTRAINT_VIOLATION = "range_constraint_violation", InvalidInput, "The canonical scalar is outside a projected range";
    RANGE_VIOLATION = "range_violation", InvalidInput, "Range violation";
    RATE_LIMITED = "rate_limited", ResourceLimit, "Rate limited";
    RAW_ADVERTISEMENT_INVALID = "raw_advertisement_invalid", UnsupportedCapability, "advertised admission windows are nonzero";
    RAW_ANSWER_ENCODING = "raw_answer_encoding", Provider, "The raw answer could not be encoded";
    RAW_DISABLED = "raw_disabled", UnsupportedCapability, "The server does not accept raw queries";
    RAW_PROXY_RESPONSE_INVALID = "raw_proxy_response_invalid", Integrity, "The raw proxy returned an invalid error response";
    RAW_PROXY_TRANSPORT_FAILED = "raw_proxy_transport_failed", Provider, "the raw proxy exchange failed";
    RAW_REQUEST_EXPIRED = "raw_request_expired", ResourceLimit, "The raw request expired before the server admitted it";
    RAW_REQUEST_EXPIRY = "raw_request_expiry", InvalidInput, "The raw request expiry cannot be represented";
    RAW_REQUEST_INVALID = "raw_request_invalid", InvalidInput, "The raw request is invalid";
    RAW_RUNTIME_UNAVAILABLE = "raw_runtime_unavailable", Provider, "The TypeDB driver runtime could not run the raw query";
    RAW_TRANSACTION_ALREADY_COMMITTED = "raw_transaction_already_committed", Transaction, "The raw transaction has already committed";
    RAW_TRANSACTION_CLOSED = "raw_transaction_closed", Transaction, "The raw transaction is no longer open";
    RAW_TRANSACTION_FAILED = "raw_transaction_failed", Transaction, "A raw query failed; the transaction aborted without committing";
    RAW_TRANSACTION_POISONED = "raw_transaction_poisoned", Transaction, "The raw transaction panicked; close it";
    RAW_TRANSACTION_SINGLE_QUERY = "raw_transaction_single_query", Transaction, "A proxy raw transaction accepts only one query";
    RAW_UNSUPPORTED = "raw_unsupported", UnsupportedCapability, "This backend does not support unchecked raw queries";
    REACHABLE_BOUNDS = "reachable_bounds", InvalidPlan, "reachability minimum depth must not exceed its maximum depth";
    REACHABLE_DEPTH_LIMIT = "reachable_depth_limit", ResourceLimit, "reachability maximum depth exceeds the canonical predicate-depth ceiling";
    REACHABLE_EXPANSION_LIMIT = "reachable_expansion_limit", ResourceLimit, "reachability expansion exceeds the canonical predicate-node ceiling";
    REACHABLE_NOT_ROOT = "reachable_not_root", InvalidPlan, "bounded reachability is admitted only in the root conjunction";
    // Several sites use this code with different texts.
    REACHABLE_RELATION_NOT_RELATION = "reachable_relation_not_relation", InvalidPlan, "Reachable relation not relation";
    REACHABLE_ROLE_OWNER_MISMATCH = "reachable_role_owner_mismatch", InvalidPlan, "bounded reachability roles must be owned by its exact relation descriptor";
    RECORD_JSON_MALFORMED = "record_json_malformed", InvalidInput, "A record JSON document is not one JSON object";
    RECORD_JSON_UNKNOWN_KEY = "record_json_unknown_key", InvalidInput, "A record JSON key is not the label of a field of the model";
    RECORDING_CALL_OVERFLOW = "recording_call_overflow", ResourceLimit, "recording executor call counter overflowed";
    RECORDING_RESPONSE_MISSING = "recording_response_missing", Provider, "recording executor has no queued provider response";
    REDUCE_COUNT_BINDING_MISMATCH = "reduce_count_binding_mismatch", InvalidPlan, "count must name the query's selected root binding";
    REDUCE_GROUP_IS_ROOT = "reduce_group_is_root", InvalidPlan, "the reduction group binding must differ from the reduced root";
    REDUCE_INPUT_DOMAIN = "reduce_input_domain", InvalidPlan, "this reducer requires a uniform numeric scalar input";
    REDUCE_INPUT_REQUIRED = "reduce_input_required", InvalidPlan, "this reducer requires a bound scalar field input";
    REDUCE_INPUT_UNEXPECTED = "reduce_input_unexpected", InvalidPlan, "count reduces the distinct root stream and forbids a field input";
    REDUCER_CAP_EXCEEDED = "reducer_cap_exceeded", InvalidPlan, "typed reductions exceed the selected-slot ceiling";
    REDUCTION_ARITY_MISMATCH = "reduction_arity_mismatch", ResultDecode, "reduction rows must carry one value per requested reducer";
    // Several sites use this code with different texts.
    REDUCTION_BINDING_MISSING = "reduction_binding_missing", ResultDecode, "Reduction binding missing";
    REDUCTION_CONTRACT_FIELD_UNKNOWN = "reduction_contract_field_unknown", ResultDecode, "remote reduction echoed a field outside the current registry";
    REDUCTION_CONTRACT_MISMATCH = "reduction_contract_mismatch", ResultDecode, "remote reduction did not echo the exact validated group and reducer contract";
    REDUCTION_EVIDENCE_INVALID = "reduction_evidence_invalid", ResultDecode, "witness reduction failed canonical validation";
    // Several sites use this code with different texts.
    REDUCTION_EVIDENCE_KIND = "reduction_evidence_kind", ResultDecode, "Reduction evidence kind";
    REDUCTION_GROUP_KEY_MISSING = "reduction_group_key_missing", ResultDecode, "grouped reduction rows require group evidence";
    // Several sites use this code with different texts.
    REDUCTION_GROUP_LIMIT = "reduction_group_limit", ResourceLimit, "Reduction group limit";
    REDUCTION_GROUP_MISMATCH = "reduction_group_mismatch", ResultDecode, "remote reduction echoed the wrong group contract kind";
    REDUCTION_GROUP_VALUE_INVALID = "reduction_group_value_invalid", ResultDecode, "field-grouped reduction received a non-canonical scalar";
    REDUCTION_INPUT_BOUND = "reduction_input_bound", ResourceLimit, "integer sum exceeds its exact native input bound";
    // Several sites use this code with different texts.
    REDUCTION_INPUT_DOMAIN = "reduction_input_domain", ResultDecode, "Reduction input domain";
    REDUCTION_INPUT_NOT_FINITE = "reduction_input_not_finite", ResultDecode, "provider reducer input is not a finite double";
    // Several sites use this code with different texts.
    REDUCTION_OVERFLOW = "reduction_overflow", ResourceLimit, "Reduction overflow";
    REDUCTION_ROOT_MISMATCH = "reduction_root_mismatch", ResultDecode, "Reduction root mismatch";
    REDUCTION_UNGROUPED_SHAPE = "reduction_ungrouped_shape", ResultDecode, "ungrouped reductions require exactly one keyless row";
    REDUCTION_VALUE_DOMAIN = "reduction_value_domain", ResultDecode, "reduction value variant does not fit its reducer";
    REDUCTION_VALUE_NONFINITE = "reduction_value_nonfinite", ResultDecode, "remote reduction double bits are outside the finite domain";
    // Several sites use this code with different texts.
    REFERENCE_DATABASE_MISMATCH = "reference_database_mismatch", InvalidInput, "Reference database mismatch";
    REFERENCE_FACET_NOT_PROJECTED = "reference_facet_not_projected", InvalidInput, "The selected model has no generated reference facet";
    REFERENCE_IDENTITY_MISMATCH = "reference_identity_mismatch", InvalidInput, "Equivalent player keys identify conflicting IIDs";
    REFERENCE_IID_SLOT_UNINITIALIZED = "reference_iid_slot_uninitialized", InvalidInput, "Projected role-player IID storage is not initialized";
    REFERENCE_IID_TYPE_MISMATCH = "reference_iid_type_mismatch", InvalidInput, "Projected role-player IIDs must be Iid values";
    REFERENCE_KEY_NOT_PROJECTED = "reference_key_not_projected", InvalidInput, "The ownership token is not an exact projected reference key";
    REGEX_CONSTRAINT_VIOLATION = "regex_constraint_violation", InvalidInput, "The canonical scalar violates a projected regular expression";
    REGEX_VIOLATION = "regex_violation", InvalidInput, "Regex violation";
    RELATION_HYDRATION_AMBIGUOUS = "relation_hydration_ambiguous", Integrity, "The exact relation IID resolved to more than one logical relation";
    RELATION_REQUIRES_PLAYER = "relation_requires_player", InvalidInput, "A relation requires at least one player to survive commit";
    RELATION_REQUIRES_ROLE_PLAYER = "relation_requires_role_player", InvalidInput, "Projected relation writes require at least one final role player";
    REMOTE_APPLICATION_FAILURE = "remote_application_failure", Provider, "The application's remote transport failed";
    REMOTE_CODE_UNKNOWN = "remote_code_unknown", Provider, "The remote executor reported a code this client does not know";
    REQUEST_BYTE_LIMIT = "request_byte_limit", ResourceLimit, "Request byte limit exceeded";
    REQUEST_TOKEN_MISMATCH = "request_token_mismatch", ResultDecode, "validated result belongs to a different request invocation";
    RESERVED_PYTHON_PROJECTION_IDENTIFIER = "reserved_python_projection_identifier", InvalidContract, "projected Python name collides with generated runtime state";
    // Several sites use this code with different texts.
    RESERVED_SCHEMA_CROSS_REFERENCE = "reserved_schema_cross_reference", Integrity, "Reserved schema cross reference";
    // Several sites use this code with different texts.
    RESERVED_SCHEMA_TYPE_LABEL = "reserved_schema_type_label", InvalidContract, "Reserved schema type label";
    RESERVED_TYPESCRIPT_PROJECTION_IDENTIFIER = "reserved_typescript_projection_identifier", InvalidContract, "projected TypeScript name collides with generated runtime state";
    RESOURCE_IN_USE = "resource_in_use", ResourceLimit, "The connection is retained by an active transaction";
    RESPONSE_BYTE_COUNTER_OVERFLOW = "response_byte_counter_overflow", ResourceLimit, "provider connection response byte counter overflowed";
    RESPONSE_BYTE_LIMIT = "response_byte_limit", ResourceLimit, "Response byte limit exceeded";
    // Several sites use this code with different texts.
    RESULT_OPERATION_MISMATCH = "result_operation_mismatch", ResultDecode, "Result operation mismatch";
    RESULT_OUTPUT_SLOT_OUT_OF_BOUNDS = "result_output_slot_out_of_bounds", ResultDecode, "slot index is outside the native output shape";
    RESULT_PAGE_ENTRY_COUNT_OVERFLOW = "result_page_entry_count_overflow", ResultDecode, "validated page entry count cannot be represented by the Node binding";
    RESULT_PAGE_ENTRY_OUT_OF_BOUNDS = "result_page_entry_out_of_bounds", ResultDecode, "entry index is outside the validated page result";
    RESULT_PROJECTED_COMPANION_MISMATCH = "result_projected_companion_mismatch", ResultDecode, "projected companion differs from its validated result path";
    RESULT_QUERY_MISMATCH = "result_query_mismatch", ResultDecode, "validated result belongs to a different immutable query lineage";
    // Several sites use this code with different texts.
    RESULT_REDUCTION_GROUP_ENCODING_FAILED = "result_reduction_group_encoding_failed", ResultDecode, "Result reduction group encoding failed";
    RESULT_REDUCTION_NOT_FIELD_GROUPED = "result_reduction_not_field_grouped", ResultDecode, "reduction row carries no field group evidence";
    RESULT_REDUCTION_NOT_TUPLE_FIELD_GROUPED = "result_reduction_not_tuple_field_grouped", ResultDecode, "reduction row carries no tuple field group evidence";
    RESULT_REDUCTION_ROW_COUNT_OVERFLOW = "result_reduction_row_count_overflow", ResultDecode, "validated reduction row count cannot be represented by the Node binding";
    RESULT_REDUCTION_ROW_OUT_OF_BOUNDS = "result_reduction_row_out_of_bounds", ResultDecode, "row index is outside the validated reduction result";
    RESULT_REDUCTION_UNGROUPED = "result_reduction_ungrouped", ResultDecode, "ungrouped reduction row carries no group evidence";
    RESULT_REDUCTION_VALUE_COUNT_OVERFLOW = "result_reduction_value_count_overflow", ResultDecode, "validated reduction value count cannot be represented by the Node binding";
    // Several sites use this code with different texts.
    RESULT_REDUCTION_VALUE_KIND_MISMATCH = "result_reduction_value_kind_mismatch", ResultDecode, "Result reduction value kind mismatch";
    RESULT_REDUCTION_VALUE_OUT_OF_BOUNDS = "result_reduction_value_out_of_bounds", ResultDecode, "value index is outside the validated reduction row";
    RESULT_ROW_COUNT_OVERFLOW = "result_row_count_overflow", ResultDecode, "validated row count cannot be represented by the Node binding";
    RESULT_ROW_OUT_OF_BOUNDS = "result_row_out_of_bounds", ResultDecode, "row index is outside the validated result";
    RESULT_SHAPE_MISMATCH = "result_shape_mismatch", ResultDecode, "validated result shape does not match the request invocation";
    // Several sites use this code with different texts.
    RESULT_SLOT_COUNT_MISMATCH = "result_slot_count_mismatch", ResultDecode, "Result slot count mismatch";
    // Several sites use this code with different texts.
    RESULT_SLOT_COUNT_OVERFLOW = "result_slot_count_overflow", ResultDecode, "Result slot count overflow";
    RESULT_SLOT_KIND_MISMATCH = "result_slot_kind_mismatch", ResultDecode, "validated result slot kind differs from its native output selection";
    // Several sites use this code with different texts.
    RESULT_SLOT_OUT_OF_BOUNDS = "result_slot_out_of_bounds", ResultDecode, "Result slot out of bounds";
    RESULT_SLOT_VALUE_COUNT_OVERFLOW = "result_slot_value_count_overflow", ResultDecode, "validated page slot value count cannot be represented by the Node binding";
    // Several sites use this code with different texts.
    RESULT_SLOT_VALUE_OUT_OF_BOUNDS = "result_slot_value_out_of_bounds", ResultDecode, "Result slot value out of bounds";
    ROLE_CARDINALITY_VIOLATION = "role_cardinality_violation", InvalidInput, "The projected role violates its exact cardinality";
    ROLE_EDGE_ORDINAL_OVERFLOW = "role_edge_ordinal_overflow", InvalidPlan, "predicate contains more role edges than canonical ordinals can represent";
    ROLE_NOT_CREATABLE = "role_not_creatable", InvalidInput, "The role token is outside the selected create facet";
    ROLE_NOT_READABLE = "role_not_readable", Integrity, "The role token is outside the selected complete-read facet";
    ROLE_ON_ENTITY = "role_on_entity", InvalidPlan, "entity descriptor cannot own relation roles";
    ROLE_OWNER_NOT_RELATION = "role_owner_not_relation", InvalidPlan, "role-edge owner binding must target a relation";
    ROLE_PLAYER_COUNT_OVERFLOW = "role_player_count_overflow", ResultDecode, "validated role-player count cannot be represented by the Node binding";
    // Several sites use this code with different texts.
    ROLE_PLAYER_NOT_ACCEPTED = "role_player_not_accepted", InvalidInput, "Role player not accepted";
    ROLE_PLAYER_OUT_OF_BOUNDS = "role_player_out_of_bounds", ResultDecode, "role-player index is outside the validated relation result";
    ROOT_ANSWER_KIND = "root_answer_kind", ResultDecode, "distinct-root scan returned a document instead of a row";
    ROOT_BINDING_MISMATCH = "root_binding_mismatch", ResultDecode, "distinct-root row contains the wrong binding";
    ROUTE_REMOVED = "route_removed", UnsupportedCapability, "Route removed";
    ROW_WINDOW_EXCEEDED = "row_window_exceeded", ResourceLimit, "provider returned more distinct rows than the validated window permits";
    RUNTIME_PROJECTION_FINGERPRINT_MISMATCH = "runtime_projection_fingerprint_mismatch", Integrity, "runtime projection content does not match its embedded and detached binding fingerprints";
    RUNTIME_PROJECTION_LIMIT_EXCEEDED = "runtime_projection_limit_exceeded", ResourceLimit, "Runtime projection limit exceeded";
    RUNTIME_PROJECTION_MISMATCH = "runtime_projection_mismatch", Integrity, "Runtime descriptor state does not match the installed projection";
    RUNTIME_PROJECTION_SEMANTIC_FINGERPRINT_MISMATCH = "runtime_projection_semantic_fingerprint_mismatch", Integrity, "runtime projection and detached semantic fingerprints differ";
    RUST_CREATE_POLICY_REQUIRES_REGENERATION = "rust_create_policy_requires_regeneration", InvalidContract, "this Rust package uses create policy v1; regenerate it with the current generator";
    RUST_EMITTER_EVIDENCE_MISMATCH = "rust_emitter_evidence_mismatch", InvalidContract, "projection target, config, handler, or resource evidence does not match this emitter";
    RUST_EMITTER_FACET_MISMATCH = "rust_emitter_facet_mismatch", InvalidContract, "Rust emitter facet mismatch";
    RUST_EMITTER_INTERNAL_HELPER_INVENTORY = "rust_emitter_internal_helper_inventory", InvalidContract, "A generated helper is not owned by the __tb_ prefix";
    RUST_EMITTER_NAME_COLLISION = "rust_emitter_name_collision", InvalidContract, "Rust emitter name collision";
    RUST_EMITTER_NON_UTF8_CANONICAL_JSON = "rust_emitter_non_utf8_canonical_json", InvalidContract, "canonical JSON must be UTF-8";
    RUST_NAMING_POLICY_REQUIRES_REGENERATION = "rust_naming_policy_requires_regeneration", InvalidContract, "this Rust package uses naming policy v1; regenerate it with the current generator";
    // Several sites use this code with different texts.
    SAFETY_CONDITION_BINDING_LIMIT = "safety_condition_binding_limit", ResourceLimit, "Safety condition binding limit";
    SAFETY_CONDITION_DOMAIN_INDEX_MISMATCH = "safety_condition_domain_index_mismatch", Integrity, "safety-condition domain index does not match the exact transition declarations";
    SAFETY_CONDITION_INCOMPARABLE_RANGE_DOMAIN = "safety_condition_incomparable_range_domain", InvalidContract, "range transition bounds use incomparable scalar domains";
    SAFETY_CONDITION_INCOMPARABLE_VALUES_DOMAIN = "safety_condition_incomparable_values_domain", InvalidContract, "values transition members use incomparable scalar domains";
    SAFETY_CONDITION_INVALID_CARDINALITY_SUBJECT = "safety_condition_invalid_cardinality_subject", InvalidContract, "cardinality safety derivation requires an interface subject";
    SAFETY_CONDITION_INVALID_OWNS_MINIMUM = "safety_condition_invalid_owns_minimum", Integrity, "the lexical-not lowerer supports only an owns minimum of one";
    SAFETY_CONDITION_INVALID_SCALAR_SUBJECT = "safety_condition_invalid_scalar_subject", InvalidContract, "value safety derivation requires a value or ownership subject";
    SAFETY_CONDITION_MALFORMED_RANGE_TRANSITION = "safety_condition_malformed_range_transition", InvalidContract, "range transition does not contain range payloads on both sides";
    SAFETY_CONDITION_MALFORMED_VALUES_TRANSITION = "safety_condition_malformed_values_transition", InvalidContract, "values transition does not contain values payloads on both sides";
    SAFETY_CONDITION_OPERATION_INDEX_LIMIT = "safety_condition_operation_index_limit", ResourceLimit, "operation index exceeds the canonical safety-condition range";
    SAFETY_CONDITION_SOURCE_DEFINE_CONFLICT = "safety_condition_source_define_conflict", Integrity, "defined fact already exists in the declared source";
    SAFETY_CONDITION_SOURCE_IDENTITY_MISMATCH = "safety_condition_source_identity_mismatch", Integrity, "safety condition source identity does not match validation state";
    SAFETY_CONDITION_SOURCE_REDEFINE_MISMATCH = "safety_condition_source_redefine_mismatch", Integrity, "expected fact does not exactly match the declared source";
    SAFETY_CONDITION_SOURCE_UNDEFINE_MISMATCH = "safety_condition_source_undefine_mismatch", Integrity, "removed fact does not exactly match the declared source";
    SAFETY_CONDITION_TARGET_DEFINE_MISMATCH = "safety_condition_target_define_mismatch", Integrity, "defined fact does not exactly match the declared target";
    SAFETY_CONDITION_TARGET_REDEFINE_MISMATCH = "safety_condition_target_redefine_mismatch", Integrity, "replacement fact does not exactly match the declared target";
    SAFETY_CONDITION_TARGET_UNDEFINE_CONFLICT = "safety_condition_target_undefine_conflict", Integrity, "removed fact is still present in the declared target";
    SAFETY_CONDITION_UNRESOLVABLE = "safety_condition_unresolvable", UnsupportedCapability, "safety condition cannot be represented by the current assertion algebra";
    // Several sites use this code with different texts.
    SCHEMA_AGGREGATE_SIZE_LIMIT = "schema_aggregate_size_limit", ResourceLimit, "Schema aggregate size limit";
    SCHEMA_AUTHORITY_FINGERPRINT_INVALID = "schema_authority_fingerprint_invalid", InvalidInput, "a schema authority fingerprint is 64 lowercase hexadecimal characters";
    SCHEMA_AUTHORITY_FINGERPRINT_MISMATCH = "schema_authority_fingerprint_mismatch", Integrity, "the schema authority bytes do not match the expected fingerprint";
    SCHEMA_AUTHORITY_INVALID = "schema_authority_invalid", InvalidContract, "the bytes are not a verifiable canonical schema authority";
    SCHEMA_AUTHORITY_MISMATCH = "schema_authority_mismatch", Integrity, "Schema authority does not match the installed runtime projection";
    SCHEMA_AUTHORITY_REQUIRED = "schema_authority_required", InvalidPlan, "this generated package carries no schema authority; regenerate it with the current generator";
    SCHEMA_AUTHORITY_TOO_LARGE = "schema_authority_too_large", ResourceLimit, "schema authority exceeds the canonical byte ceiling";
    SCHEMA_CODEGEN_AUTHORITY_MISMATCH = "schema_codegen_authority_mismatch", InvalidContract, "runtime projection and verified schema authority have different semantic fingerprints";
    SCHEMA_CODEGEN_NON_UTF8_AUTHORITY = "schema_codegen_non_utf8_authority", InvalidContract, "canonical schema-authority JSON must be UTF-8";
    SCHEMA_CODEGEN_NON_UTF8_DECLARED_SCHEMA = "schema_codegen_non_utf8_declared_schema", InvalidContract, "canonical declared-schema JSON must be UTF-8";
    // Several sites use this code with different texts.
    SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH = "schema_codegen_projection_evidence_mismatch", InvalidContract, "Schema codegen projection evidence mismatch";
    SCHEMA_DELTA_AMBIGUOUS_FUNCTION_REFERENCE = "schema_delta_ambiguous_function_reference", Integrity, "function schema label is ambiguous";
    SCHEMA_DELTA_CAPABILITY_MISMATCH = "schema_delta_capability_mismatch", InvalidContract, "schema delta required capabilities are not the derived transition set";
    SCHEMA_DELTA_DEFINE_COLLISION = "schema_delta_define_collision", Integrity, "define collides with existing fact";
    SCHEMA_DELTA_DEFINE_EXISTING_FACT = "schema_delta_define_existing_fact", InvalidContract, "schema delta defines an identity already present in its source selection";
    SCHEMA_DELTA_DUPLICATE_FACT = "schema_delta_duplicate_fact", Integrity, "duplicate fact identity in dependency inventory";
    // Several sites use this code with different texts.
    SCHEMA_DELTA_EXPECTED_FACT_MISMATCH = "schema_delta_expected_fact_mismatch", Integrity, "Schema delta expected fact mismatch";
    SCHEMA_DELTA_FORMAT_TRANSITION = "schema_delta_format_transition", InvalidContract, "schema delta source and target formats must match exactly";
    SCHEMA_DELTA_MISSING_DEPENDENCY = "schema_delta_missing_dependency", Integrity, "fact requires absent fact";
    // Several sites use this code with different texts.
    SCHEMA_DELTA_MISSING_FUNCTION_REFERENCE = "schema_delta_missing_function_reference", InvalidContract, "Schema delta missing function reference";
    // Several sites use this code with different texts.
    SCHEMA_DELTA_MISSING_SOURCE_SPAN = "schema_delta_missing_source_span", Integrity, "Schema delta missing source span";
    SCHEMA_DELTA_MISSING_SPECIALIZATION_PATH = "schema_delta_missing_specialization_path", Integrity, "role specialization has no subtype path from to";
    SCHEMA_DELTA_NOOP = "schema_delta_noop", InvalidContract, "schema delta source and target states must differ";
    SCHEMA_DELTA_REDEFINE_MISSING_FACT = "schema_delta_redefine_missing_fact", InvalidContract, "schema delta redefines an identity absent from its source selection";
    SCHEMA_DELTA_SCOPE_TRANSITION = "schema_delta_scope_transition", InvalidContract, "schema delta cannot change its durable managed-scope binding";
    SCHEMA_DELTA_SELECTION_MISMATCH = "schema_delta_selection_mismatch", InvalidContract, "schema operations do not produce the declared target managed selection";
    SCHEMA_DELTA_SEMANTIC_PROFILE_TRANSITION = "schema_delta_semantic_profile_transition", InvalidContract, "schema delta cannot cross semantic-profile identities";
    SCHEMA_DELTA_SOURCE_STATE_MISMATCH = "schema_delta_source_state_mismatch", Integrity, "declared source does not match the delta source state";
    // Several sites use this code with different texts.
    SCHEMA_DELTA_SPAN_OVERFLOW = "schema_delta_span_overflow", Integrity, "Schema delta span overflow";
    SCHEMA_DELTA_STEP_INVERSE_MISMATCH = "schema_delta_step_inverse_mismatch", InvalidContract, "schema step reverse delta is not the exact operation-wise inverse";
    SCHEMA_DELTA_SURVIVOR_DEPENDENCY = "schema_delta_survivor_dependency", Integrity, "cannot undefine while dependent survives";
    SCHEMA_DELTA_TARGET_STATE_MISMATCH = "schema_delta_target_state_mismatch", Integrity, "replayed declaration does not match the delta target state";
    SCHEMA_DELTA_UNDEFINE_MISSING_FACT = "schema_delta_undefine_missing_fact", InvalidContract, "schema delta undefines an identity absent from its source selection";
    SCHEMA_DIRECTORY_UNAVAILABLE = "schema_directory_unavailable", InvalidContract, "schema source directory cannot be read";
    SCHEMA_DISCOVERY_DEPTH_LIMIT = "schema_discovery_depth_limit", ResourceLimit, "schema source discovery exceeds its configured directory depth";
    SCHEMA_DISCOVERY_ENTRY_LIMIT = "schema_discovery_entry_limit", ResourceLimit, "schema source discovery exceeds its configured entry limit";
    SCHEMA_DISCOVERY_SNAPSHOT_CHANGED = "schema_discovery_snapshot_changed", Integrity, "Schema discovery snapshot changed";
    SCHEMA_DOCUMENT_COUNT_LIMIT = "schema_document_count_limit", ResourceLimit, "schema document count exceeds the limit of";
    SCHEMA_DOCUMENT_SIZE_LIMIT = "schema_document_size_limit", ResourceLimit, "schema document exceeds the limit of bytes";
    SCHEMA_FINGERPRINT_FAILED = "schema_fingerprint_failed", InvalidPlan, "request-relevant descriptor closure could not be fingerprinted";
    SCHEMA_FUNCTION_GIVEN_ROWS_UNSUPPORTED = "schema_function_given_rows_unsupported", UnsupportedCapability, "schema-function execution requires native canonical given-row transport";
    SCHEMA_INHERITANCE_CYCLE = "schema_inheritance_cycle", InvalidContract, "relation inheritance contains a cycle";
    SCHEMA_LOWERING_CAPABILITY_MISMATCH = "schema_lowering_capability_mismatch", Integrity, "Schema lowering capability mismatch";
    SCHEMA_LOWERING_DESTRUCTIVE = "schema_lowering_destructive", InvalidContract, "The schema transition destroys data the TypeDB lowering profile cannot preserve";
    SCHEMA_LOWERING_FACT_CONTEXT_MISMATCH = "schema_lowering_fact_context_mismatch", Integrity, "Schema lowering fact context mismatch";
    SCHEMA_LOWERING_INVALID_TRANSITION = "schema_lowering_invalid_transition", InvalidContract, "The schema transition is not valid for the lowering profile";
    SCHEMA_LOWERING_OPAQUE = "schema_lowering_opaque", UnsupportedCapability, "The schema transition touches opaque TypeQL the lowering profile cannot render";
    SCHEMA_LOWERING_PROFILE_ID_MISMATCH = "schema_lowering_profile_id_mismatch", InvalidContract, "canonical schema-lowering profile bytes do not carry a frozen profile id";
    SCHEMA_LOWERING_PROFILE_MISMATCH = "schema_lowering_profile_mismatch", Integrity, "Schema lowering profile mismatch";
    SCHEMA_LOWERING_RENDER_CONTEXT_MISSING = "schema_lowering_render_context_missing", InvalidContract, "Schema lowering render context missing";
    SCHEMA_LOWERING_REQUIRES_ASSERTION = "schema_lowering_requires_assertion", InvalidContract, "The schema transition requires a migration assertion";
    SCHEMA_LOWERING_REQUIRES_BACKFILL = "schema_lowering_requires_backfill", InvalidContract, "The schema transition requires a data backfill";
    SCHEMA_LOWERING_SEMANTIC_PROFILE_UNSUPPORTED = "schema_lowering_semantic_profile_unsupported", UnsupportedCapability, "no schema-transition registry exists for the semantic profile";
    SCHEMA_LOWERING_UNSUPPORTED = "schema_lowering_unsupported", UnsupportedCapability, "Schema lowering unsupported";
    SCHEMA_MANIFEST_HAS_NO_ROOT = "schema_manifest_has_no_root", InvalidContract, "schema-set manifest must have a containing directory";
    SCHEMA_MANIFEST_NOT_REGULAR = "schema_manifest_not_regular", InvalidContract, "schema-set manifest must resolve to a regular file";
    SCHEMA_MANIFEST_NOT_UTF8 = "schema_manifest_not_utf8", InvalidContract, "schema-set manifest content must be valid UTF-8";
    SCHEMA_MANIFEST_ROOT_ESCAPE = "schema_manifest_root_escape", InvalidContract, "schema-set manifest resolves outside its schema root";
    SCHEMA_MANIFEST_SELECTED_AS_SOURCE = "schema_manifest_selected_as_source", InvalidContract, "schema source pattern may not select the schema-set manifest";
    SCHEMA_MANIFEST_SIZE_LIMIT = "schema_manifest_size_limit", ResourceLimit, "schema-set manifest exceeds its configured byte limit";
    SCHEMA_MANIFEST_UNAVAILABLE = "schema_manifest_unavailable", InvalidContract, "schema-set manifest resolves outside its schema root";
    SCHEMA_MAPPING_REQUIRED = "schema_mapping_required", InvalidContract, "schema value must be a mapping";
    SCHEMA_NOT_BOUND = "schema_not_bound", InvalidInput, "database is not schema-bound";
    SCHEMA_REDEFINE_IDENTITY_MISMATCH = "schema_redefine_identity_mismatch", InvalidContract, "schema redefinition must preserve the fact identity";
    SCHEMA_REDEFINE_NOOP = "schema_redefine_noop", InvalidContract, "schema redefinition requires an unequal replacement payload";
    SCHEMA_ROOT_UNAVAILABLE = "schema_root_unavailable", InvalidContract, "Schema root unavailable";
    SCHEMA_SCALAR_REQUIRED = "schema_scalar_required", InvalidContract, "schema value must be a scalar";
    SCHEMA_SEQUENCE_REQUIRED = "schema_sequence_required", InvalidContract, "schema value must be a sequence";
    SCHEMA_SET_FORMAT_MISSING = "schema_set_format_missing", InvalidContract, "schema-set manifest requires `format`";
    SCHEMA_SET_ROOT_NOT_MAPPING = "schema_set_root_not_mapping", InvalidContract, "the schema-set manifest root must be a mapping";
    SCHEMA_SET_SOURCE_NOT_STRING = "schema_set_source_not_string", InvalidContract, "every schema-set source pattern must be a string";
    SCHEMA_SET_SOURCES_MISSING = "schema_set_sources_missing", InvalidContract, "schema-set manifest requires `sources`";
    SCHEMA_SET_SOURCES_NOT_SEQUENCE = "schema_set_sources_not_sequence", InvalidContract, "schema-set manifest `sources` must be a sequence";
    SCHEMA_SOURCE_CANONICALIZE_FAILED = "schema_source_canonicalize_failed", InvalidContract, "Schema source canonicalize failed";
    SCHEMA_SOURCE_FILE_ALIAS = "schema_source_file_alias", InvalidContract, "multiple schema source paths resolve to the same file identity";
    SCHEMA_SOURCE_NOT_REGULAR = "schema_source_not_regular", InvalidContract, "schema source must resolve to a regular file";
    SCHEMA_SOURCE_NOT_UTF8 = "schema_source_not_utf8", InvalidContract, "schema source content must be valid UTF-8";
    SCHEMA_SOURCE_NOT_YAML = "schema_source_not_yaml", InvalidContract, "schema source patterns may select only lowercase .yaml files";
    SCHEMA_SOURCE_PATH_COLLISION = "schema_source_path_collision", InvalidContract, "schema sources collide after NFC normalization or Unicode case-folding";
    SCHEMA_SOURCE_PATH_NOT_NFC = "schema_source_path_not_nfc", InvalidContract, "schema source paths must use NFC spelling";
    SCHEMA_SOURCE_PATH_NOT_UTF8 = "schema_source_path_not_utf8", InvalidContract, "schema source paths must be valid UTF-8";
    SCHEMA_SOURCE_PATTERN_COUNT_LIMIT = "schema_source_pattern_count_limit", ResourceLimit, "schema source pattern count exceeds its configured limit";
    SCHEMA_SOURCE_PATTERN_NOT_NFC = "schema_source_pattern_not_nfc", InvalidContract, "schema source patterns must use NFC path spelling";
    SCHEMA_SOURCE_PATTERN_SIZE_LIMIT = "schema_source_pattern_size_limit", ResourceLimit, "schema source pattern size is outside its configured limit";
    SCHEMA_SOURCE_SYMLINK_CYCLE = "schema_source_symlink_cycle", InvalidContract, "schema source directory symlink forms a cycle";
    // Several sites use this code with different texts.
    SCHEMA_SOURCE_SYMLINK_ESCAPE = "schema_source_symlink_escape", InvalidContract, "Schema source symlink escape";
    SCHEMA_SOURCE_UNAVAILABLE = "schema_source_unavailable", InvalidContract, "schema discovery path metadata cannot be read";
    SCHEMA_VALUE_DOMAIN_MISSING = "schema_value_domain_missing", InvalidContract, "attribute has no direct or inherited value domain";
    SCHEMA_VALUE_INHERITANCE_CYCLE = "schema_value_inheritance_cycle", InvalidContract, "attribute value inheritance contains a cycle";
    SCHEMA_YAML_DEPTH_LIMIT = "schema_yaml_depth_limit", ResourceLimit, "YAML nesting exceeds the limit of";
    // Several sites use this code with different texts.
    SCHEMA_YAML_NODE_LIMIT = "schema_yaml_node_limit", ResourceLimit, "Schema yaml node limit";
    SCHEMA_YAML_SCALAR_LIMIT = "schema_yaml_scalar_limit", ResourceLimit, "YAML scalar source token exceeds the limit of bytes";
    SELECTED_ROOT_SET_MISMATCH = "selected_root_set_mismatch", ResultDecode, "page re-match root set does not exactly equal root selection";
    SELECTION_CAP_EXCEEDED = "selection_cap_exceeded", InvalidPlan, "fetch output exceeds the selected-slot ceiling";
    SELF_CROSS_JOIN = "self_cross_join", InvalidPlan, "cross-join permission requires two distinct binding handles";
    SELF_SPECIALIZING_ROLE = "self_specializing_role", InvalidContract, "a role cannot specialize itself";
    SHADOW_DOCUMENT_ID_INVALID = "shadow_document_id_invalid", InvalidContract, "Shadow document id invalid";
    SHADOW_SEMANTIC_PROFILE_INVALID = "shadow_semantic_profile_invalid", InvalidContract, "Shadow semantic profile invalid";
    SHAPE_ENCODE_FAILED = "shape_encode_failed", InvalidPlan, "validated result shape could not be canonically encoded";
    SINGULAR_NON_ROOT_PAGE_SLOT = "singular_non_root_page_slot", InvalidPlan, "every non-root page output must be collected";
    SOLUTION_ANSWER_KIND = "solution_answer_kind", ResultDecode, "selected solution scan returned a document instead of a row";
    SOME_OTHER_LIMIT = "some_other_limit", ResourceLimit, "Some other limit";
    SPECIALIZED_ROLE_COLLECTION_MODE_CONFLICT = "specialized_role_collection_mode_conflict", InvalidContract, "a specialized role must preserve the effective parent-role collection mode";
    STABLE_QUERY_CODE = "stable_query_code", ResourceLimit, "dynamic message is discarded";
    STAGED_NOT_COMMITTED = "staged_not_committed", InvalidInput, "the staged answer is read after commit";
    STAGED_PROXY_UNSUPPORTED = "staged_proxy_unsupported", UnsupportedCapability, "The proxy cannot stage this plan";
    STAGED_READ_ONLY = "staged_read_only", InvalidInput, "a read transaction cannot stage a write plan";
    STAGED_TRANSACTION_LIFECYCLE = "staged_transaction_lifecycle", InvalidInput, "the staged transaction is no longer usable";
    STAGED_WRITE_NOT_AUTHORIZED = "staged_write_not_authorized", InvalidInput, "Staged write not authorized";
    STALE_SCHEMA = "stale_schema", StaleSchema, "The provider schema no longer matches the schema authority; regenerate or refresh it";
    STATEMENT_COUNT_LIMIT = "statement_count_limit", ResourceLimit, "Statement count limit exceeded";
    STATEMENT_SIZE_LIMIT = "statement_size_limit", ResourceLimit, "One indivisible input or plan cannot fit in a single statement";
    STEP_BINDING_REQUIRES_LOADED_MODEL = "step_binding_requires_loaded_model", InvalidInput, "a query binding cannot supply a loaded model";
    STEP_CLASS_FIELD_OWNER_MISMATCH = "step_class_field_owner_mismatch", InvalidInput, "a class-level step field must belong to the model being refined";
    STEP_FIELD_HAS_NO_VALUE = "step_field_has_no_value", InvalidInput, "a plan field has no loaded scalar value";
    STEP_SCOPED_COLUMN_WINDOW = "step_scoped_column_window", InvalidInput, "an optional or collected model cannot carry an independent row window";
    STEP_WINDOW_RANGE = "step_window_range", InvalidInput, "a step window size must be an unsigned 64-bit integer";
    STORED_VALUE_CONSTRAINT_VIOLATION = "stored_value_constraint_violation", Integrity, "A value read from the database violates its projected rule";
    STRING_LIMIT_EXCEEDED = "string_limit_exceeded", InvalidInput, "String limit exceeded";
    STRUCTURAL_LIMIT_EXCEEDED = "structural_limit_exceeded", ResourceLimit, "request structure exceeds a canonical protocol ceiling";
    TEMPORAL_NATIVE_VIEW_UNREPRESENTABLE = "temporal_native_view_unrepresentable", ResultDecode, "A temporal value has no exact JavaScript Date view; read its canonical text";
    TEST_FAILURE = "test_failure", Transaction, "Test failure";
    THING_DELETED = "thing_deleted", InvalidInput, "A deleted snapshot cannot be mutated";
    THING_NOT_FOUND = "thing_not_found", InvalidInput, "No exact projected thing exists for the supplied identity";
    TIMEOUT_OUT_OF_RANGE = "timeout_out_of_range", InvalidInput, "A timeout is a whole number of milliseconds from 0 (no deadline) to the u64 maximum";
    TLS_CLIENT_CONFIGURATION_INVALID = "tls_client_configuration_invalid", InvalidInput, "The TLS client configuration is invalid";
    TLS_CUSTOM_ROOT_CA_INVALID_PEM = "tls_custom_root_ca_invalid_pem", InvalidInput, "The captured custom-root PEM bundle is not valid UTF-8 PEM";
    TLS_CUSTOM_ROOT_CA_NOT_FILE = "tls_custom_root_ca_not_file", InvalidInput, "The custom root CA path is not a regular file";
    TLS_CUSTOM_ROOT_CA_TOO_LARGE = "tls_custom_root_ca_too_large", ResourceLimit, "The custom root CA exceeds its byte limit";
    TLS_CUSTOM_ROOT_CA_UNREADABLE = "tls_custom_root_ca_unreadable", InvalidInput, "The direct connection TLS policy is invalid";
    TLS_DRIVER_LOWERING_FAILED = "tls_driver_lowering_failed", InvalidInput, "The TLS policy could not be lowered to the provider driver";
    TLS_NATIVE_ROOTS_UNAVAILABLE = "tls_native_roots_unavailable", UnsupportedCapability, "The platform's native root certificates are unavailable";
    TOO_MANY_BINDINGS = "too_many_bindings", ResourceLimit, "binding ordinal exceeds the canonical ID range";
    TOO_MANY_FUNCTION_PARAMETERS = "too_many_function_parameters", ResourceLimit, "function parameter count exceeds the canonical collection limit";
    TOO_MANY_MANAGED_FACT_IDS = "too_many_managed_fact_ids", ResourceLimit, "managed fact selection exceeds the canonical collection limit";
    TOO_MANY_PROJECTED_ANNOTATIONS = "too_many_projected_annotations", ResourceLimit, "projection annotations exceed the canonical collection limit";
    TOO_MANY_PROJECTED_CREATE_FIELDS = "too_many_projected_create_fields", ResourceLimit, "projection create fields exceed the canonical collection limit";
    TOO_MANY_PROJECTED_CREATE_ROLES = "too_many_projected_create_roles", ResourceLimit, "projection create roles exceed the canonical collection limit";
    TOO_MANY_PROJECTED_FIELD_TOKENS = "too_many_projected_field_tokens", ResourceLimit, "projection field tokens exceed the canonical collection limit";
    TOO_MANY_PROJECTED_FUNCTION_PARAMETERS = "too_many_projected_function_parameters", ResourceLimit, "projection function parameters exceed the canonical collection limit";
    TOO_MANY_PROJECTED_REFERENCE_KEYS = "too_many_projected_reference_keys", ResourceLimit, "projection reference keys exceed the canonical collection limit";
    TOO_MANY_PROJECTED_ROLE_PLAYERS = "too_many_projected_role_players", ResourceLimit, "projection role players exceed the canonical collection limit";
    TOO_MANY_PROJECTED_ROLE_TOKENS = "too_many_projected_role_tokens", ResourceLimit, "projection role tokens exceed the canonical collection limit";
    TOO_MANY_PROJECTED_STRUCT_FIELDS = "too_many_projected_struct_fields", ResourceLimit, "projection struct fields exceed the canonical collection limit";
    TOO_MANY_SCHEMA_DEFINE_FACTS = "too_many_schema_define_facts", ResourceLimit, "schema define operation exceeds the canonical collection limit";
    TOO_MANY_SCHEMA_OPERATIONS = "too_many_schema_operations", ResourceLimit, "schema delta exceeds the canonical operation limit";
    TOO_MANY_STRUCT_FIELDS = "too_many_struct_fields", ResourceLimit, "struct field count exceeds the canonical collection limit";
    TOO_MANY_TYPE_NAME_OVERRIDES = "too_many_type_name_overrides", ResourceLimit, "projection type-name overrides exceed the canonical collection limit";
    TRAILING_YAML_CONTENT = "trailing_yaml_content", InvalidContract, "unexpected structural content follows the root YAML node";
    TRANSACTION_BUSY = "transaction_busy", Transaction, "A commit on this transaction is still running";
    TRANSACTION_CLOSE_FAILED = "transaction_close_failed", Provider, "Transaction close failed";
    TRANSACTION_CLOSED = "transaction_closed", Transaction, "The transaction is closed";
    TRANSACTION_DEADLINE_EXCEEDED = "transaction_deadline_exceeded", ResourceLimit, "The data operation exceeded its absolute execution deadline";
    TRANSACTION_INVALID_STATE = "transaction_invalid_state", Transaction, "The transaction lifecycle operation is invalid";
    TRANSACTION_NOT_COMMITTED = "transaction_not_committed", Transaction, "The transaction has not committed";
    TRANSACTION_READ_ONLY = "transaction_read_only", Transaction, "A read transaction cannot stage writes";
    TRANSACTION_ROLLBACK_ONLY = "transaction_rollback_only", Transaction, "The transaction is rollback-only and cannot be committed";
    TRANSACTION_ROLLED_BACK = "transaction_rolled_back", Transaction, "The staged query was rolled back";
    TRANSACTION_STATE_INVALID = "transaction_state_invalid", Transaction, "The transaction state does not permit the requested operation";
    // Several sites use this code with different texts.
    TRANSACTION_TYPE_MISMATCH = "transaction_type_mismatch", InvalidInput, "Transaction type mismatch";
    TUPLE_ANSWER_KIND = "tuple_answer_kind", ResultDecode, "selected tuple statement returned a document";
    TYPEQL_FUNCTION_REFERENCE_INVALID = "typeql_function_reference_invalid", InvalidContract, "function body contains a schema reference outside the canonical identifier domain";
    TYPEQL_SCHEMA_SIZE_LIMIT = "typeql_schema_size_limit", InvalidContract, "TypeQL schema source exceeds the compatibility parser limit";
    // Several sites use this code with different texts.
    TYPEQL_SOURCE_POSITION_OVERFLOW = "typeql_source_position_overflow", InvalidContract, "Typeql source position overflow";
    TYPESCRIPT_EMITTER_EVIDENCE_MISMATCH = "typescript_emitter_evidence_mismatch", InvalidContract, "projection target, handler, or resource evidence does not match this emitter";
    TYPESCRIPT_EMITTER_FACET_MISMATCH = "typescript_emitter_facet_mismatch", InvalidContract, "Typescript emitter facet mismatch";
    TYPESCRIPT_EMITTER_NAME_COLLISION = "typescript_emitter_name_collision", InvalidContract, "Typescript emitter name collision";
    TYPESCRIPT_NAMING_POLICY_REQUIRES_REGENERATION = "typescript_naming_policy_requires_regeneration", InvalidContract, "this TypeScript package uses naming policy v1; regenerate it with the current generator";
    // Several sites use this code with different texts.
    UNATTACHED_BINDING = "unattached_binding", InvalidPlan, "Unattached binding";
    UNEXPECTED_FIELD_EVIDENCE = "unexpected_field_evidence", InvalidInput, "Unexpected field evidence";
    UNEXPECTED_HYDRATED_CONCEPT = "unexpected_hydrated_concept", ResultDecode, "batched hydration returned an unrequested binding/IID pair";
    UNEXPECTED_HYDRATED_ROOT = "unexpected_hydrated_root", ResultDecode, "page re-match returned a root outside the selected root set";
    UNEXPECTED_PAGE_TOTAL = "unexpected_page_total", ResultDecode, "provider returned a page total that was not requested";
    UNEXPECTED_PROVIDER_ATTRIBUTE = "unexpected_provider_attribute", Integrity, "A provider row contains an unprojected attribute";
    UNEXPECTED_PROVIDER_ROLE = "unexpected_provider_role", Integrity, "A provider row contains an unprojected active role";
    UNEXPECTED_REFERENCE_KEY = "unexpected_reference_key", InvalidInput, "A reference-key identity is not one projected field of the selected model";
    UNEXPECTED_ROLE_EVIDENCE = "unexpected_role_evidence", InvalidInput, "Unexpected role evidence";
    UNEXPECTED_YAML_COLLECTION_END = "unexpected_yaml_collection_end", InvalidContract, "unexpected YAML collection closing event";
    UNEXPECTED_YAML_END = "unexpected_yaml_end", InvalidContract, "unexpected end of YAML structure";
    UNKNOWN_ANNOTATION_VALUE_DOMAIN = "unknown_annotation_value_domain", InvalidContract, "annotation subject has no resolvable attribute value domain";
    // Several sites use this code with different texts.
    UNKNOWN_BINDING = "unknown_binding", InvalidPlan, "Unknown binding";
    UNKNOWN_CONCRETE_TYPE = "unknown_concrete_type", Integrity, "The concrete type is not one of the model's subtypes";
    UNKNOWN_DECLARED_DESCRIPTOR = "unknown_declared_descriptor", InvalidPlan, "named row annotation references unregistered descriptor";
    // Several sites use this code with different texts.
    UNKNOWN_DESCRIPTOR = "unknown_descriptor", InvalidPlan, "Unknown descriptor";
    UNKNOWN_ENUM_VALUE = "unknown_enum_value", InvalidInput, "The value is not an accepted spelling of its enum";
    // Several sites use this code with different texts.
    UNKNOWN_FIELD = "unknown_field", InvalidPlan, "Unknown field";
    UNKNOWN_FIELD_OWNER = "unknown_field_owner", InvalidPlan, "The field owner is not registered in this session";
    UNKNOWN_GENERATED_DESCRIPTOR_PLAYER = "unknown_generated_descriptor_player", InvalidContract, "generated playing descriptor names an undeclared player";
    UNKNOWN_GENERATED_DESCRIPTOR_TYPE = "unknown_generated_descriptor_type", InvalidContract, "generated descriptor references an undeclared or wrong-kind type";
    UNKNOWN_HYDRATED_ATTRIBUTE = "unknown_hydrated_attribute", ResultDecode, "hydrated attribute is not registered on its concrete descriptor";
    // Several sites use this code with different texts.
    UNKNOWN_HYDRATED_DESCRIPTOR = "unknown_hydrated_descriptor", ResultDecode, "Unknown hydrated descriptor";
    UNKNOWN_LINT_CODE = "unknown_lint_code", InvalidInput, "the code names no lint";
    UNKNOWN_MODEL_IDENTITY = "unknown_model_identity", Integrity, "A hydrated model is not installed";
    UNKNOWN_NAMED_TIMEZONE = "unknown_named_timezone", InvalidContract, "named timezone is not present in the pinned IANA database";
    // Several sites use this code with different texts.
    UNKNOWN_PROJECTED_FUNCTION = "unknown_projected_function", InvalidPlan, "Unknown projected function";
    UNKNOWN_PROJECTION_TYPE_REFERENCE = "unknown_projection_type_reference", InvalidContract, "function signature references an unknown projected type";
    UNKNOWN_PROVIDER_BINDING = "unknown_provider_binding", ResultDecode, "provider solution contains an unknown binding";
    // Several sites use this code with different texts.
    UNKNOWN_ROLE = "unknown_role", InvalidPlan, "Unknown role";
    UNKNOWN_SCHEMA_DOCUMENT_KEY = "unknown_schema_document_key", InvalidContract, "unknown schema key";
    UNKNOWN_SCHEMA_FACT_REFERENCE = "unknown_schema_fact_reference", InvalidContract, "schema fact references a declaration that does not exist";
    // Several sites use this code with different texts.
    UNKNOWN_SCHEMA_PLAYER = "unknown_schema_player", InvalidContract, "Unknown schema player";
    // Several sites use this code with different texts.
    UNKNOWN_SCHEMA_RELATION = "unknown_schema_relation", InvalidContract, "Unknown schema relation";
    UNKNOWN_SCHEMA_SET_KEY = "unknown_schema_set_key", InvalidContract, "schema-set manifest key is not supported in V1";
    UNKNOWN_SCHEMA_VALUE_TYPE = "unknown_schema_value_type", InvalidContract, "value type must use a canonical TypeQL value-type token";
    UNKNOWN_TYPE_NAME_OVERRIDE = "unknown_type_name_override", InvalidContract, "type-name override refers to unknown type";
    UNKNOWN_TYPEQL_ATTRIBUTE = "unknown_typeql_attribute", InvalidContract, "An owned attribute names no declared TypeQL attribute";
    UNKNOWN_TYPEQL_PARENT = "unknown_typeql_parent", InvalidContract, "A TypeQL parent names no declared type";
    UNKNOWN_TYPEQL_TYPE = "unknown_typeql_type", InvalidContract, "TypeQL declaration has no inferred type identity";
    UNMAPPED_MODEL_EXECUTION_DIAGNOSTIC = "unmapped_model_execution_diagnostic", ResultDecode, "model execution emitted a diagnostic without a released compatibility mapping";
    UNORDERED_TYPE_NAME_OVERRIDES = "unordered_type_name_overrides", InvalidContract, "type-name overrides must be sorted by canonical type identity";
    UNSAFE_LITERAL = "unsafe_literal", InvalidPlan, "literal contains a non-finite number or malformed canonical temporal/decimal value";
    UNSIGNED_INTEGER_OUT_OF_RANGE = "unsigned_integer_out_of_range", InvalidInput, "An integer argument is negative or beyond the u64 range";
    UNSTABLE_PROVIDER_ORDER = "unstable_provider_order", ResultDecode, "provider solutions violate the validator-derived stable order";
    // Several sites use this code with different texts.
    UNSUPPORTED_BINDING_PROJECTION_TARGET = "unsupported_binding_projection_target", InvalidContract, "Unsupported binding projection target";
    UNSUPPORTED_C_NAMING_POLICY = "unsupported_c_naming_policy", InvalidContract, "C projection does not recognize the configured naming policy";
    UNSUPPORTED_CANONICALIZATION_VERSION = "unsupported_canonicalization_version", InvalidContract, "canonicalization version is not supported";
    UNSUPPORTED_CODEC_VERSION = "unsupported_codec_version", InvalidContract, "canonical codec version is not supported";
    UNSUPPORTED_COLLECTION_SLOT = "unsupported_collection_slot", InvalidPlan, "selected-row execution does not support collected output slots";
    UNSUPPORTED_DIAGNOSTIC_VERSION = "unsupported_diagnostic_version", InvalidPlan, "match-request diagnostic version is not supported";
    UNSUPPORTED_FORMAT_VERSION = "unsupported_format_version", InvalidContract, "contract format version is not supported";
    UNSUPPORTED_FUNCTION_METADATA_MIGRATION = "unsupported_function_metadata_migration", InvalidContract, "standalone function metadata changes are unsupported; remove the function in one migration and add it in the next";
    UNSUPPORTED_FUNCTION_MIGRATION = "unsupported_function_migration", Integrity, "function body replacement is unsupported; remove the function in one migration and add it in the next";
    UNSUPPORTED_GENERATED_DESCRIPTOR_ANNOTATION = "unsupported_generated_descriptor_annotation", UnsupportedCapability, "generated descriptor snapshots cannot encode this direct annotation subject or value";
    UNSUPPORTED_GENERATED_DESCRIPTOR_COLLECTION_MODE = "unsupported_generated_descriptor_collection_mode", UnsupportedCapability, "generated descriptor v1 cannot encode ordered ownerships";
    UNSUPPORTED_GENERATED_DESCRIPTOR_CONSTRUCT = "unsupported_generated_descriptor_construct", UnsupportedCapability, "generated descriptor input contains a construct outside the overlap grammar";
    UNSUPPORTED_GENERATED_DESCRIPTOR_FACT = "unsupported_generated_descriptor_fact", UnsupportedCapability, "generated descriptor snapshots do not encode functions or structs";
    UNSUPPORTED_GENERATED_DESCRIPTOR_FORMAT = "unsupported_generated_descriptor_format", InvalidContract, "generated descriptor input uses an unsupported format";
    UNSUPPORTED_GENERATED_DESCRIPTOR_MULTIPLE_INHERITANCE = "unsupported_generated_descriptor_multiple_inheritance", UnsupportedCapability, "generated descriptor snapshots require one direct parent per type";
    UNSUPPORTED_MANAGED_SCOPE_PROFILE = "unsupported_managed_scope_profile", UnsupportedCapability, "managed scope profile is not present in the frozen registry";
    // Several sites use this code with different texts.
    UNSUPPORTED_MANAGER_FILTER = "unsupported_manager_filter", InvalidInput, "Unsupported manager filter";
    UNSUPPORTED_MIGRATION_FORMAT = "unsupported_migration_format", InvalidContract, "canonical migration format is not supported";
    UNSUPPORTED_MIGRATION_HISTORY_BUNDLE_FORMAT = "unsupported_migration_history_bundle_format", InvalidContract, "migration history bundle format is not supported";
    UNSUPPORTED_PATCH_FORMAT_VERSION = "unsupported_patch_format_version", InvalidContract, "schema patch format version is not supported";
    UNSUPPORTED_PROJECTED_ARCHIVE_FORMAT = "unsupported_projected_archive_format", InvalidContract, "projected archive format is not supported";
    UNSUPPORTED_PROJECTED_RECORD_FORMAT = "unsupported_projected_record_format", InvalidContract, "projected record format is not supported";
    UNSUPPORTED_RANGE_ANNOTATION_DOMAIN = "unsupported_range_annotation_domain", InvalidContract, "range annotations require an ordered scalar domain";
    UNSUPPORTED_REGEX_ESCAPED_QUOTE = "unsupported_regex_escaped_quote", InvalidContract, "supported TypeDB lines export a regex with an odd backslash before a double quote as an invalid literal, preventing post-commit observation; write the quote without the redundant backslash (a double quote needs no escape in a regex)";
    // Several sites use this code with different texts.
    UNSUPPORTED_REQUEST_VERSION = "unsupported_request_version", InvalidPlan, "Unsupported request version";
    // Several sites use this code with different texts.
    UNSUPPORTED_REQUIRED_CAPABILITY = "unsupported_required_capability", UnsupportedCapability, "Unsupported required capability";
    UNSUPPORTED_ROOT_SUB_ANNOTATION = "unsupported_root_sub_annotation", InvalidContract, "annotations on built-in root sub declarations have no portable subject identity";
    UNSUPPORTED_RUST_CREATE_POLICY = "unsupported_rust_create_policy", InvalidContract, "Rust projection does not recognize the configured create policy";
    UNSUPPORTED_SCHEMA_DOCUMENT_FORMAT = "unsupported_schema_document_format", InvalidContract, "schema document format must be exactly";
    UNSUPPORTED_SCHEMA_GLOB_SYNTAX = "unsupported_schema_glob_syntax", InvalidContract, "schema source pattern uses syntax outside the portable glob grammar";
    // Several sites use this code with different texts.
    UNSUPPORTED_SCHEMA_SET_FORMAT = "unsupported_schema_set_format", UnsupportedCapability, "Unsupported schema set format";
    // Several sites use this code with different texts.
    UNSUPPORTED_SEMANTIC_PROFILE = "unsupported_semantic_profile", UnsupportedCapability, "Unsupported semantic profile";
    // Several sites use this code with different texts.
    UNSUPPORTED_STRUCT_MIGRATION = "unsupported_struct_migration", UnsupportedCapability, "Unsupported struct migration";
    UNSUPPORTED_TYPEQL_ALIAS = "unsupported_typeql_alias", InvalidContract, "TypeQL aliases require an explicit capability contract";
    UNSUPPORTED_TYPEQL_ANNOTATION = "unsupported_typeql_annotation", UnsupportedCapability, "TypeQL annotation has no portable V2 annotation identity";
    UNSUPPORTED_TYPEQL_FUNCTION_PARAMETER = "unsupported_typeql_function_parameter", InvalidContract, "A TypeQL function parameter is outside the portable fact contract";
    UNSUPPORTED_TYPEQL_FUNCTION_RETURN = "unsupported_typeql_function_return", InvalidContract, "A TypeQL function return is outside the portable fact contract";
    UNSUPPORTED_TYPEQL_KIND = "unsupported_typeql_kind", InvalidContract, "Unsupported typeql kind";
    UNSUPPORTED_TYPEQL_OWNS = "unsupported_typeql_owns", InvalidContract, "A TypeQL owns declaration is outside the portable fact contract";
    UNSUPPORTED_TYPEQL_RELATES = "unsupported_typeql_relates", InvalidContract, "A TypeQL relates declaration is outside the portable fact contract";
    UNSUPPORTED_TYPEQL_ROLE_SPECIALIZATION = "unsupported_typeql_role_specialization", InvalidContract, "A TypeQL role specialization is outside the portable fact contract";
    UNSUPPORTED_TYPEQL_STRUCT_ANNOTATION = "unsupported_typeql_struct_annotation", InvalidContract, "struct annotations are not part of the portable V2 fact contract";
    UNSUPPORTED_TYPEQL_STRUCT_FIELD = "unsupported_typeql_struct_field", InvalidContract, "Unsupported typeql struct field";
    UNSUPPORTED_TYPEQL_STRUCT_FIELD_ANNOTATION = "unsupported_typeql_struct_field_annotation", InvalidContract, "struct field annotations are not live-pinned for the portable contract";
    UNSUPPORTED_TYPEQL_STRUCT_LITERAL = "unsupported_typeql_struct_literal", UnsupportedCapability, "Struct literals are not canonical scalar values";
    UNSUPPORTED_TYPEQL_VALUE_TYPE = "unsupported_typeql_value_type", InvalidContract, "A TypeQL value type is outside the portable fact contract";
    UNSUPPORTED_VALUES_BACKSLASH = "unsupported_values_backslash", InvalidContract, "TypeDB cannot losslessly export a string @values entry containing a backslash";
    UNTERMINATED_YAML_MAPPING = "unterminated_yaml_mapping", InvalidContract, "YAML mapping has no closing event";
    UNTERMINATED_YAML_SEQUENCE = "unterminated_yaml_sequence", InvalidContract, "YAML sequence has no closing event";
    V1_DUPLICATE_DEFINITION = "v1_duplicate_definition", InvalidContract, "V1 duplicate definition";
    V2_DECLARED_REJECTED = "v2_declared_rejected", InvalidContract, "V2 declared rejected";
    V2_SCHEMA_REJECTED = "v2_schema_rejected", InvalidContract, "V2 schema rejected";
    VALIDATION_FAILED = "validation_failed", InvalidInput, "Validation failed";
    // Several sites use this code with different texts.
    VALUES_ANNOTATION_MEMBER_LIMIT_EXCEEDED = "values_annotation_member_limit_exceeded", ResourceLimit, "Values annotation member limit exceeded";
    VALUES_CONSTRAINT_VIOLATION = "values_constraint_violation", InvalidInput, "The canonical scalar is absent from the projected allowed values";
    VALUES_VIOLATION = "values_violation", InvalidInput, "Values violation";
    WINDOW_OVERFLOW = "window_overflow", InvalidPlan, "window offset plus limit exceeds the canonical unsigned range";
    WORKSPACE_ADOPTED_GENESIS_NOT_REGULAR = "workspace_adopted_genesis_not_regular", Integrity, "adopted-genesis artifact must be a regular file";
    WORKSPACE_ADOPTED_GENESIS_NOT_UTF8 = "workspace_adopted_genesis_not_utf8", InvalidContract, "adopted-genesis artifact is not valid UTF-8";
    WORKSPACE_ADOPTED_GENESIS_OVERSIZED = "workspace_adopted_genesis_oversized", ResourceLimit, "adopted-genesis artifact exceeds the schema byte ceiling";
    // Several sites use this code with different texts.
    WORKSPACE_ADOPTED_GENESIS_UNREADABLE = "workspace_adopted_genesis_unreadable", Integrity, "Workspace adopted genesis unreadable";
    WORKSPACE_BACKFILL_INTENT_BATCH_ROWS = "workspace_backfill_intent_batch_rows", InvalidInput, "Workspace backfill intent batch rows";
    WORKSPACE_BACKFILL_INTENT_BYTE_LIMIT = "workspace_backfill_intent_byte_limit", ResourceLimit, "backfill intent exceeds the common source-byte ceiling";
    WORKSPACE_BACKFILL_INTENT_DUPLICATE_FIELD = "workspace_backfill_intent_duplicate_field", InvalidInput, "Workspace backfill intent duplicate field";
    WORKSPACE_BACKFILL_INTENT_EXPECTED_MAPPING = "workspace_backfill_intent_expected_mapping", InvalidInput, "Workspace backfill intent expected mapping";
    WORKSPACE_BACKFILL_INTENT_EXPECTED_SCALAR = "workspace_backfill_intent_expected_scalar", InvalidInput, "Workspace backfill intent expected scalar";
    WORKSPACE_BACKFILL_INTENT_FORMAT = "workspace_backfill_intent_format", InvalidInput, "Workspace backfill intent format";
    WORKSPACE_BACKFILL_INTENT_HISTORICAL_FORMAT = "workspace_backfill_intent_historical_format", InvalidContract, "format 1 is historical only; author format 2 with explicit mode isa or isa!";
    WORKSPACE_BACKFILL_INTENT_INVALID_UTF8 = "workspace_backfill_intent_invalid_utf8", InvalidContract, "backfill intent must be UTF-8 YAML";
    WORKSPACE_BACKFILL_INTENT_MISSING_FIELD = "workspace_backfill_intent_missing_field", InvalidInput, "Workspace backfill intent missing field";
    WORKSPACE_BACKFILL_INTENT_MODE_REQUIRED = "workspace_backfill_intent_mode_required", InvalidContract, "copy-attribute requires explicit mode isa or isa!";
    WORKSPACE_BACKFILL_INTENT_NON_UTF8_NAME = "workspace_backfill_intent_non_utf8_name", InvalidContract, "backfill intent filename must be UTF-8";
    WORKSPACE_BACKFILL_INTENT_OWNER_KIND = "workspace_backfill_intent_owner_kind", InvalidInput, "Workspace backfill intent owner kind";
    WORKSPACE_BACKFILL_INTENT_PATH_NOT_CONFINED = "workspace_backfill_intent_path_not_confined", InvalidContract, "backfill intent must be a portable direct-child filename";
    WORKSPACE_BACKFILL_INTENT_REVERSE = "workspace_backfill_intent_reverse", InvalidInput, "Workspace backfill intent reverse";
    WORKSPACE_BACKFILL_INTENT_UNKNOWN_FIELD = "workspace_backfill_intent_unknown_field", InvalidInput, "Workspace backfill intent unknown field";
    // Several sites use this code with different texts.
    WORKSPACE_BACKFILL_INTENT_UNREADABLE = "workspace_backfill_intent_unreadable", Integrity, "Workspace backfill intent unreadable";
    WORKSPACE_DATA_INTENT_BYTE_LIMIT = "workspace_data_intent_byte_limit", InvalidContract, "A migration data intent file exceeds its byte limit";
    WORKSPACE_DATA_INTENT_DUPLICATE_FIELD = "workspace_data_intent_duplicate_field", InvalidContract, "A migration data intent repeats a field";
    WORKSPACE_DATA_INTENT_EXPECTED_MAPPING = "workspace_data_intent_expected_mapping", InvalidContract, "A migration data intent field must be a mapping";
    WORKSPACE_DATA_INTENT_EXPECTED_SCALAR = "workspace_data_intent_expected_scalar", InvalidContract, "A migration data intent field must be a scalar";
    WORKSPACE_DATA_INTENT_FILE_UNREADABLE = "workspace_data_intent_file_unreadable", InvalidContract, "A migration data intent file cannot be read";
    WORKSPACE_DATA_INTENT_FORMAT = "workspace_data_intent_format", InvalidContract, "A migration data intent has an unsupported format";
    WORKSPACE_DATA_INTENT_MISSING_FIELD = "workspace_data_intent_missing_field", InvalidContract, "A migration data intent lacks a required field";
    WORKSPACE_DATA_INTENT_NON_UTF8 = "workspace_data_intent_non_utf8", InvalidContract, "data intent filename must be UTF-8";
    WORKSPACE_DATA_INTENT_PATH_NOT_CONFINED = "workspace_data_intent_path_not_confined", InvalidContract, "A migration data intent path leaves its workspace";
    WORKSPACE_DATA_INTENT_PROGRAM_ARITY = "workspace_data_intent_program_arity", InvalidContract, "A migration data intent program has the wrong number of steps";
    WORKSPACE_DATA_INTENT_UNKNOWN_FIELD = "workspace_data_intent_unknown_field", InvalidContract, "A migration data intent has an unknown field";
    WORKSPACE_DATA_INTENT_UTF8 = "workspace_data_intent_utf8", InvalidContract, "A migration data intent file is not UTF-8";
    WORKSPACE_FILE_CHANGED_DURING_CAPTURE = "workspace_file_changed_during_capture", Integrity, "Workspace file changed during capture";
    WORKSPACE_FILE_CHANGED_DURING_VALIDATION = "workspace_file_changed_during_validation", Integrity, "Workspace file changed during validation";
    WORKSPACE_FILE_METADATA_FAILED = "workspace_file_metadata_failed", InvalidContract, "Workspace file metadata failed";
    WORKSPACE_FILE_OBSERVATION_UNAVAILABLE = "workspace_file_observation_unavailable", InvalidContract, "Workspace file observation unavailable";
    WORKSPACE_FILE_READ_FAILED = "workspace_file_read_failed", InvalidContract, "Workspace file read failed";
    WORKSPACE_GENERATED_MIGRATION_STALE = "workspace_generated_migration_stale", Integrity, "generated migration no longer matches this workspace directory authority";
    WORKSPACE_MIGRATION_PLAN_MISSING_MANIFEST = "workspace_migration_plan_missing_manifest", Integrity, "planned identity has no verified manifest";
    WORKSPACE_MIGRATION_PREVIEW_MISMATCH = "workspace_migration_preview_mismatch", Integrity, "derived migration preview is missing, unreadable, or differs from verified history (renderer changed or file edited)";
    WORKSPACE_MIGRATION_PREVIEW_PUBLISH_FAILED = "workspace_migration_preview_publish_failed", Integrity, "The migration preview could not be published";
    WORKSPACE_MIGRATION_REBASE_REMOVE_FAILED = "workspace_migration_rebase_remove_failed", InvalidContract, "a rebased branch file could not be removed";
    WORKSPACE_MIGRATION_UNBUNDLE_ADOPTED_HISTORY = "workspace_migration_unbundle_adopted_history", InvalidContract, "the bundled history starts at a legacy-frontier bridge; its adopted genesis cannot be recovered from a bundle";
    WORKSPACE_MIGRATION_UNBUNDLE_DIRECTORY_NOT_EMPTY = "workspace_migration_unbundle_directory_not_empty", InvalidContract, "migration unbundle writes only into an empty migration directory";
    WORKSPACE_MIGRATION_UNBUNDLE_DIRECTORY_UNREADABLE = "workspace_migration_unbundle_directory_unreadable", InvalidContract, "The migration directory cannot be listed";
    WORKSPACE_PATH_CANONICALIZATION_UNAVAILABLE = "workspace_path_canonicalization_unavailable", InvalidContract, "Workspace path canonicalization unavailable";
    WORKSPACE_PATH_CANONICALIZE_FAILED = "workspace_path_canonicalize_failed", InvalidContract, "Workspace path canonicalize failed";
    WORKSPACE_PATH_IS_NOT_A_FILE = "workspace_path_is_not_a_file", InvalidInput, "Workspace path is not a file";
    WORKSPACE_ROOT_AUTHORITY_MISMATCH = "workspace_root_authority_mismatch", Integrity, "Workspace root authority mismatch";
    WORKSPACE_ROOT_AUTHORITY_UNAVAILABLE = "workspace_root_authority_unavailable", InvalidContract, "Workspace root authority unavailable";
    WORKSPACE_TLS_ENVIRONMENT_UNKNOWN = "workspace_tls_environment_unknown", InvalidInput, "Workspace tls environment unknown";
    WORKSPACE_TLS_ROOT_CA_AUTHORITY_MISMATCH = "workspace_tls_root_ca_authority_mismatch", Integrity, "Workspace tls root ca authority mismatch";
    WRITE_PLAN_AUTHORITY_UNAVAILABLE = "write_plan_authority_unavailable", Integrity, "the installed projection cannot form write-plan schema authority";
    // Several sites use this code with different texts.
    WRITE_PLAN_AUTHORITY_UNVERIFIED = "write_plan_authority_unverified", InvalidInput, "Write plan authority unverified";
    WRITE_PLAN_INVALID = "write_plan_invalid", Integrity, "The projected write cannot be built as a validated plan";
    WRITE_POLICY_REFUSED = "write_policy_refused", InvalidPlan, "The write policy refused the plan";
    WRONG_ATTRIBUTE_KIND = "wrong_attribute_kind", InvalidInput, "Canonical scalar validation requires an attribute type";
    WRONG_CONCRETE_MODEL_TYPE = "wrong_concrete_model_type", InvalidInput, "Wrong concrete model type";
    // Several sites use this code with different texts.
    WRONG_CONCRETE_STRUCT_TYPE = "wrong_concrete_struct_type", Integrity, "The struct value has another concrete struct type";
    WRONG_CONCRETE_TYPE = "wrong_concrete_type", Integrity, "A provider row has the wrong exact concrete type";
    WRONG_GROUP_SCALAR_DOMAIN = "wrong_group_scalar_domain", Integrity, "A group key does not have the field's scalar domain";
    WRONG_MODEL_IDENTITY = "wrong_model_identity", InvalidInput, "The generated and requested model identities differ";
    WRONG_MODEL_KIND = "wrong_model_kind", InvalidInput, "Wrong model kind";
    WRONG_PLAYER_KIND = "wrong_player_kind", InvalidInput, "The selected player is not an entity or relation";
    WRONG_RESULT_SHAPE = "wrong_result_shape", ResultDecode, "provider reduction value does not fit its requested reducer";
    WRONG_SCALAR_DOMAIN = "wrong_scalar_domain", InvalidInput, "A value does not have the field's scalar domain";
    WRONG_STRUCT_MEMBER_COUNT = "wrong_struct_member_count", Integrity, "The struct value has the wrong number of members";
    WRONG_THING_KIND = "wrong_thing_kind", InvalidInput, "Projected model values require an entity or relation type";
    YAML_ALIAS_NOT_SUPPORTED = "yaml_alias_not_supported", InvalidContract, "YAML aliases are not supported by schema documents";
    YAML_ANCHOR_NOT_SUPPORTED = "yaml_anchor_not_supported", InvalidContract, "YAML anchors are not supported by schema documents";
    YAML_DIRECTIVE_NOT_SUPPORTED = "yaml_directive_not_supported", InvalidContract, "YAML directives are not supported by schema documents";
    YAML_EVENT_NOT_SUPPORTED = "yaml_event_not_supported", InvalidContract, "the YAML source contains a construct schema documents do not support";
    YAML_MERGE_KEY_NOT_SUPPORTED = "yaml_merge_key_not_supported", InvalidContract, "YAML merge keys are not supported by schema documents";
    YAML_ROOT_NOT_MAPPING = "yaml_root_not_mapping", InvalidContract, "the schema document root must be a mapping";
    // Several sites use this code with different texts.
    YAML_SOURCE_SPAN_UNAVAILABLE = "yaml_source_span_unavailable", Integrity, "Yaml source span unavailable";
    YAML_TAG_NOT_SUPPORTED = "yaml_tag_not_supported", InvalidContract, "YAML tags are not supported by schema documents";
    ZERO_LIMIT = "zero_limit", InvalidPlan, "Row fetches require a nonzero limit";
    ZERO_WINDOW_LIMIT = "zero_window_limit", InvalidPlan, "row and page limits must be positive";
}
