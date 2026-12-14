#include <stddef.h>
#include <stdint.h>

#include <typebridge/type_bridge.h>

#ifdef __cplusplus
#define ABI_ASSERT(value, message) static_assert(value, message)
#define ABI_ALIGNOF(type) alignof(type)
#else
#define ABI_ASSERT(value, message) _Static_assert(value, message)
#define ABI_ALIGNOF(type) _Alignof(type)
#endif

#ifndef __cplusplus
/* Each recording literal accepts one host representation and returns a
 * distinct operand type, including the six domains that share a byte view. */
#define CHECK_LITERAL(name, host, other) \
    ABI_ASSERT(_Generic(&tb_##name, tb_##name##_t (*)(host): 1, default: 0), #name " host type"); \
    ABI_ASSERT(_Generic(&tb_##name, tb_##other##_t (*)(host): 0, default: 1), #name " operand domain")
CHECK_LITERAL(string, type_bridge_byte_view_t, date);
CHECK_LITERAL(integer_64, int64_t, bool);
CHECK_LITERAL(double_64, double, decimal);
CHECK_LITERAL(decimal, type_bridge_byte_view_t, string);
CHECK_LITERAL(bool, uint8_t, integer_64);
CHECK_LITERAL(date, type_bridge_byte_view_t, datetime);
CHECK_LITERAL(datetime, type_bridge_byte_view_t, datetime_tz);
CHECK_LITERAL(datetime_tz, type_bridge_byte_view_t, datetime);
CHECK_LITERAL(duration, type_bridge_byte_view_t, string);
CHECK_LITERAL(vector, type_bridge_float_view_t, string);
#undef CHECK_LITERAL
#endif

#if UINTPTR_MAX == UINT64_MAX
ABI_ASSERT(sizeof(type_bridge_migration_execution_options_v1_t) == 48u, "migration options size");
ABI_ASSERT(ABI_ALIGNOF(type_bridge_migration_execution_options_v1_t) == 8u, "migration options alignment");
ABI_ASSERT(sizeof(type_bridge_projected_codec_options_v1_t) == 72u, "codec options size");
ABI_ASSERT(ABI_ALIGNOF(type_bridge_projected_codec_options_v1_t) == 8u, "codec options alignment");
ABI_ASSERT(offsetof(type_bridge_projected_codec_options_v1_t, cancellation) == 64u, "codec cancellation offset");
/* A vector's floats travel as one borrowed view shaped like a byte view. */
ABI_ASSERT(sizeof(type_bridge_float_view_t) == sizeof(type_bridge_byte_view_t), "float view size");
ABI_ASSERT(offsetof(type_bridge_float_view_t, length) == offsetof(type_bridge_byte_view_t, length), "float view length offset");
#endif
ABI_ASSERT(TYPE_BRIDGE_VALUE_VECTOR == 12u, "vector value kind drifted");
ABI_ASSERT(TYPE_BRIDGE_PROJECTED_VALUE_VECTOR == 10, "vector projected kind drifted");

ABI_ASSERT(TYPE_BRIDGE_C_ABI_MAJOR == 3u, "ABI major drifted");
ABI_ASSERT(TYPE_BRIDGE_C_ABI_MINOR == 0u, "C ABI is no longer supported");
ABI_ASSERT(TYPE_BRIDGE_DATABASE_CONFIG_VERSION == 2u,
                    "database config version drifted");
ABI_ASSERT(TYPE_BRIDGE_DATABASE_CUSTOM_ROOT_CA_BYTES_MAX == 1048576u,
                    "custom-root ceiling drifted");
ABI_ASSERT(TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA == 2u,
                    "custom-root TLS tag drifted");
ABI_ASSERT(TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH_BUILDER == 34,
                    "batch-builder input tag drifted");
ABI_ASSERT(TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH == 35,
                    "batch input tag drifted");
ABI_ASSERT(TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH_RESULT == 36,
                    "batch-result input tag drifted");
ABI_ASSERT(sizeof(type_bridge_query_execution_limits_v1_t) == 104u,
                    "nested limits layout drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, struct_size) == 0u,
                    "config struct_size offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, version) == 4u,
                    "config version offset drifted");

#if UINTPTR_MAX == UINT64_MAX
ABI_ASSERT(sizeof(type_bridge_database_config_t) == 336u,
                    "LP64/LLP64 config size drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, address) == 8u,
                    "LP64/LLP64 address offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, database) == 24u,
                    "LP64/LLP64 database offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, username) == 40u,
                    "LP64/LLP64 username offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, password) == 56u,
                    "LP64/LLP64 password offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, http_port) == 72u,
                    "LP64/LLP64 http_port offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, tls_mode) == 76u,
                    "LP64/LLP64 tls_mode offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, custom_root_ca_pem) == 80u,
                    "LP64/LLP64 custom-root offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, connection_limits) == 96u,
                    "LP64/LLP64 connection limits offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, answer_limits) == 200u,
                    "LP64/LLP64 answer limits offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, reserved) == 304u,
                    "LP64/LLP64 reserved offset drifted");
#elif UINTPTR_MAX == UINT32_MAX
ABI_ASSERT(sizeof(type_bridge_database_config_t) == 296u,
                    "ILP32 config size drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, address) == 8u,
                    "ILP32 address offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, database) == 16u,
                    "ILP32 database offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, username) == 24u,
                    "ILP32 username offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, password) == 32u,
                    "ILP32 password offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, http_port) == 40u,
                    "ILP32 http_port offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, tls_mode) == 44u,
                    "ILP32 tls_mode offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, custom_root_ca_pem) == 48u,
                    "ILP32 custom-root offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, connection_limits) == 56u,
                    "ILP32 connection limits offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, answer_limits) == 160u,
                    "ILP32 answer limits offset drifted");
ABI_ASSERT(offsetof(type_bridge_database_config_t, reserved) == 264u,
                    "ILP32 reserved offset drifted");
#else
#error "C ABI supports only frozen 32-bit and 64-bit pointer layouts"
#endif

typedef type_bridge_status_t (TYPE_BRIDGE_CALL *schema_open_fn)(
    const type_bridge_schema_package_descriptor_v1_t *,
    type_bridge_schema_package_t **, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *schema_chunked_open_fn)(
    const type_bridge_schema_package_chunked_descriptor_v1_t *,
    type_bridge_schema_package_t **, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *config_validate_fn)(
    const type_bridge_database_config_t *,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *database_open_fn)(
    const type_bridge_runtime_t *, const type_bridge_schema_package_t *,
    const type_bridge_database_config_t *,
    const type_bridge_cancellation_t *, type_bridge_database_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *database_query_limits_open_fn)(
    const type_bridge_runtime_t *, const type_bridge_schema_package_t *,
    const type_bridge_database_config_t *,
    const type_bridge_query_limit_override_v1_t *, size_t,
    const type_bridge_cancellation_t *, type_bridge_database_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *proxy_query_limits_open_fn)(
    const type_bridge_schema_package_t *,
    const type_bridge_proxy_connection_options_v1_t *,
    const type_bridge_query_limit_override_v1_t *, size_t,
    const type_bridge_cancellation_t *, type_bridge_proxy_connection_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *proxy_authority_fn)(
    const type_bridge_proxy_connection_t *, const type_bridge_cancellation_t *,
    type_bridge_canonical_bytes_t **, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *schema_authority_open_fn)(
    const uint8_t *, size_t, const uint8_t *, size_t,
    type_bridge_schema_authority_t **, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *schema_authority_view_fn)(
    const type_bridge_schema_authority_t *, type_bridge_byte_view_t *);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *schema_authority_close_fn)(
    type_bridge_schema_authority_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *package_view_fn)(
    const type_bridge_schema_package_t *, type_bridge_byte_view_t *);

typedef type_bridge_status_t (TYPE_BRIDGE_CALL *migration_register_fn)(const type_bridge_migration_catalog_t *, type_bridge_byte_view_t, type_bridge_migration_callback_t, type_bridge_migration_callback_t, void *, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *migration_raw_fn)(const type_bridge_write_transaction_t *, type_bridge_byte_view_t, type_bridge_raw_result_t **, type_bridge_execution_diagnostics_t **);

#define TAKE(type, symbol) do { type value = &symbol; (void)value; } while (0)

void type_bridge_abi_probe(void) {
  TAKE(schema_open_fn, type_bridge_schema_package_open);
  TAKE(schema_chunked_open_fn, type_bridge_schema_package_open_chunked);
  TAKE(config_validate_fn, type_bridge_database_config_validate);
  TAKE(database_open_fn, type_bridge_database_open);
  TAKE(database_query_limits_open_fn, type_bridge_database_open_with_query_limits);
  TAKE(proxy_query_limits_open_fn, type_bridge_proxy_connection_open_with_query_limits_v1);
  TAKE(migration_register_fn, type_bridge_migration_catalog_register);
  TAKE(migration_raw_fn, type_bridge_migration_transaction_execute_query);
  TAKE(proxy_authority_fn, type_bridge_proxy_connection_authority_fingerprint);
  TAKE(proxy_authority_fn, type_bridge_proxy_connection_schema_authority);
  TAKE(schema_authority_open_fn, type_bridge_schema_authority_open);
  TAKE(schema_authority_view_fn, type_bridge_schema_authority_fingerprint);
  TAKE(schema_authority_view_fn, type_bridge_schema_authority_declared_schema);
  TAKE(schema_authority_view_fn, type_bridge_schema_authority_bytes);
  TAKE(schema_authority_close_fn, type_bridge_schema_authority_close);
  TAKE(package_view_fn, type_bridge_schema_package_authority_fingerprint);
}
