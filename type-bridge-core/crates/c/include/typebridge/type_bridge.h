#ifndef TYPEBRIDGE_TYPE_BRIDGE_H
#define TYPEBRIDGE_TYPE_BRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#if defined(TYPE_BRIDGE_C_BUILDING)
#define TYPE_BRIDGE_API __declspec(dllexport)
#else
#define TYPE_BRIDGE_API __declspec(dllimport)
#endif
#define TYPE_BRIDGE_CALL __cdecl
#else
#define TYPE_BRIDGE_API __attribute__((visibility("default")))
#define TYPE_BRIDGE_CALL
#endif

#if defined(_MSC_VER)
#define TYPE_BRIDGE_DEPRECATED(msg) __declspec(deprecated(msg))
#elif defined(__GNUC__) || defined(__clang__)
#define TYPE_BRIDGE_DEPRECATED(msg) __attribute__((deprecated(msg)))
#else
#define TYPE_BRIDGE_DEPRECATED(msg)
#endif

/*
 * Native layout/behavior compatibility, independent from the TypeBridge
 * product version returned by type_bridge_runtime_version().
 */
#define TYPE_BRIDGE_C_ABI_MAJOR 3u
#define TYPE_BRIDGE_C_ABI_MINOR 0u
#define TYPE_BRIDGE_CHUNKED_BYTE_VIEW_VERSION 1u
#define TYPE_BRIDGE_PROJECTED_TOKEN_VERSION 1u

#ifdef __cplusplus
extern "C" {
#endif

typedef int32_t type_bridge_status_t;

#define TYPE_BRIDGE_STATUS_OK ((type_bridge_status_t)0)
#define TYPE_BRIDGE_STATUS_INVALID_ARGUMENT ((type_bridge_status_t)1)
#define TYPE_BRIDGE_STATUS_SCHEMA_PACKAGE_REJECTED ((type_bridge_status_t)2)
#define TYPE_BRIDGE_STATUS_UNSUPPORTED ((type_bridge_status_t)3)
#define TYPE_BRIDGE_STATUS_RESOURCE_LIMIT ((type_bridge_status_t)4)
#define TYPE_BRIDGE_STATUS_EXECUTION_FAILED ((type_bridge_status_t)5)
#define TYPE_BRIDGE_STATUS_CANCELLED ((type_bridge_status_t)6)
#define TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN ((type_bridge_status_t)7)
#define TYPE_BRIDGE_STATUS_IN_USE ((type_bridge_status_t)8)
/* A failed commit: REJECTED when the provider proves it did not commit,
 * CONFLICT when it lost a concurrent commit (a rejection that a rerun on a
 * fresh snapshot can fix), OUTCOME_UNKNOWN when it may have applied. Direct,
 * staged and proxy commits report all three. Raw errors carry no typed
 * failure, so a raw commit reports a lost race as REJECTED, never CONFLICT. */
#define TYPE_BRIDGE_STATUS_COMMIT_REJECTED ((type_bridge_status_t)9)
#define TYPE_BRIDGE_STATUS_COMMIT_CONFLICT ((type_bridge_status_t)10)
#define TYPE_BRIDGE_STATUS_PANIC ((type_bridge_status_t)255)

typedef struct type_bridge_byte_view {
  const uint8_t *data;
  size_t length;
} type_bridge_byte_view_t;

/* A vector value's 32-bit floats. Passed in, it is borrowed for the call
 * and copied (a plan literal: until the statement or condition that
 * consumes it); handed out, it lives as long as its owner (the projected
 * value, or the rows result of a cell or view). */
typedef struct type_bridge_float_view {
  const float *data;
  size_t length;
} type_bridge_float_view_t;

#define TYPE_BRIDGE_PROJECTED_TOKEN_MODEL 1u
#define TYPE_BRIDGE_PROJECTED_TOKEN_FIELD 2u
#define TYPE_BRIDGE_PROJECTED_TOKEN_ROLE 3u
#define TYPE_BRIDGE_PROJECTED_TOKEN_FUNCTION 4u

/*
 * Generated-only semantic token. Application code receives these constants
 * from a generated schema package; it must not construct or modify them.
 */
typedef struct type_bridge_projected_token_v1 {
  uint32_t struct_size;
  uint32_t version;
  uint32_t kind;
  uint32_t ordinal;
  uint8_t projection_digest[32];
  uint64_t reserved[4];
} type_bridge_projected_token_v1_t;

/*
 * Version-1 generated schema descriptor. All byte views are caller-owned,
 * immutable for the duration of open_v1, non-empty, and need not be NUL
 * terminated. Reserved words must be zero.
 */
typedef struct type_bridge_schema_package_descriptor_v1 {
  uint32_t struct_size;
  uint32_t abi_major;
  uint32_t abi_minor;
  type_bridge_byte_view_t schema_authority_json;
  type_bridge_byte_view_t declared_schema_json;
  type_bridge_byte_view_t runtime_projection_json;
  type_bridge_byte_view_t semantic_fingerprint_json;
  type_bridge_byte_view_t binding_fingerprint_json;
  type_bridge_byte_view_t managed_scope;
  type_bridge_byte_view_t semantic_profile;
  uint64_t reserved[4];
} type_bridge_schema_package_descriptor_v1_t;

/* Versioned bounded scatter view used by generated large schema packages. */
typedef struct type_bridge_chunked_byte_view_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_byte_view_t *chunks;
  size_t chunk_count;
  size_t total_length;
  uint64_t reserved[4];
} type_bridge_chunked_byte_view_v1_t;

typedef struct type_bridge_schema_package_chunked_descriptor_v1 {
  uint32_t struct_size;
  uint32_t abi_major;
  uint32_t abi_minor;
  uint32_t reserved0;
  type_bridge_chunked_byte_view_v1_t schema_authority_json;
  type_bridge_chunked_byte_view_v1_t declared_schema_json;
  type_bridge_chunked_byte_view_v1_t runtime_projection_json;
  type_bridge_chunked_byte_view_v1_t semantic_fingerprint_json;
  type_bridge_chunked_byte_view_v1_t binding_fingerprint_json;
  type_bridge_chunked_byte_view_v1_t managed_scope;
  type_bridge_chunked_byte_view_v1_t semantic_profile;
  uint64_t reserved[4];
} type_bridge_schema_package_chunked_descriptor_v1_t;

typedef struct type_bridge_schema_package type_bridge_schema_package_t;
typedef struct type_bridge_diagnostics type_bridge_diagnostics_t;
typedef struct type_bridge_execution_diagnostics
    type_bridge_execution_diagnostics_t;
typedef struct type_bridge_projected_value type_bridge_projected_value_t;
typedef struct type_bridge_projected_reference type_bridge_projected_reference_t;
typedef struct type_bridge_projected_create type_bridge_projected_create_t;
typedef struct type_bridge_projected_create_builder
    type_bridge_projected_create_builder_t;
typedef struct type_bridge_projected_thing type_bridge_projected_thing_t;
typedef struct type_bridge_iid type_bridge_iid_t;
#define TYPE_BRIDGE_GENERATED_INPUT_IID ((uint32_t)45)
typedef struct type_bridge_runtime type_bridge_runtime_t;
typedef struct type_bridge_database type_bridge_database_t;
typedef struct type_bridge_write_transaction type_bridge_write_transaction_t;
typedef struct type_bridge_raw_result type_bridge_raw_result_t;
typedef struct type_bridge_cancellation type_bridge_cancellation_t;

#define TYPE_BRIDGE_RUNTIME_CONFIG_VERSION 1u
#define TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN 1u
#define TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MAX 64u
#define TYPE_BRIDGE_DATABASE_ADDRESS_BYTES_MAX 4096u
#define TYPE_BRIDGE_DATABASE_NAME_BYTES_MAX 256u
#define TYPE_BRIDGE_DATABASE_USERNAME_BYTES_MAX 4096u
#define TYPE_BRIDGE_DATABASE_PASSWORD_BYTES_MAX 65536u
#define TYPE_BRIDGE_THING_IID_BYTES_MAX 258u
#define TYPE_BRIDGE_PROJECTED_CREATE_BUILDER_CHUNK_LEN_MAX 256u
#define TYPE_BRIDGE_TLS_DISABLED 0u
#define TYPE_BRIDGE_TLS_NATIVE_ROOTS 1u
#define TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_VERSION 1u
#define TYPE_BRIDGE_QUERY_DEFAULT_TIMEOUT_MILLISECONDS UINT64_C(60000)
#define TYPE_BRIDGE_QUERY_DEFAULT_ITEMS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_DEFAULT_BYTES UINT64_C(33554432)
#define TYPE_BRIDGE_QUERY_DEFAULT_GRAPH_NODES UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_DEFAULT_ATTRIBUTE_VALUES UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_DEFAULT_COLLECTION_MEMBERS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_DEFAULT_ROLE_PLAYERS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS 3u
/* ABI 1.7: the per-transport defaults. */
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_TIMEOUT_MILLISECONDS UINT64_C(60000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_ITEMS UINT64_C(100000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_BYTES UINT64_C(67108864)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_GRAPH_NODES UINT64_C(1000000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_ATTRIBUTE_VALUES UINT64_C(4000000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_COLLECTION_MEMBERS UINT64_C(1000000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_ROLE_PLAYERS UINT64_C(1000000)
#define TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_STATEMENTS 3u
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_TIMEOUT_MILLISECONDS UINT64_C(60000)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_ITEMS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_BYTES UINT64_C(33554432)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_GRAPH_NODES UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_ATTRIBUTE_VALUES UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_COLLECTION_MEMBERS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_ROLE_PLAYERS UINT64_C(65536)
#define TYPE_BRIDGE_QUERY_PROXY_DEFAULT_STATEMENTS 3u
/*
 * A `statements` value that leaves the statement ceiling unset, as an
 * omitted ceiling does in the other SDKs: a typed read or write may send the
 * statements its program needs (at least TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS),
 * and a user-authored plan runs under TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS.
 * Zero stays a zero ceiling.
 */
#define TYPE_BRIDGE_QUERY_STATEMENTS_UNSET UINT32_C(0xFFFFFFFF)

/*
 * ABI 1.7: one named override of a canonical query limit. `name` is
 * `name_length` bytes of UTF-8, not NUL-terminated, spelling one stable limit
 * name such as "canonical_bytes" or "boolean_terms". A limit that is not named
 * keeps its canonical default.
 */
typedef struct type_bridge_query_limit_override_v1 {
  const uint8_t *name;
  size_t name_length;
  uint64_t value;
} type_bridge_query_limit_override_v1_t;

typedef struct type_bridge_query_execution_limits_v1 {
  uint32_t struct_size;
  uint32_t version;
  /* Per-call timeout; zero or negative means no execution deadline. */
  int64_t timeout_milliseconds;
  uint64_t items;
  uint64_t bytes;
  uint64_t graph_nodes;
  uint64_t attribute_values;
  uint64_t collection_members;
  uint64_t role_players;
  uint32_t statements;
  /* 0 disables collection, 1 collects phases without a subscriber. */
  uint32_t collect_phase_timestamps;
  uint64_t reserved[4];
} type_bridge_query_execution_limits_v1_t;

/*
 * NULL execution limits select the defaults of their transport: a direct
 * database, transaction, or call takes TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_*,
 * a proxy connection or remote context TYPE_BRIDGE_QUERY_PROXY_DEFAULT_*
 * (what one remote envelope carries). TYPE_BRIDGE_QUERY_DEFAULT_* and this
 * initializer keep their 2.2 values, which are the proxy defaults, except
 * that the initializer leaves the statement ceiling unset
 * (TYPE_BRIDGE_QUERY_STATEMENTS_UNSET). A non-NULL descriptor's values are
 * kept as given, never clamped: a dimension may tighten or raise its
 * default, and a value past its supported maximum (more than 4,096
 * statements, other than TYPE_BRIDGE_QUERY_STATEMENTS_UNSET) is
 * refused. A connection's answer limits are a ceiling every call on it is
 * constrained by. Timeout zero or negative means no deadline; other zero
 * resource fields are actual zero ceilings, never requests for defaults.
 * Direct execution reports the shared statement-limit diagnostic before its
 * first provider statement. Remote preparation preserves zero through the
 * authenticated request when the executor advertises that capability.
 */
#define TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT                         \
  {                                                                            \
    (uint32_t)sizeof(type_bridge_query_execution_limits_v1_t),                 \
        TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_VERSION,                            \
        TYPE_BRIDGE_QUERY_DEFAULT_TIMEOUT_MILLISECONDS,                        \
        TYPE_BRIDGE_QUERY_DEFAULT_ITEMS,                                       \
        TYPE_BRIDGE_QUERY_DEFAULT_BYTES,                                       \
        TYPE_BRIDGE_QUERY_DEFAULT_GRAPH_NODES,                                 \
        TYPE_BRIDGE_QUERY_DEFAULT_ATTRIBUTE_VALUES,                            \
        TYPE_BRIDGE_QUERY_DEFAULT_COLLECTION_MEMBERS,                          \
        TYPE_BRIDGE_QUERY_DEFAULT_ROLE_PLAYERS,                                \
        TYPE_BRIDGE_QUERY_STATEMENTS_UNSET, 0u, {0u, 0u, 0u, 0u}              \
  }

typedef struct type_bridge_runtime_config_v1 {
  uint32_t struct_size;
  uint32_t version;
  uint32_t worker_threads;
  uint32_t reserved0;
  uint64_t reserved[4];
} type_bridge_runtime_config_v1_t;

typedef int32_t type_bridge_projected_value_kind_t;
#define TYPE_BRIDGE_PROJECTED_VALUE_STRING                                    \
  ((type_bridge_projected_value_kind_t)1)
#define TYPE_BRIDGE_PROJECTED_VALUE_INTEGER                                   \
  ((type_bridge_projected_value_kind_t)2)
#define TYPE_BRIDGE_PROJECTED_VALUE_DOUBLE                                    \
  ((type_bridge_projected_value_kind_t)3)
#define TYPE_BRIDGE_PROJECTED_VALUE_BOOLEAN                                   \
  ((type_bridge_projected_value_kind_t)4)
#define TYPE_BRIDGE_PROJECTED_VALUE_DATE                                      \
  ((type_bridge_projected_value_kind_t)5)
#define TYPE_BRIDGE_PROJECTED_VALUE_DATETIME                                  \
  ((type_bridge_projected_value_kind_t)6)
#define TYPE_BRIDGE_PROJECTED_VALUE_DATETIME_TZ                               \
  ((type_bridge_projected_value_kind_t)7)
#define TYPE_BRIDGE_PROJECTED_VALUE_DECIMAL                                   \
  ((type_bridge_projected_value_kind_t)8)
#define TYPE_BRIDGE_PROJECTED_VALUE_DURATION                                  \
  ((type_bridge_projected_value_kind_t)9)
#define TYPE_BRIDGE_PROJECTED_VALUE_VECTOR                                    \
  ((type_bridge_projected_value_kind_t)10)

#define TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION 1u
#define TYPE_BRIDGE_PROJECTED_COLLECTION_LEN_MAX 65536u
#define TYPE_BRIDGE_GENERATED_ALIAS_PREFLIGHT_VERSION 1u

typedef uint32_t type_bridge_generated_opaque_input_kind_t;
#define TYPE_BRIDGE_GENERATED_INPUT_BYTES                                     \
  ((type_bridge_generated_opaque_input_kind_t)1)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_TOKEN                           \
  ((type_bridge_generated_opaque_input_kind_t)2)
#define TYPE_BRIDGE_GENERATED_INPUT_SCHEMA_PACKAGE                            \
  ((type_bridge_generated_opaque_input_kind_t)3)
#define TYPE_BRIDGE_GENERATED_INPUT_RUNTIME                                   \
  ((type_bridge_generated_opaque_input_kind_t)4)
#define TYPE_BRIDGE_GENERATED_INPUT_DATABASE                                  \
  ((type_bridge_generated_opaque_input_kind_t)5)
#define TYPE_BRIDGE_GENERATED_INPUT_READ_TRANSACTION                          \
  ((type_bridge_generated_opaque_input_kind_t)6)
#define TYPE_BRIDGE_GENERATED_INPUT_WRITE_TRANSACTION                         \
  ((type_bridge_generated_opaque_input_kind_t)7)
#define TYPE_BRIDGE_GENERATED_INPUT_CANCELLATION                              \
  ((type_bridge_generated_opaque_input_kind_t)8)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_VALUE                           \
  ((type_bridge_generated_opaque_input_kind_t)9)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_REFERENCE                       \
  ((type_bridge_generated_opaque_input_kind_t)10)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_CREATE                          \
  ((type_bridge_generated_opaque_input_kind_t)11)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_THING                           \
  ((type_bridge_generated_opaque_input_kind_t)12)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_VALUE_POINTER_ARRAY             \
  ((type_bridge_generated_opaque_input_kind_t)13)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_REFERENCE_POINTER_ARRAY         \
  ((type_bridge_generated_opaque_input_kind_t)14)
#define TYPE_BRIDGE_GENERATED_INPUT_DIAGNOSTICS                               \
  ((type_bridge_generated_opaque_input_kind_t)15)
#define TYPE_BRIDGE_GENERATED_INPUT_EXECUTION_DIAGNOSTICS                     \
  ((type_bridge_generated_opaque_input_kind_t)16)
#define TYPE_BRIDGE_GENERATED_INPUT_CREATE_ARGS_GRAPH                         \
  ((type_bridge_generated_opaque_input_kind_t)17)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_SESSION                             \
  ((type_bridge_generated_opaque_input_kind_t)18)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_BINDING                             \
  ((type_bridge_generated_opaque_input_kind_t)19)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_FIELD                               \
  ((type_bridge_generated_opaque_input_kind_t)20)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_ROLE                                \
  ((type_bridge_generated_opaque_input_kind_t)21)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_PREDICATE                           \
  ((type_bridge_generated_opaque_input_kind_t)22)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_ORDER                               \
  ((type_bridge_generated_opaque_input_kind_t)23)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_SELECTION                           \
  ((type_bridge_generated_opaque_input_kind_t)24)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY                                     \
  ((type_bridge_generated_opaque_input_kind_t)25)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_TERMINAL                            \
  ((type_bridge_generated_opaque_input_kind_t)26)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_RESULT                              \
  ((type_bridge_generated_opaque_input_kind_t)27)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_REMOTE_CONTEXT                      \
  ((type_bridge_generated_opaque_input_kind_t)28)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_REMOTE_PENDING                      \
  ((type_bridge_generated_opaque_input_kind_t)29)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_REMOTE_CLAIM                        \
  ((type_bridge_generated_opaque_input_kind_t)30)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_FUNCTION                            \
  ((type_bridge_generated_opaque_input_kind_t)31)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_FUNCTION_VALUE                      \
  ((type_bridge_generated_opaque_input_kind_t)32)
#define TYPE_BRIDGE_GENERATED_INPUT_QUERY_FUNCTION_CALL                       \
  ((type_bridge_generated_opaque_input_kind_t)33)

#define TYPE_BRIDGE_GENERATED_CREATE_GRAPH_VERSION 1u
#define TYPE_BRIDGE_GENERATED_CREATE_MEMBER_COUNT_MAX 1020u
#define TYPE_BRIDGE_GENERATED_CREATE_HOSTED_OBJECT_BYTES_MAX 65535u

typedef uint32_t type_bridge_generated_create_member_kind_t;
#define TYPE_BRIDGE_GENERATED_CREATE_MEMBER_VALUE_SCALAR                      \
  ((type_bridge_generated_create_member_kind_t)1)
#define TYPE_BRIDGE_GENERATED_CREATE_MEMBER_VALUE_SEQUENCE                    \
  ((type_bridge_generated_create_member_kind_t)2)
#define TYPE_BRIDGE_GENERATED_CREATE_MEMBER_REFERENCE_SCALAR                  \
  ((type_bridge_generated_create_member_kind_t)3)
#define TYPE_BRIDGE_GENERATED_CREATE_MEMBER_REFERENCE_SEQUENCE                \
  ((type_bridge_generated_create_member_kind_t)4)

typedef struct type_bridge_generated_create_handle_chunk_v1
    type_bridge_generated_create_handle_chunk_v1_t;

struct type_bridge_generated_create_handle_chunk_v1 {
  size_t struct_size;
  uint32_t version;
  const void *const *values;
  size_t count;
  const type_bridge_generated_create_handle_chunk_v1_t *next;
  uint32_t reserved[4];
};

typedef struct type_bridge_generated_create_member_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_generated_create_member_kind_t kind;
  uint32_t reserved0;
  size_t args_offset;
  const type_bridge_projected_token_v1_t *token;
  uint64_t reserved[4];
} type_bridge_generated_create_member_v1_t;

typedef struct type_bridge_generated_create_args_graph_v1 {
  uint32_t struct_size;
  uint32_t version;
  const void *args;
  size_t args_size;
  const type_bridge_generated_create_member_v1_t *members;
  size_t member_count;
  uint64_t reserved[3];
} type_bridge_generated_create_args_graph_v1_t;

typedef struct type_bridge_generated_opaque_input_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_generated_opaque_input_kind_t kind;
  uint32_t reserved0;
  const void *pointer;
  size_t count;
  uint64_t reserved[4];
} type_bridge_generated_opaque_input_v1_t;

typedef struct type_bridge_generated_output_range_v1 {
  uint32_t struct_size;
  uint32_t version;
  void *pointer;
  size_t length;
  uint64_t reserved[4];
} type_bridge_generated_output_range_v1_t;

typedef struct type_bridge_projected_field_input_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_projected_token_v1_t *field;
  const type_bridge_projected_value_t *const *values;
  size_t value_count;
  uint64_t reserved[4];
} type_bridge_projected_field_input_v1_t;

typedef struct type_bridge_projected_role_input_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_projected_token_v1_t *role;
  const type_bridge_projected_reference_t *const *references;
  size_t reference_count;
  uint64_t reserved[4];
} type_bridge_projected_role_input_v1_t;

typedef struct type_bridge_projected_reference_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_projected_token_v1_t *model;
  type_bridge_byte_view_t iid;
  const type_bridge_projected_field_input_v1_t *keys;
  size_t key_count;
  uint64_t reserved[4];
} type_bridge_projected_reference_descriptor_v1_t;

typedef struct type_bridge_projected_create_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_projected_token_v1_t *model;
  const type_bridge_projected_field_input_v1_t *fields;
  size_t field_count;
  const type_bridge_projected_role_input_v1_t *roles;
  size_t role_count;
  uint64_t reserved[4];
} type_bridge_projected_create_descriptor_v1_t;

typedef struct type_bridge_projected_thing_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_projected_token_v1_t *model;
  type_bridge_byte_view_t iid;
  const type_bridge_projected_field_input_v1_t *fields;
  size_t field_count;
  const type_bridge_projected_role_input_v1_t *roles;
  size_t role_count;
  uint64_t reserved[4];
} type_bridge_projected_thing_descriptor_v1_t;

/* The code's category in the shared error code table, the same in every SDK;
 * contract diagnostics JSON spells the same thirteen in snake case. */
typedef int32_t type_bridge_execution_diagnostic_category_t;
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT                         \
  ((type_bridge_execution_diagnostic_category_t)1)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_UNSUPPORTED_CAPABILITY                \
  ((type_bridge_execution_diagnostic_category_t)2)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT                        \
  ((type_bridge_execution_diagnostic_category_t)3)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INTEGRITY                             \
  ((type_bridge_execution_diagnostic_category_t)4)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PROVIDER                              \
  ((type_bridge_execution_diagnostic_category_t)5)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_TRANSACTION                           \
  ((type_bridge_execution_diagnostic_category_t)6)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CANCELLED                             \
  ((type_bridge_execution_diagnostic_category_t)7)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INTERNAL                              \
  ((type_bridge_execution_diagnostic_category_t)8)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_CONTRACT                      \
  ((type_bridge_execution_diagnostic_category_t)9)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_PLAN                          \
  ((type_bridge_execution_diagnostic_category_t)10)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CARDINALITY                           \
  ((type_bridge_execution_diagnostic_category_t)11)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_STALE_SCHEMA                          \
  ((type_bridge_execution_diagnostic_category_t)12)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESULT_DECODE                         \
  ((type_bridge_execution_diagnostic_category_t)13)

typedef int32_t type_bridge_execution_diagnostic_path_kind_t;
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_ARGUMENT                         \
  ((type_bridge_execution_diagnostic_path_kind_t)1)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_INDEX                            \
  ((type_bridge_execution_diagnostic_path_kind_t)2)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_TYPE                             \
  ((type_bridge_execution_diagnostic_path_kind_t)3)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_FIELD                            \
  ((type_bridge_execution_diagnostic_path_kind_t)4)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_ROLE                             \
  ((type_bridge_execution_diagnostic_path_kind_t)5)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_REQUEST                    \
  ((type_bridge_execution_diagnostic_path_kind_t)6)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_PLAN                       \
  ((type_bridge_execution_diagnostic_path_kind_t)7)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_OPERATION                  \
  ((type_bridge_execution_diagnostic_path_kind_t)8)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_PREDICATE                  \
  ((type_bridge_execution_diagnostic_path_kind_t)9)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_OUTPUT                     \
  ((type_bridge_execution_diagnostic_path_kind_t)10)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_PROVIDER_EVIDENCE          \
  ((type_bridge_execution_diagnostic_path_kind_t)11)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_RESULT                     \
  ((type_bridge_execution_diagnostic_path_kind_t)12)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_BINDING                    \
  ((type_bridge_execution_diagnostic_path_kind_t)13)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_FIELD                      \
  ((type_bridge_execution_diagnostic_path_kind_t)14)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_ROLE                       \
  ((type_bridge_execution_diagnostic_path_kind_t)15)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_ROLE_EDGE                  \
  ((type_bridge_execution_diagnostic_path_kind_t)16)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_OUTPUT_SLOT                \
  ((type_bridge_execution_diagnostic_path_kind_t)17)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_OUTPUT_NAME                \
  ((type_bridge_execution_diagnostic_path_kind_t)18)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_CONTRACT_FIELD                   \
  ((type_bridge_execution_diagnostic_path_kind_t)19)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_CONTRACT_IDENTITY                \
  ((type_bridge_execution_diagnostic_path_kind_t)20)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_UNKNOWN                          \
  ((type_bridge_execution_diagnostic_path_kind_t)255)

typedef int32_t type_bridge_execution_diagnostic_detail_kind_t;
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_BOOLEAN                        \
  ((type_bridge_execution_diagnostic_detail_kind_t)1)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COUNT                          \
  ((type_bridge_execution_diagnostic_detail_kind_t)2)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_BYTE_COUNT                     \
  ((type_bridge_execution_diagnostic_detail_kind_t)3)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_CAPABILITY                     \
  ((type_bridge_execution_diagnostic_detail_kind_t)4)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_VALUE_TYPE                     \
  ((type_bridge_execution_diagnostic_detail_kind_t)5)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_TYPE                           \
  ((type_bridge_execution_diagnostic_detail_kind_t)6)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_FIELD                          \
  ((type_bridge_execution_diagnostic_detail_kind_t)7)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_ROLE                           \
  ((type_bridge_execution_diagnostic_detail_kind_t)8)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_FINGERPRINT                    \
  ((type_bridge_execution_diagnostic_detail_kind_t)9)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_PROVIDER_OPERATION             \
  ((type_bridge_execution_diagnostic_detail_kind_t)10)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COMMIT_OUTCOME                 \
  ((type_bridge_execution_diagnostic_detail_kind_t)11)
/* TEXT: a bounded identity, or an error code such as a stored-value
 * refusal's rule, in primary. */
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_TEXT                           \
  ((type_bridge_execution_diagnostic_detail_kind_t)12)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_SIGNED                         \
  ((type_bridge_execution_diagnostic_detail_kind_t)13)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_TEXT_LIST                      \
  ((type_bridge_execution_diagnostic_detail_kind_t)14)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_EXECUTION_TIMELINE ((type_bridge_execution_diagnostic_detail_kind_t)15)
/* Key admission_cause; primary is canonical JSON: an array of diagnostic
 * objects containing category, code, message, path, and details. */
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_ADMISSION_CAUSE ((type_bridge_execution_diagnostic_detail_kind_t)16)
#define TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_UNKNOWN                        \
  ((type_bridge_execution_diagnostic_detail_kind_t)255)

/* Read-only diagnostic timeline. Phase text remains valid until diagnostics closes. */
typedef struct type_bridge_execution_timeline_view_v1 {
  uint32_t struct_size;
  uint32_t reserved0;
  uint64_t anchor_unix_milliseconds;
  size_t stamp_count;
} type_bridge_execution_timeline_view_v1_t;
typedef struct type_bridge_execution_phase_view_v1 {
  uint32_t struct_size;
  uint32_t has_statement_index;
  uint64_t offset_milliseconds;
  uint32_t statement_index;
  uint32_t reserved0;
  type_bridge_byte_view_t phase;
  type_bridge_byte_view_t failing_phase;
} type_bridge_execution_phase_view_v1_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_timeline_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index, size_t detail_index,
    type_bridge_execution_timeline_view_v1_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_phase_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index, size_t detail_index, size_t stamp_index,
    type_bridge_execution_phase_view_v1_t *out_value);

typedef struct type_bridge_execution_diagnostic_view_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_execution_diagnostic_category_t category;
  uint32_t reserved0;
  type_bridge_byte_view_t code;
  type_bridge_byte_view_t message;
  size_t path_count;
  size_t detail_count;
  uint64_t reserved[4];
} type_bridge_execution_diagnostic_view_v1_t;

typedef struct type_bridge_execution_diagnostic_path_view_v1 {
  uint32_t struct_size;
  type_bridge_execution_diagnostic_path_kind_t kind;
  uint64_t index;
  type_bridge_byte_view_t primary;
  type_bridge_byte_view_t secondary;
  type_bridge_byte_view_t tertiary;
  uint64_t reserved[4];
} type_bridge_execution_diagnostic_path_view_v1_t;

typedef struct type_bridge_execution_diagnostic_detail_view_v1 {
  uint32_t struct_size;
  type_bridge_execution_diagnostic_detail_kind_t kind;
  uint8_t boolean_value;
  uint8_t reserved0[7];
  uint64_t unsigned_value;
  type_bridge_byte_view_t key;
  type_bridge_byte_view_t primary;
  type_bridge_byte_view_t secondary;
  type_bridge_byte_view_t tertiary;
  type_bridge_byte_view_t quaternary;
  uint64_t reserved[4];
} type_bridge_execution_diagnostic_detail_view_v1_t;

/*
 * Opaque handles are single-owner values. Do not copy an owned pointer into
 * multiple ownership slots, pass it to a different handle family's close
 * function, or race access with close. Borrowed byte views remain valid only
 * while their originating handle remains open.
 * Before each call, output ownership slots (including diagnostics) must be NULL
 * or have been closed through their matching close function. Calls initialize
 * output slots to NULL; overwriting an existing owner leaks that owner.
 */

TYPE_BRIDGE_API uint32_t TYPE_BRIDGE_CALL type_bridge_c_abi_major(void);
TYPE_BRIDGE_API uint32_t TYPE_BRIDGE_CALL type_bridge_c_abi_minor(void);

/* ABI 1.9: borrowed JSON, valid only during the callback. Do not retain the
 * pointer, unwind, or reenter TypeBridge. The context must remain live
 * until cleared or database close. NULL clears the listener. This database's
 * stage/commit/provider/answer events are isolated from other handles;
 * schema-only build events use tracing or the RUST_LOG stderr fallback. */
typedef void (TYPE_BRIDGE_CALL *type_bridge_debug_listener_t)(
    type_bridge_byte_view_t event_json, void *user_data);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
    type_bridge_debug_listener_set(const type_bridge_database_t *database,
                                  type_bridge_debug_listener_t callback,
                                  void *user_data);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_runtime_version(type_bridge_byte_view_t *out_version);

/* Idempotent for a non-NULL slot whose current value is NULL. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_close(type_bridge_schema_package_t **package);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_authority_json(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
/* 64 lowercase hexadecimal ASCII bytes, not NUL-terminated: the authority
 * fingerprint embedded in schema_package_authority_json (the
 * typebridge.fingerprint/v1 digest of its content), comparable with
 * type_bridge_proxy_connection_authority_fingerprint. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_authority_fingerprint(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_projection_json(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_semantic_fingerprint_json(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_binding_fingerprint_json(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_managed_scope(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_semantic_profile(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t *out_value);

/*
 * Diagnostics are an opaque Rust-owned allocation. The JSON view is borrowed
 * until diagnostics_close and is canonical UTF-8 containing an ordered array
 * of Diagnostic objects (category, code, message, path, and details). The
 * category is the code's: invalid_input, invalid_plan, invalid_contract,
 * cardinality, unsupported_capability, stale_schema, resource_limit,
 * integrity, result_decode, provider, transaction, cancelled or internal.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_diagnostics_json(
    const type_bridge_diagnostics_t *diagnostics,
    type_bridge_byte_view_t *out_json);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_diagnostics_close(type_bridge_diagnostics_t **diagnostics);

/*
 * SDK execution diagnostics expose only stable typed, bounded, redacted
 * components. Every returned byte view is borrowed until the diagnostics
 * handle is closed. Details are ordered by their stable key.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_count(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t *out_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t index,
    type_bridge_execution_diagnostic_view_v1_t *out_diagnostic);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_path_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    size_t path_index,
    type_bridge_execution_diagnostic_path_view_v1_t *out_path);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_detail_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    size_t detail_index,
    type_bridge_execution_diagnostic_detail_view_v1_t *out_detail);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_detail_signed(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    size_t detail_index,
    int64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_detail_list_count(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    size_t detail_index,
    size_t *out_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_detail_list_get(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    size_t detail_index,
    size_t list_index,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_close(
    type_bridge_execution_diagnostics_t **diagnostics);

/*
 * ABI 1.7: the typed provider failure of one diagnostic, such as a staged
 * commit's. The ABI 1.6 detail set above is unchanged; these fields are read
 * only here. A diagnostic without a typed failure reports
 * TYPE_BRIDGE_FAILURE_OUTCOME_NONE with every other field zero. retry_safe is
 * one when repeating the whole transaction cannot duplicate a commit.
 * Safe to retry does not mean likely to succeed: deterministic rejections
 * (type inference, validation, constraints) fail again unchanged.
 * op_index (when has_op_index is one) names the failed staged plan in staging
 * order. code borrows the diagnostics handle and is empty when unknown.
 */
#define TYPE_BRIDGE_FAILURE_OUTCOME_NONE 0u
#define TYPE_BRIDGE_FAILURE_OUTCOME_REJECTED 1u
#define TYPE_BRIDGE_FAILURE_OUTCOME_INDETERMINATE 2u

#define TYPE_BRIDGE_FAILURE_PHASE_NONE 0u
#define TYPE_BRIDGE_FAILURE_PHASE_QUERY 1u
#define TYPE_BRIDGE_FAILURE_PHASE_COMMIT 2u

#define TYPE_BRIDGE_FAILURE_REASON_NONE 0u
#define TYPE_BRIDGE_FAILURE_REASON_CONFLICT 1u
#define TYPE_BRIDGE_FAILURE_REASON_CARDINALITY 2u
#define TYPE_BRIDGE_FAILURE_REASON_UNIQUE 3u
#define TYPE_BRIDGE_FAILURE_REASON_CONSTRAINT 4u
#define TYPE_BRIDGE_FAILURE_REASON_OTHER 5u

#define TYPE_BRIDGE_FAILURE_LOCK_NONE 0u
#define TYPE_BRIDGE_FAILURE_LOCK_EXCLUSIVE 1u
#define TYPE_BRIDGE_FAILURE_LOCK_REQUIRE_DELETED_KEY 2u
#define TYPE_BRIDGE_FAILURE_LOCK_DELETING_REQUIRED_KEY 3u
#define TYPE_BRIDGE_FAILURE_LOCK_UNKNOWN 4u

#define TYPE_BRIDGE_FAILURE_ANNOTATION_NONE 0u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_ABSTRACT 1u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_REGEX 2u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_RANGE 3u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_VALUES 4u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_DISTINCT 5u
#define TYPE_BRIDGE_FAILURE_ANNOTATION_UNKNOWN 6u

typedef struct type_bridge_execution_failure_v1 {
  uint32_t struct_size;
  uint32_t outcome;
  uint32_t phase;
  uint32_t reason;
  uint32_t lock_kind;
  uint32_t annotation;
  uint8_t retry_safe;
  uint8_t has_op_index;
  uint8_t reserved0[2];
  uint32_t op_index;
  type_bridge_byte_view_t code;
  uint64_t reserved[4];
} type_bridge_execution_failure_v1_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_execution_diagnostics_failure_get_v1(
    const type_bridge_execution_diagnostics_t *diagnostics,
    size_t diagnostic_index,
    type_bridge_execution_failure_v1_t *out_failure);

/*
 * The synchronous runtime hides a Tokio multi-thread scheduler. A runtime
 * owns database children and a database owns transaction children. Parent
 * close returns TYPE_BRIDGE_STATUS_IN_USE without changing the owner pointer
 * while any child remains. A database retains its verified package evidence,
 * so the original schema-package handle may close after database_open.
 * Child open/access/terminal calls must not race their parent close.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_runtime_open_v1(
    const type_bridge_runtime_config_v1_t *config,
    type_bridge_runtime_t **out_runtime,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_runtime_close(
    type_bridge_runtime_t **runtime,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/*
 * Cancellation is thread-safe and sticky. Every operation checks it before
 * provider dispatch. Typed-query execution additionally propagates it to the
 * provider's in-flight answer stream. Step statements answer to the
 * cancellation of the handle they run on (*_with_cancellation). CRUD
 * operations remain pre-dispatch only and never relabel a provider result
 * that won the dispatch race.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_cancellation_open(type_bridge_cancellation_t **out_cancellation);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_cancellation_request(
    const type_bridge_cancellation_t *cancellation);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_cancellation_is_requested(
    const type_bridge_cancellation_t *cancellation,
    uint8_t *out_requested);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_cancellation_close(type_bridge_cancellation_t **cancellation);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_server_version(
    const type_bridge_database_t *database,
    type_bridge_byte_view_t *out_version);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_close(
    type_bridge_database_t **database,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* A handle over the same connection whose statements and transactions run
 * under `limits`, clamped dimension by dimension to this handle's own: a
 * derived handle never widens its parent. It has its own debug listener and
 * closes with type_bridge_database_close, before or after its parent. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_with_limits(
    const type_bridge_database_t *database,
    const type_bridge_query_execution_limits_v1_t *limits,
    type_bridge_database_t **out_database,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* A handle over the same connection whose step reads, writes and
 * transactions stop when `cancellation`, or a token this handle was derived
 * with, is requested: a statement cancelled before it is sent sends nothing,
 * and a read cancelled while TypeDB answers answers provider_cancelled. It
 * keeps this handle's limits, has its own debug listener and closes with
 * type_bridge_database_close, before or after its parent; the cancellation
 * may close first. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_with_cancellation(
    const type_bridge_database_t *database,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_database_t **out_database,
    type_bridge_execution_diagnostics_t **out_diagnostics);
typedef struct type_bridge_staged_transaction type_bridge_staged_transaction_t;

#define TYPE_BRIDGE_TRANSACTION_READ 1u
#define TYPE_BRIDGE_TRANSACTION_WRITE 2u

/* A transaction's deadline and phase collection come from its database's
 * answer limits (timeout_milliseconds, collect_phase_timestamps): set them
 * in the config, or on a handle derived with type_bridge_database_with_limits.
 * Without answer limits the deadline is 60000 ms and collection is off. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_transaction(
    const type_bridge_database_t *database, uint32_t kind,
    type_bridge_staged_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_transaction_commit(
    type_bridge_staged_transaction_t *transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_transaction_rollback(
    type_bridge_staged_transaction_t *transaction);
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_staged_transaction_close(
    type_bridge_staged_transaction_t **transaction);
typedef uint32_t type_bridge_value_kind_t;
#define TYPE_BRIDGE_VALUE_ABSENT ((type_bridge_value_kind_t)0)
#define TYPE_BRIDGE_VALUE_STRING ((type_bridge_value_kind_t)1)
#define TYPE_BRIDGE_VALUE_INTEGER ((type_bridge_value_kind_t)2)
#define TYPE_BRIDGE_VALUE_DOUBLE ((type_bridge_value_kind_t)3)
#define TYPE_BRIDGE_VALUE_BOOLEAN ((type_bridge_value_kind_t)4)
#define TYPE_BRIDGE_VALUE_DATE ((type_bridge_value_kind_t)5)
#define TYPE_BRIDGE_VALUE_DATETIME ((type_bridge_value_kind_t)6)
#define TYPE_BRIDGE_VALUE_DATETIME_TZ ((type_bridge_value_kind_t)7)
#define TYPE_BRIDGE_VALUE_DECIMAL ((type_bridge_value_kind_t)8)
#define TYPE_BRIDGE_VALUE_DURATION ((type_bridge_value_kind_t)9)
#define TYPE_BRIDGE_VALUE_LIST ((type_bridge_value_kind_t)10)
#define TYPE_BRIDGE_VALUE_THING ((type_bridge_value_kind_t)11)
#define TYPE_BRIDGE_VALUE_VECTOR ((type_bridge_value_kind_t)12)

/*
 * ABI 1.7: the plan builder. It forwards to the one core builder every SDK
 * uses, so a program gives the same canonical query-plan/v3 bytes in C,
 * Rust, Python and TypeScript:
 * - Binding ids are dense in creation order. exact, subtypes, field, links,
 *   compare and let add to the plan's single leading match in call order.
 * - Write calls append stages in call order; consecutive update, insert, put
 *   or delete calls share one stage.
 * - Derived variable names come from labels (item, item_stock) with _2, _3,
 *   ... on collision. input and let names are explicit and must be fresh.
 * - A plan with writes answers MATCHED, or ROWS once returning names
 *   columns. A read answers ROWS, or COUNT / EXISTS.
 *
 * Identities (types, owned fields, roles), values and expressions are
 * registered once and named by dense ids in their own spaces. Operands are
 * (kind, id) pairs: a binding, an input column, a registered value or, where
 * an expression is accepted (let, expr_arith, expr_call), a registered
 * expression. Labels, names and text values are UTF-8 views copied during
 * the call. Doubles use exact IEEE-754 bits, Booleans exactly zero or one,
 * and temporal and decimal values their canonical lexical forms.
 *
 * Calls never fail on content: an invalid label, constant, value or id still
 * returns an id, and build reports the first such argument, else the core
 * builder's first invalid call, else any plan validation failure, through
 * its diagnostics. A call returns TYPE_BRIDGE_STATUS_INVALID_ARGUMENT only
 * for a null builder or output slot, a view or array with null data and a
 * non-zero length, or an output that overlaps the builder handle or an
 * input. Output slots may be unaligned; a fenced output is cleared first.
 * build returns a plan handle and leaves the builder usable. Builders are
 * not thread-safe.
 */
typedef struct type_bridge_plan_builder type_bridge_plan_builder_t;
/* The spec's type_bridge_plan_open() is <package>_plan_open(options, out_builder),
 * for example shop_plan_open. It captures the verified package and limits once.
 * Generated initializers always check their projection brand; raw builder_new
 * stays unbound and is the explicit raw-build escape hatch. */
#define TYPE_BRIDGE_PLAN_OPTIONS_VERSION 1u
typedef struct type_bridge_plan_options {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_query_limit_override_v1_t *query_limits;
  size_t query_limit_count;
  uint64_t reserved[4];
} type_bridge_plan_options_t;
#define TYPE_BRIDGE_PLAN_OPTIONS_VERSION_INIT { \
  (uint32_t)sizeof(type_bridge_plan_options_t), TYPE_BRIDGE_PLAN_OPTIONS_VERSION, \
  NULL, 0u, {0u, 0u, 0u, 0u} }
/* Generated packages supply the shared view-layout digest. A mismatch returns
 * c_plan_view_layout_mismatch before a view can be allocated. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_new_with_layout(
    const type_bridge_schema_package_t *package,
    const type_bridge_plan_options_t *options, type_bridge_byte_view_t digest,
    type_bridge_plan_builder_t **out_builder,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_type_token(type_bridge_plan_builder_t *builder,
                                    const type_bridge_projected_token_v1_t *model,
                                    type_bridge_byte_view_t package_opener,
                                    uint32_t *out_type);

/* O(1) lookup in the recording's admitted model metadata; no allocation or recording.
 * Invalid members return UINT32_MAX and retain a typed builder diagnostic. */
TYPE_BRIDGE_API uint32_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_model_field(type_bridge_plan_builder_t *builder,
                                     uint32_t model_ordinal, uint32_t field_index);
TYPE_BRIDGE_API uint32_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_model_role(type_bridge_plan_builder_t *builder,
                                    uint32_t model_ordinal, uint32_t role_index);


#define TYPE_BRIDGE_PLAN_THING_ENTITY 1u
#define TYPE_BRIDGE_PLAN_THING_RELATION 2u

#define TYPE_BRIDGE_PLAN_OPERAND_NONE 0u
#define TYPE_BRIDGE_PLAN_OPERAND_BINDING 1u
#define TYPE_BRIDGE_PLAN_OPERAND_INPUT 2u
#define TYPE_BRIDGE_PLAN_OPERAND_VALUE 3u
#define TYPE_BRIDGE_PLAN_OPERAND_EXPR 4u

#define TYPE_BRIDGE_PLAN_COMPARE_EQUAL 1u
#define TYPE_BRIDGE_PLAN_COMPARE_NOT_EQUAL 2u
#define TYPE_BRIDGE_PLAN_COMPARE_LESS 3u
#define TYPE_BRIDGE_PLAN_COMPARE_LE 4u
#define TYPE_BRIDGE_PLAN_COMPARE_GREATER 5u
#define TYPE_BRIDGE_PLAN_COMPARE_GE 6u

#define TYPE_BRIDGE_PLAN_ARITH_ADD 1u
#define TYPE_BRIDGE_PLAN_ARITH_SUB 2u
#define TYPE_BRIDGE_PLAN_ARITH_MUL 3u
#define TYPE_BRIDGE_PLAN_ARITH_DIV 4u
#define TYPE_BRIDGE_PLAN_ARITH_MOD 5u
#define TYPE_BRIDGE_PLAN_ARITH_POW 6u

/* min and max take two arguments; the others take one and a second
 * argument of kind TYPE_BRIDGE_PLAN_OPERAND_NONE. */
#define TYPE_BRIDGE_PLAN_CALL_ABS 1u
#define TYPE_BRIDGE_PLAN_CALL_CEIL 2u
#define TYPE_BRIDGE_PLAN_CALL_FLOOR 3u
#define TYPE_BRIDGE_PLAN_CALL_ROUND 4u
#define TYPE_BRIDGE_PLAN_CALL_MIN 5u
#define TYPE_BRIDGE_PLAN_CALL_MAX 6u
#define TYPE_BRIDGE_PLAN_CALL_LENGTH 7u

/* An absent input cell, or the carrier kind of tb_<domain>_none() in a set. */
#define TYPE_BRIDGE_PLAN_VALUE_ABSENT 0xFFFFFFFFu
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_plan_builder_free(type_bridge_plan_builder_t **builder);

/* Constructors record nothing until consumed; operands are recorded
 * depth-first, left to right. Each by-value field/expression carrier borrows its builder
 * until builder_free, under the same lifetime rule as generated model plans. */
/* Generated plan-value getters are <model>_plan_<field>, for example
 * shop_item_plan_stock(p, h). The spec's shop_item_stock(p, h) maps to this
 * name because shop_item_stock already reads a hydrated model attribute.
 * Match/set/insert keep their model names where free. Name collisions refuse
 * generation through the existing C symbol inventory. */
/* A marker borrows its recording until that recording is freed. The first
 * typed stage freezes the recording. Pending handles retain the compiled source
 * and may outlive it. Stage only markers created by this recording.
 * Selection kinds: 0 matched, 1 count, 2 exists, 3 model. Model arguments are
 * ignored for kinds 0..2. Generated model factories supply kind 3 arguments. */
typedef struct type_bridge_matched_plan {
  type_bridge_plan_builder_t *recording;
  uint32_t selection;
  uint32_t _reserved;
} type_bridge_matched_plan_t;
typedef struct type_bridge_count_plan { type_bridge_plan_builder_t *recording; uint32_t selection; uint32_t _reserved; } type_bridge_count_plan_t;
typedef struct type_bridge_exists_plan { type_bridge_plan_builder_t *recording; uint32_t selection; uint32_t _reserved; } type_bridge_exists_plan_t;

#ifdef __cplusplus
static_assert(sizeof(type_bridge_matched_plan_t) == 16u, "held scalar plan size");
static_assert(alignof(type_bridge_matched_plan_t) == 8u, "held scalar plan alignment");
static_assert(sizeof(type_bridge_count_plan_t) == 16u, "held scalar plan size");
static_assert(alignof(type_bridge_count_plan_t) == 8u, "held scalar plan alignment");
static_assert(sizeof(type_bridge_exists_plan_t) == 16u, "held scalar plan size");
static_assert(alignof(type_bridge_exists_plan_t) == 8u, "held scalar plan alignment");
#else
_Static_assert(sizeof(type_bridge_matched_plan_t) == 16u, "held scalar plan size");
_Static_assert(_Alignof(type_bridge_matched_plan_t) == 8u, "held scalar plan alignment");
_Static_assert(sizeof(type_bridge_count_plan_t) == 16u, "held scalar plan size");
_Static_assert(_Alignof(type_bridge_count_plan_t) == 8u, "held scalar plan alignment");
_Static_assert(sizeof(type_bridge_exists_plan_t) == 16u, "held scalar plan size");
_Static_assert(_Alignof(type_bridge_exists_plan_t) == 8u, "held scalar plan alignment");
#endif
/* Typed plan authoring. Values borrow their builder until it is freed.
 * Literal byte views remain readable until consumed by a condition or statement.
 * A zero value omits a field in a generated setter. Do not inspect or change
 * the private carrier fields. Arithmetic/conditions take their builder from a
 * builder-bearing operand; two literal operands return an allocation-free
 * poison sentinel. Applying poison records a sticky constructor diagnostic.
 * Write literal-only constants with tb_integer_64(), tb_double_64(), etc. directly.
 */
typedef struct type_bridge_plan_value_base {
  type_bridge_plan_builder_t *_builder;
  uint32_t _kind;
  uint32_t _id;
  uint32_t _owner;
  uint32_t _field;
} type_bridge_plan_value_base_t;
typedef struct tb_cond {
  type_bridge_plan_builder_t *_builder;
  uint32_t _kind;
  uint32_t _id;
} tb_cond_t;
typedef struct tb_integer_64 { type_bridge_plan_value_base_t _value; int64_t _literal; } tb_integer_64_t;
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_literal(int64_t value);
static inline tb_integer_64_t tb_integer_64(int64_t value) { return type_bridge_plan_integer_64_literal(value); }
static inline tb_integer_64_t tb_integer_64_none(void) { tb_integer_64_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, 0}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_eq(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_eq(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_ne(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_ne(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_lt(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_lt(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_le(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_le(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_gt(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_gt(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_ge(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_cond_t tb_integer_64_ge(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_ge(left, right); }
typedef struct tb_double_64 { type_bridge_plan_value_base_t _value; double _literal; } tb_double_64_t;
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_literal(double value);
static inline tb_double_64_t tb_double_64(double value) { return type_bridge_plan_double_64_literal(value); }
static inline tb_double_64_t tb_double_64_none(void) { tb_double_64_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, 0}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_eq(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_eq(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_ne(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_ne(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_lt(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_lt(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_le(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_le(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_gt(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_gt(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_ge(tb_double_64_t left, tb_double_64_t right);
static inline tb_cond_t tb_double_64_ge(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_ge(left, right); }
typedef struct tb_bool { type_bridge_plan_value_base_t _value; uint8_t _literal; } tb_bool_t;
TYPE_BRIDGE_API tb_bool_t TYPE_BRIDGE_CALL type_bridge_plan_bool_literal(uint8_t value);
static inline tb_bool_t tb_bool(uint8_t value) { return type_bridge_plan_bool_literal(value); }
static inline tb_bool_t tb_bool_none(void) { tb_bool_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, 0}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_eq(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_eq(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_ne(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_ne(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_lt(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_lt(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_le(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_le(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_gt(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_gt(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_bool_ge(tb_bool_t left, tb_bool_t right);
static inline tb_cond_t tb_bool_ge(tb_bool_t left, tb_bool_t right) { return type_bridge_plan_bool_ge(left, right); }
typedef struct tb_string { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_string_t;
TYPE_BRIDGE_API tb_string_t TYPE_BRIDGE_CALL type_bridge_plan_string_literal(type_bridge_byte_view_t value);
static inline tb_string_t tb_string(type_bridge_byte_view_t value) { return type_bridge_plan_string_literal(value); }
static inline tb_string_t tb_string_none(void) { tb_string_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_eq(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_eq(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_ne(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_ne(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_lt(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_lt(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_le(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_le(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_gt(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_gt(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_ge(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_ge(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_ge(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_contains(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_contains(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_contains(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_starts_with(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_starts_with(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_starts_with(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_ends_with(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_ends_with(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_ends_with(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_string_like(tb_string_t left, tb_string_t right);
static inline tb_cond_t tb_string_like(tb_string_t left, tb_string_t right) { return type_bridge_plan_string_like(left, right); }
typedef struct tb_date { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_date_t;
TYPE_BRIDGE_API tb_date_t TYPE_BRIDGE_CALL type_bridge_plan_date_literal(type_bridge_byte_view_t value);
static inline tb_date_t tb_date(type_bridge_byte_view_t value) { return type_bridge_plan_date_literal(value); }
static inline tb_date_t tb_date_none(void) { tb_date_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_eq(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_eq(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_ne(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_ne(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_lt(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_lt(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_le(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_le(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_gt(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_gt(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_date_ge(tb_date_t left, tb_date_t right);
static inline tb_cond_t tb_date_ge(tb_date_t left, tb_date_t right) { return type_bridge_plan_date_ge(left, right); }
typedef struct tb_datetime { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_datetime_t;
TYPE_BRIDGE_API tb_datetime_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_literal(type_bridge_byte_view_t value);
static inline tb_datetime_t tb_datetime(type_bridge_byte_view_t value) { return type_bridge_plan_datetime_literal(value); }
static inline tb_datetime_t tb_datetime_none(void) { tb_datetime_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_eq(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_eq(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_ne(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_ne(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_lt(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_lt(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_le(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_le(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_gt(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_gt(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_ge(tb_datetime_t left, tb_datetime_t right);
static inline tb_cond_t tb_datetime_ge(tb_datetime_t left, tb_datetime_t right) { return type_bridge_plan_datetime_ge(left, right); }
typedef struct tb_datetime_tz { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_datetime_tz_t;
TYPE_BRIDGE_API tb_datetime_tz_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_literal(type_bridge_byte_view_t value);
static inline tb_datetime_tz_t tb_datetime_tz(type_bridge_byte_view_t value) { return type_bridge_plan_datetime_tz_literal(value); }
static inline tb_datetime_tz_t tb_datetime_tz_none(void) { tb_datetime_tz_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_eq(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_eq(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_ne(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_ne(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_lt(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_lt(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_le(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_le(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_gt(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_gt(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_ge(tb_datetime_tz_t left, tb_datetime_tz_t right);
static inline tb_cond_t tb_datetime_tz_ge(tb_datetime_tz_t left, tb_datetime_tz_t right) { return type_bridge_plan_datetime_tz_ge(left, right); }
typedef struct tb_decimal { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_decimal_t;
TYPE_BRIDGE_API tb_decimal_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_literal(type_bridge_byte_view_t value);
static inline tb_decimal_t tb_decimal(type_bridge_byte_view_t value) { return type_bridge_plan_decimal_literal(value); }
static inline tb_decimal_t tb_decimal_none(void) { tb_decimal_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_eq(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_eq(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_ne(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_ne(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_lt(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_lt(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_le(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_le(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_gt(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_gt(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_ge(tb_decimal_t left, tb_decimal_t right);
static inline tb_cond_t tb_decimal_ge(tb_decimal_t left, tb_decimal_t right) { return type_bridge_plan_decimal_ge(left, right); }
typedef struct tb_duration { type_bridge_plan_value_base_t _value; type_bridge_byte_view_t _literal; } tb_duration_t;
TYPE_BRIDGE_API tb_duration_t TYPE_BRIDGE_CALL type_bridge_plan_duration_literal(type_bridge_byte_view_t value);
static inline tb_duration_t tb_duration(type_bridge_byte_view_t value) { return type_bridge_plan_duration_literal(value); }
static inline tb_duration_t tb_duration_none(void) { tb_duration_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_eq(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_eq(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_ne(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_ne(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_ne(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_lt(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_lt(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_lt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_le(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_le(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_le(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_gt(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_gt(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_gt(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_duration_ge(tb_duration_t left, tb_duration_t right);
static inline tb_cond_t tb_duration_ge(tb_duration_t left, tb_duration_t right) { return type_bridge_plan_duration_ge(left, right); }
/* A vector literal's length is its value type's; the plan refuses one
 * unlike its field's. TypeDB compares vectors by equality only. */
typedef struct tb_vector { type_bridge_plan_value_base_t _value; type_bridge_float_view_t _literal; } tb_vector_t;
TYPE_BRIDGE_API tb_vector_t TYPE_BRIDGE_CALL type_bridge_plan_vector_literal(type_bridge_float_view_t value);
static inline tb_vector_t tb_vector(type_bridge_float_view_t value) { return type_bridge_plan_vector_literal(value); }
static inline tb_vector_t tb_vector_none(void) { tb_vector_t value = {{NULL, TYPE_BRIDGE_PLAN_VALUE_ABSENT, 0u, 0u, 0u}, {NULL, 0u}}; return value; }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_vector_eq(tb_vector_t left, tb_vector_t right);
static inline tb_cond_t tb_vector_eq(tb_vector_t left, tb_vector_t right) { return type_bridge_plan_vector_eq(left, right); }
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL type_bridge_plan_vector_ne(tb_vector_t left, tb_vector_t right);
static inline tb_cond_t tb_vector_ne(tb_vector_t left, tb_vector_t right) { return type_bridge_plan_vector_ne(left, right); }
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_add(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_integer_64_t tb_integer_64_add(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_add(left, right); }
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_sub(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_integer_64_t tb_integer_64_sub(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_sub(left, right); }
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_mul(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_integer_64_t tb_integer_64_mul(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_mul(left, right); }
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_div(tb_integer_64_t left, tb_integer_64_t right);
static inline tb_double_64_t tb_integer_64_div(tb_integer_64_t left, tb_integer_64_t right) { return type_bridge_plan_integer_64_div(left, right); }
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_add(tb_double_64_t left, tb_double_64_t right);
static inline tb_double_64_t tb_double_64_add(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_add(left, right); }
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_sub(tb_double_64_t left, tb_double_64_t right);
static inline tb_double_64_t tb_double_64_sub(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_sub(left, right); }
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_mul(tb_double_64_t left, tb_double_64_t right);
static inline tb_double_64_t tb_double_64_mul(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_mul(left, right); }
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_div(tb_double_64_t left, tb_double_64_t right);
static inline tb_double_64_t tb_double_64_div(tb_double_64_t left, tb_double_64_t right) { return type_bridge_plan_double_64_div(left, right); }
/* Generic tuple columns borrow their recording. Constructors record nothing;
 * returning consumes the array left to right. Scalar columns require bound
 * field/expression values. Do not modify the private representation. */
typedef struct type_bridge_plan_column {
  type_bridge_plan_value_base_t _value;
  uint32_t _domain;
  uint32_t _model_ordinal;
} type_bridge_plan_column_t;
typedef struct type_bridge_rows_plan { type_bridge_plan_builder_t *recording; uint32_t selection; uint32_t _reserved; } type_bridge_rows_plan_t;
typedef struct type_bridge_rows_result type_bridge_rows_result_t;
#ifdef __cplusplus
static_assert(sizeof(type_bridge_plan_column_t) == 32u, "column size");
static_assert(alignof(type_bridge_plan_column_t) == 8u, "column alignment");
static_assert(sizeof(type_bridge_rows_plan_t) == 16u, "rows marker size");
static_assert(alignof(type_bridge_rows_plan_t) == 8u, "rows marker alignment");
#else
_Static_assert(sizeof(type_bridge_plan_column_t) == 32u, "column size");
_Static_assert(_Alignof(type_bridge_plan_column_t) == 8u, "column alignment");
_Static_assert(sizeof(type_bridge_rows_plan_t) == 16u, "rows marker size");
_Static_assert(_Alignof(type_bridge_rows_plan_t) == 8u, "rows marker alignment");
#endif
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_rows_result_free(type_bridge_rows_result_t **result);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_count(const type_bridge_rows_result_t *result, size_t *out_count, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_column_count(const type_bridge_rows_result_t *result, size_t *out_count, type_bridge_execution_diagnostics_t **out_diagnostics);
/* True for an absent value or an absent optional model. An empty collection
 * is present. Scalar readers refuse an absent cell with plan_cell_kind_mismatch. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_absent(const type_bridge_rows_result_t *result, size_t row, size_t column, bool *out_absent, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_integer_64(const type_bridge_rows_result_t *result, size_t row, size_t column, int64_t *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_double_64(const type_bridge_rows_result_t *result, size_t row, size_t column, double *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_bool(const type_bridge_rows_result_t *result, size_t row, size_t column, bool *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_string(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_date(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_datetime(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_datetime_tz(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_decimal(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_duration(const type_bridge_rows_result_t *result, size_t row, size_t column, const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
/* The floats borrow the rows result. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_vector(const type_bridge_rows_result_t *result, size_t row, size_t column, type_bridge_float_view_t *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
/* The model pointer and every nested span borrow the rows result owner. An
 * optional model column absent from the row reads as a NULL view. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_model_view(const type_bridge_rows_result_t *result, size_t row, size_t column, const type_bridge_projected_token_v1_t *model, const void **out_view, type_bridge_execution_diagnostics_t **out_diagnostics);
/* A collected cell (TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT) holds the models
 * that match with its row, in IID order: collect_count of them, zero when
 * none does, each read by index like model_view. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_collect_count(const type_bridge_rows_result_t *result, size_t row, size_t column, size_t *out_count, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_collect_view(const type_bridge_rows_result_t *result, size_t row, size_t column, size_t index, const type_bridge_projected_token_v1_t *model, const void **out_view, type_bridge_execution_diagnostics_t **out_diagnostics);

/*
 * ABI 1.7: the built-in proxy connection to a TypeBridge server. A terminal
 * runs on any connection type through that type's one *_query_execute_v1 call:
 * database, read transaction, or proxy, with the same result family and
 * diagnostics. Open and execute are synchronous and block the calling thread;
 * the connection owns its I/O and needs no runtime handle. Every byte view is
 * copied during open and need not be NUL terminated. `endpoint` is the server
 * base URL (https:// for TLS). `tls_mode` is one of TYPE_BRIDGE_TLS_DISABLED,
 * TYPE_BRIDGE_TLS_NATIVE_ROOTS, or TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA;
 * `custom_root_ca_path` names a PEM bundle in custom-root mode and is empty
 * otherwise. `headers` (such as Authorization) is sent with every request and
 * may be NULL when `header_count` is 0. An empty `pinned_advertisement`
 * fetches the server's capability advertisement during open; a nonempty one is
 * used instead. `connection_limits` bounds the open; `answer_limits` is the
 * ceiling every terminal on the connection is constrained by. NULL limits
 * select the defaults. Reserved words must be zero. Manager terminals run only
 * on a database or read transaction.
 */
#define TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION 1u
#define TYPE_BRIDGE_PROXY_ENDPOINT_BYTES_MAX 4096u
#define TYPE_BRIDGE_PROXY_CUSTOM_ROOT_PATH_BYTES_MAX 4096u
#define TYPE_BRIDGE_PROXY_HEADER_COUNT_MAX 64u
#define TYPE_BRIDGE_PROXY_HEADER_BYTES_MAX 8192u

typedef struct type_bridge_proxy_connection type_bridge_proxy_connection_t;

typedef struct type_bridge_proxy_header_v1 {
  type_bridge_byte_view_t name;
  type_bridge_byte_view_t value;
} type_bridge_proxy_header_v1_t;

typedef struct type_bridge_proxy_connection_options_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_byte_view_t endpoint;
  uint32_t tls_mode;
  uint32_t reserved0;
  type_bridge_byte_view_t custom_root_ca_path;
  const type_bridge_proxy_header_v1_t *headers;
  size_t header_count;
  type_bridge_byte_view_t pinned_advertisement;
  const type_bridge_query_execution_limits_v1_t *connection_limits;
  const type_bridge_query_execution_limits_v1_t *answer_limits;
  /* Finite delivery window; zero selects 60000 ms, independent of execution. */
  uint64_t admission_window_milliseconds;
  uint64_t reserved[4];
} type_bridge_proxy_connection_options_v1_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_proxy_connection_options_v1_t *options,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_proxy_connection_t **out_connection,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Independent query limits; existing option layouts and reserved words are unchanged. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_open_with_query_limits_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_proxy_connection_options_v1_t *options,
    const type_bridge_query_limit_override_v1_t *query_limits,
    size_t query_limit_count,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_proxy_connection_t **out_connection,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_close(type_bridge_proxy_connection_t **connection);
/* A handle over the same proxy connection whose statements and transactions
 * run under `limits`, clamped dimension by dimension to this handle's own. It
 * closes with type_bridge_proxy_connection_close, before or after its parent. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_with_limits(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_query_execution_limits_v1_t *limits,
    type_bridge_proxy_connection_t **out_proxy,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* A handle over the same proxy connection whose step reads, writes and
 * transactions stop when `cancellation`, or a token this handle was derived
 * with, is requested: a statement cancelled before its exchange sends
 * nothing, and a read cancelled while its reply is pending answers
 * provider_cancelled (a write stays commit_outcome_unknown). It keeps this
 * handle's limits and closes with type_bridge_proxy_connection_close, before
 * or after its parent; the cancellation may close first. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_with_cancellation(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_proxy_connection_t **out_proxy,
    type_bridge_execution_diagnostics_t **out_diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_transaction(
    const type_bridge_proxy_connection_t *proxy, uint32_t kind,
    type_bridge_staged_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* On-demand schema authority. The fingerprint call returns the server's 64
 * lowercase hexadecimal ASCII authority fingerprint, the
 * typebridge.fingerprint/v1 digest of the authority content embedded in its
 * bytes (GET /v3/authority/fingerprint); the
 * schema_authority call returns its exact canonical schema-authority bytes
 * (GET /v3/authority), unverified: open them with
 * type_bridge_schema_authority_open and the fingerprint before use. No query
 * path calls either; queries never fetch or compare the authority. Bytes and
 * fingerprint fetched from the same proxy prove integrity, not authenticity:
 * pin the fingerprint or use authenticated TLS. Close the
 * returned buffer with type_bridge_canonical_bytes_close. Cancellation may be
 * NULL. */
typedef struct type_bridge_canonical_bytes type_bridge_canonical_bytes_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_authority_fingerprint(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_schema_authority(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* A package-less verified schema authority. Open verifies canonical
 * schema-authority bytes against their 64 lowercase hexadecimal fingerprint
 * (schema_authority_fingerprint_invalid, _mismatch, or the decode
 * diagnostic otherwise) and copies them. Its declared_schema view is the
 * canonical declared-schema input of type_bridge_plan_decode; plans decoded
 * under it are those decoded under the package embedding the same bytes.
 * Views borrow the handle until close; close is idempotent for a NULL slot. */
typedef struct type_bridge_schema_authority type_bridge_schema_authority_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_open(
    const uint8_t *authority, size_t authority_len,
    const uint8_t *fingerprint, size_t fingerprint_len,
    type_bridge_schema_authority_t **out_authority,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_fingerprint(
    const type_bridge_schema_authority_t *authority,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_declared_schema(
    const type_bridge_schema_authority_t *authority,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_bytes(
    const type_bridge_schema_authority_t *authority,
    type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_close(type_bridge_schema_authority_t **authority);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_model_ordinal(
    const type_bridge_projected_thing_t *thing, uint32_t *out_ordinal,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_clone(const type_bridge_projected_thing_t *thing,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/*
 * Generated-only exact entity CRUD SPI. Model arguments are generated model
 * tokens; mutation payloads are immutable projected-create handles. IID views
 * are copied during the call and must use canonical TypeDB `0x` identity text.
 * No function accepts a schema label or JSON model payload.
 * Insert, put, and update require the create model to equal the fixed generated
 * model token and reject an explicit cross-nominal cast before provider I/O.
 *
 * Database operations own their transaction. Successful database writes
 * rehydrate every returned root before one classified commit. Insert, put and
 * update return an owned projected batch result: count is the root count,
 * thing_at returns each root in answer order, and item is NULL unless count is
 * one. Close the result with type_bridge_projected_batch_result_close.
 * Borrowed transaction operations
 * never commit, roll back, close, or consume the caller's handle. A successful
 * get may return NULL to represent absence. Delete is one blind exact mutation
 * and absence is success. Cancellation is checked only before dispatch; once
 * dispatch begins, the provider's actual result wins.
 * A contained provider panic poisons a borrowed transaction as described by
 * the transaction lifecycle contract above.
 */



/*
 * Generated-only exact relation CRUD SPI. Ownership, cancellation, nullable
 * get, blind-delete, count, panic containment, and classified-commit behavior
 * match the entity SPI above. Insert, put, and update require an exact relation
 * model token and an exact projected-create model. Every closed role-player
 * reference is revalidated for role domain/cardinality and package identity.
 * A known database origin is checked before a database-owned write opens its
 * transaction; borrowed operations check against the already-open transaction
 * and never terminally consume it. Relation references may be role players.
 */


/*
 * Projected scalars are immutable and branded by an exact verified schema
 * package plus generated attribute-model token. Text inputs are copied during
 * the call. Double input/output uses exact IEEE-754 bits and Boolean input is
 * exactly zero or one.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_string_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_integer_64_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    int64_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_double_64_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    uint64_t input_bits,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_boolean_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    uint8_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_date_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_datetime_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_datetime_tz_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_decimal_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_duration_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_byte_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* The floats are copied during the call; the length is the attribute's. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_vector_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *attribute_token,
    type_bridge_float_view_t input,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Generated-only, read-only exact nominal attribute-model fence. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_validate_model(
    const type_bridge_projected_value_t *value,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_kind(
    const type_bridge_projected_value_t *value,
    type_bridge_projected_value_kind_t *out_kind);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_text(
    const type_bridge_projected_value_t *value,
    type_bridge_byte_view_t *out_text);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_integer_64(
    const type_bridge_projected_value_t *value,
    int64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_double_64_bits(
    const type_bridge_projected_value_t *value,
    uint64_t *out_bits);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_boolean(
    const type_bridge_projected_value_t *value,
    uint8_t *out_boolean);
/* The floats borrow the value. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_vector(
    const type_bridge_projected_value_t *value,
    type_bridge_float_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_value_close(type_bridge_projected_value_t **value);

/*
 * Model constructors snapshot every descriptor, nested descriptor, pointer
 * array, IID, and immutable handle value during the call. Returned handles
 * retain immutable package state and remain valid after the original package
 * handle closes.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_collection_limit_diagnostics(
    type_bridge_execution_diagnostics_t **out_diagnostics);
/*
 * Read-only generated-wrapper alias preflight. `input_count` is bounded by
 * TYPE_BRIDGE_PROJECTED_COLLECTION_LEN_MAX and `output_count` is one or two.
 * A zero input count ignores `inputs`; nonzero requires non-NULL.
 * Object kinds require count=1. Pointer-array kinds validate both the array
 * storage and every non-NULL pointee using the runtime's exact opaque sizes.
 * CREATE_ARGS_GRAPH also requires count=1 and describes one versioned argument
 * object plus a versioned member table. Scalar member slots may be NULL to mean
 * absent. Sequence member slots are linked lists of versioned, nonempty chunks;
 * every sequence element must be non-NULL and every list must terminate within
 * the frozen hosted-object and traversal ceilings.
 *
 * Direct object, descriptor, table, chunk, pointer-array, and opaque-handle
 * ranges are fenced against every output before opaque objects are read. The
 * graph path then globally charges one model, every member, and every handle's
 * cached projected resource measure before it inspects nested borrowed ranges.
 * This is a binding-neutral amplification and alias-safety budget; the
 * streaming builder remains the exact authority for projection-specific base
 * byte costs and semantic create validity. An over-budget graph returns
 * RESOURCE_LIMIT before nested-range inspection. This exceptional safety
 * result intentionally carries no diagnostics. Every return path leaves all
 * described input and output bytes untouched.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_generated_opaque_alias_preflight_v1(
    const type_bridge_generated_opaque_input_v1_t *inputs,
    size_t input_count,
    const type_bridge_generated_output_range_v1_t *outputs,
    size_t output_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_reference_descriptor_v1_t *descriptor,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_create_descriptor_v1_t *descriptor,
    type_bridge_projected_create_t **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/*
 * Generated-only streaming create construction. Add copies but never consumes
 * input handles. A field token requires only the value lane; a role token
 * requires only the reference lane. Each selected lane is bounded by
 * TYPE_BRIDGE_PROJECTED_CREATE_BUILDER_CHUNK_LEN_MAX and must be nonempty.
 * A chunk above that ceiling returns RESOURCE_LIMIT before inspecting either
 * array and leaves `out_diagnostics` untouched, so even an unbounded hostile
 * array cannot force an unsafe alias walk. Finish consumes and clears the
 * builder on every post-preflight outcome.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_builder_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_projected_create_builder_t **out_builder,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_builder_add_v1(
    type_bridge_projected_create_builder_t *builder,
    const type_bridge_projected_token_v1_t *member,
    const type_bridge_projected_value_t *const *values,
    size_t value_count,
    const type_bridge_projected_reference_t *const *references,
    size_t reference_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_builder_finish(
    type_bridge_projected_create_builder_t **builder,
    type_bridge_projected_create_t **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_builder_close(
    type_bridge_projected_create_builder_t **builder);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_thing_descriptor_v1_t *descriptor,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_iid(
    const type_bridge_projected_reference_t *reference,
    type_bridge_byte_view_t *out_iid);
/* Generated-only, read-only exact nominal-model fence. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_validate_model(
    const type_bridge_projected_reference_t *reference,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_validate_role(
    const type_bridge_projected_reference_t *reference,
    const type_bridge_projected_token_v1_t *role,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_clone(
    const type_bridge_projected_reference_t *reference,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_model_ordinal(
    const type_bridge_projected_reference_t *reference,
    uint32_t *out_ordinal,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_key(
    const type_bridge_projected_reference_t *reference,
    const type_bridge_projected_token_v1_t *field,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_field_count(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *field,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_field_value_at(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *field,
    size_t index,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_role_count(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *role,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_role_reference_at(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *role,
    size_t index,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_iid(
    const type_bridge_projected_thing_t *thing,
    type_bridge_byte_view_t *out_iid);
/* Generated-only, read-only exact nominal-model fence. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_validate_model(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_reference(
    const type_bridge_projected_thing_t *thing,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_field_count(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *field,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_field_value_at(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *field,
    size_t index,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_scalar_field_value(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *field,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_scalar_role_reference(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *role,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_role_count(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *role,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_role_reference_at(
    const type_bridge_projected_thing_t *thing,
    const type_bridge_projected_token_v1_t *role,
    size_t index,
    type_bridge_projected_reference_t **out_reference,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_reference_close(
    type_bridge_projected_reference_t **reference);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_create_close(type_bridge_projected_create_t **create);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_thing_close(type_bridge_projected_thing_t **thing);


#define TYPE_BRIDGE_DATABASE_CONFIG_VERSION 2u
#define TYPE_BRIDGE_DATABASE_CUSTOM_ROOT_CA_BYTES_MAX 1048576u
#define TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA 2u

#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH_BUILDER                  \
  ((type_bridge_generated_opaque_input_kind_t)34)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH                          \
  ((type_bridge_generated_opaque_input_kind_t)35)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_BATCH_RESULT                   \
  ((type_bridge_generated_opaque_input_kind_t)36)

/*
 * Current direct database policy (layout version 2). All-zero embedded
 * connection and answer limits select direct defaults. Every byte view is
 * copied during the call. Explicit policies use the common policy layout;
 * reserved words must be zero. Address, database, username, and password are
 * non-empty; credentials are explicit. Address is one credential-free host:port
 * or [IPv6]:port endpoint; comma-delimited endpoint lists are rejected.
 * http_port is the authoritative TypeDB HTTP version-probe port. The runtime
 * detects the server version itself, never trusting a caller-claimed version,
 * and supports only TypeDB 3.16 starting with 3.16.0-rc0. Older servers
 * are unsupported and refused at connect.
 * Newer lines are not tested or supported by this release and emit a
 * connection warning. Packages on a profile other than typedb-3.13.6/v1
 * return UNSUPPORTED before provider I/O. TLS mode retains values
 * DISABLED and NATIVE_ROOTS; CUSTOM_ROOT_CA requires custom_root_ca_pem.
 */
typedef struct type_bridge_database_config {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_byte_view_t address;
  type_bridge_byte_view_t database;
  type_bridge_byte_view_t username;
  type_bridge_byte_view_t password;
  uint32_t http_port;
  uint32_t tls_mode;
  type_bridge_byte_view_t custom_root_ca_pem;
  type_bridge_query_execution_limits_v1_t connection_limits;
  type_bridge_query_execution_limits_v1_t answer_limits;
  uint64_t reserved[4];
} type_bridge_database_config_t;



/*
 * Snapshot and verify a generated schema package. Every non-NULL output slot
 * is initialized before validation, including when the other slot is NULL.
 * The two output slot addresses must be distinct.
 * On success, *out_package is owned by the caller and *out_diagnostics is
 * NULL. On ordinary failure, *out_package is NULL and *out_diagnostics
 * contains execution diagnostics, including the canonical admission cause.
 */
/*
 * Generated large-package entry point. The aggregate chunk count across all
 * seven resources is bounded by TYPE_BRIDGE_PROJECTED_COLLECTION_LEN_MAX.
 * Each flat chunk table is one hosted object of at most 65,535 bytes and every
 * chunk contains at most 32,768 bytes. With this ABI's 16-byte byte-view layout,
 * a valid table therefore contains at most 4,095 chunks; the aggregate ceiling
 * remains an overflow and defense-in-depth bound across all seven tables.
 * An aggregate excess returns RESOURCE_LIMIT read-only and leaves both outputs
 * untouched because bounded data/output disjointness cannot be established.
 */

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_open(
    const type_bridge_schema_package_descriptor_v1_t *descriptor,
    type_bridge_schema_package_t **out_package,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_package_open_chunked(
    const type_bridge_schema_package_chunked_descriptor_v1_t *descriptor,
    type_bridge_schema_package_t **out_package,
    type_bridge_execution_diagnostics_t **out_diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_config_validate(
    const type_bridge_database_config_t *config,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_open(
    const type_bridge_runtime_t *runtime,
    const type_bridge_schema_package_t *package,
    const type_bridge_database_config_t *config,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_database_t **out_database,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Independent query limits captured before provider I/O. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_open_with_query_limits(
    const type_bridge_runtime_t *runtime,
    const type_bridge_schema_package_t *package,
    const type_bridge_database_config_t *config,
    const type_bridge_query_limit_override_v1_t *query_limits,
    size_t query_limit_count,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_database_t **out_database,
    type_bridge_execution_diagnostics_t **out_diagnostics);
#define TYPE_BRIDGE_GENERATED_INPUT_MANAGER_FILTER ((type_bridge_generated_opaque_input_kind_t)46)
#define TYPE_BRIDGE_GENERATED_INPUT_MANAGER_RESULT ((type_bridge_generated_opaque_input_kind_t)47)
#define TYPE_BRIDGE_GENERATED_INPUT_PROXY_CONNECTION ((type_bridge_generated_opaque_input_kind_t)48)

#define TYPE_BRIDGE_MIGRATION_EXECUTION_OPTIONS_V1 1u
#define TYPE_BRIDGE_MIGRATION_EXECUTION_HAS_TIMEOUT 1u
#define TYPE_BRIDGE_MIGRATION_DIGEST_LENGTH 32u

typedef int32_t type_bridge_database_pair_state_t;
#define TYPE_BRIDGE_DATABASE_PAIR_ABSENT ((type_bridge_database_pair_state_t)1)
#define TYPE_BRIDGE_DATABASE_PAIR_STANDALONE_MANAGED ((type_bridge_database_pair_state_t)2)
#define TYPE_BRIDGE_DATABASE_PAIR_OWNED ((type_bridge_database_pair_state_t)3)
#define TYPE_BRIDGE_DATABASE_PAIR_OWNED_JOURNAL_ORPHAN ((type_bridge_database_pair_state_t)4)
#define TYPE_BRIDGE_DATABASE_PAIR_IMPORT_PENDING ((type_bridge_database_pair_state_t)5)
typedef int32_t type_bridge_database_create_outcome_t;
#define TYPE_BRIDGE_DATABASE_CREATE_CREATED ((type_bridge_database_create_outcome_t)1)
#define TYPE_BRIDGE_DATABASE_CREATE_ALREADY_EXISTS ((type_bridge_database_create_outcome_t)2)
typedef int32_t type_bridge_database_delete_outcome_t;
#define TYPE_BRIDGE_DATABASE_DELETE_ALREADY_ABSENT ((type_bridge_database_delete_outcome_t)1)
#define TYPE_BRIDGE_DATABASE_DELETE_STANDALONE_MANAGED ((type_bridge_database_delete_outcome_t)2)
#define TYPE_BRIDGE_DATABASE_DELETE_OWNED_PAIR ((type_bridge_database_delete_outcome_t)3)
#define TYPE_BRIDGE_DATABASE_DELETE_OWNED_JOURNAL_ORPHAN ((type_bridge_database_delete_outcome_t)4)
typedef int32_t type_bridge_migration_safety_t;
#define TYPE_BRIDGE_MIGRATION_SAFETY_FORMAL_ONLY ((type_bridge_migration_safety_t)1)
#define TYPE_BRIDGE_MIGRATION_SAFETY_SCHEMA_METADATA ((type_bridge_migration_safety_t)2)
#define TYPE_BRIDGE_MIGRATION_SAFETY_ADDITIVE ((type_bridge_migration_safety_t)3)
#define TYPE_BRIDGE_MIGRATION_SAFETY_CONDITIONAL ((type_bridge_migration_safety_t)4)
#define TYPE_BRIDGE_MIGRATION_SAFETY_BACKFILL_REQUIRED ((type_bridge_migration_safety_t)5)
#define TYPE_BRIDGE_MIGRATION_SAFETY_DESTRUCTIVE ((type_bridge_migration_safety_t)6)
#define TYPE_BRIDGE_MIGRATION_SAFETY_OPAQUE ((type_bridge_migration_safety_t)7)
#define TYPE_BRIDGE_MIGRATION_SAFETY_UNSUPPORTED ((type_bridge_migration_safety_t)8)
typedef int32_t type_bridge_migration_direction_t;
#define TYPE_BRIDGE_MIGRATION_DIRECTION_APPLY ((type_bridge_migration_direction_t)1)
#define TYPE_BRIDGE_MIGRATION_DIRECTION_ROLLBACK ((type_bridge_migration_direction_t)2)
typedef int32_t type_bridge_migration_execution_status_t;
#define TYPE_BRIDGE_MIGRATION_EXECUTION_APPLIED ((type_bridge_migration_execution_status_t)1)
#define TYPE_BRIDGE_MIGRATION_EXECUTION_ROLLED_BACK ((type_bridge_migration_execution_status_t)2)
#define TYPE_BRIDGE_MIGRATION_EXECUTION_RETRY_SAFE ((type_bridge_migration_execution_status_t)3)
#define TYPE_BRIDGE_MIGRATION_EXECUTION_REQUIRES_RECOVERY ((type_bridge_migration_execution_status_t)4)
typedef int32_t type_bridge_migration_position_kind_t;
#define TYPE_BRIDGE_MIGRATION_POSITION_NONE ((type_bridge_migration_position_kind_t)0)
#define TYPE_BRIDGE_MIGRATION_POSITION_TRANSACTION_GROUP ((type_bridge_migration_position_kind_t)1)
#define TYPE_BRIDGE_MIGRATION_POSITION_BACKFILL_STEP ((type_bridge_migration_position_kind_t)2)
#define TYPE_BRIDGE_MIGRATION_POSITION_MANIFEST_CHECKPOINT ((type_bridge_migration_position_kind_t)3)
#define TYPE_BRIDGE_MIGRATION_POSITION_ROLLBACK_STEP ((type_bridge_migration_position_kind_t)4)
typedef int32_t type_bridge_migration_backfill_direction_t;
#define TYPE_BRIDGE_MIGRATION_BACKFILL_FORWARD ((type_bridge_migration_backfill_direction_t)1)
#define TYPE_BRIDGE_MIGRATION_BACKFILL_REVERSE ((type_bridge_migration_backfill_direction_t)2)
typedef int32_t type_bridge_migration_verification_finding_kind_t;
#define TYPE_BRIDGE_MIGRATION_FINDING_APPLIED_LEDGER ((type_bridge_migration_verification_finding_kind_t)1)
#define TYPE_BRIDGE_MIGRATION_FINDING_LIVE_SEMANTICS ((type_bridge_migration_verification_finding_kind_t)2)
#define TYPE_BRIDGE_MIGRATION_FINDING_DESIRED_DIVERGENCE ((type_bridge_migration_verification_finding_kind_t)3)
#define TYPE_BRIDGE_MIGRATION_FINDING_PENDING_MIGRATIONS ((type_bridge_migration_verification_finding_kind_t)4)
#define TYPE_BRIDGE_MIGRATION_FINDING_CAPABILITIES ((type_bridge_migration_verification_finding_kind_t)5)

typedef struct type_bridge_database_administration type_bridge_database_administration_t;
typedef struct type_bridge_database_deletion_plan type_bridge_database_deletion_plan_t;
typedef struct type_bridge_migration_catalog type_bridge_migration_catalog_t;
typedef struct type_bridge_migration_history_entry type_bridge_migration_history_entry_t;
typedef struct type_bridge_migration_identity type_bridge_migration_identity_t;
typedef struct type_bridge_migration_plan type_bridge_migration_plan_t;
typedef struct type_bridge_migration_plan_entry type_bridge_migration_plan_entry_t;
typedef struct type_bridge_migration_approval_builder type_bridge_migration_approval_builder_t;
typedef struct type_bridge_migration_approval_set type_bridge_migration_approval_set_t;
typedef struct type_bridge_migration_execution_outcome type_bridge_migration_execution_outcome_t;
typedef struct type_bridge_migration_cancellation type_bridge_migration_cancellation_t;
typedef struct type_bridge_migration_backfill_observation type_bridge_migration_backfill_observation_t;
typedef struct type_bridge_migration_verification_report type_bridge_migration_verification_report_t;
typedef struct type_bridge_migration_verification_finding type_bridge_migration_verification_finding_t;

typedef struct type_bridge_migration_execution_options_v1 {
  uint64_t struct_size;
  uint32_t version;
  uint32_t flags;
  uint64_t timeout_milliseconds;
  uint64_t max_transaction_groups;
  uint64_t max_backfill_observations;
  const type_bridge_migration_cancellation_t *cancellation;
} type_bridge_migration_execution_options_v1_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_open(const type_bridge_database_t *, type_bridge_database_administration_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_exists(const type_bridge_database_administration_t *, uint8_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_exists_with_options(const type_bridge_database_administration_t *, const type_bridge_migration_execution_options_v1_t *, uint8_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_create(const type_bridge_database_administration_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_create_with_options(const type_bridge_database_administration_t *, const type_bridge_migration_execution_options_v1_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_inspect(const type_bridge_database_administration_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_inspect_with_options(const type_bridge_database_administration_t *, const type_bridge_migration_execution_options_v1_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_plan_delete(const type_bridge_database_administration_t *, type_bridge_database_deletion_plan_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_plan_delete_with_options(const type_bridge_database_administration_t *, const type_bridge_migration_execution_options_v1_t *, type_bridge_database_deletion_plan_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_deletion_plan_inspected_state(const type_bridge_database_deletion_plan_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_deletion_plan_execute(type_bridge_database_deletion_plan_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_deletion_plan_execute_with_options(type_bridge_database_deletion_plan_t *, const type_bridge_migration_execution_options_v1_t *, uint32_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_deletion_plan_close(type_bridge_database_deletion_plan_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_administration_close(type_bridge_database_administration_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_open(const type_bridge_schema_package_t *, type_bridge_byte_view_t, type_bridge_migration_catalog_t **, type_bridge_execution_diagnostics_t **);
/* Register before previewing. Callbacks run synchronously on a worker thread.
 * context must remain live until the catalog and every derived plan close.
 * The write handle supports generated managers and typed queries. It is borrowed:
 * commit/rollback/close refuse it, and operations refuse after callback return.
 * Retained callback handles remain allocated until catalog/plan close; close those
 * owners before closing the database. Callbacks must not unwind and transfer any
 * non-null execution diagnostics to the engine. A non-OK return rolls back.
 */
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *type_bridge_migration_callback_t)(
    type_bridge_write_transaction_t *, void *, type_bridge_execution_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_register(const type_bridge_migration_catalog_t *, type_bridge_byte_view_t step_id, type_bridge_migration_callback_t forward, type_bridge_migration_callback_t reverse, void *context, type_bridge_execution_diagnostics_t **);
/* Raw TypeQL on the callback's transaction; ordinary raw-result ownership.
 * Statements of steps fire on it with type_bridge_migration_transaction_read
 * and _write (below). */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_transaction_execute_query(const type_bridge_write_transaction_t *, type_bridge_byte_view_t, type_bridge_raw_result_t **, type_bridge_execution_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_fingerprint(const type_bridge_migration_catalog_t *, type_bridge_byte_view_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_count(const type_bridge_migration_catalog_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_entry_at(const type_bridge_migration_catalog_t *, size_t, type_bridge_migration_history_entry_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_head_count(const type_bridge_migration_catalog_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_head_at(const type_bridge_migration_catalog_t *, size_t, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_close(type_bridge_migration_catalog_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_identity(const type_bridge_migration_history_entry_t *, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_parent_count(const type_bridge_migration_history_entry_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_parent_at(const type_bridge_migration_history_entry_t *, size_t, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_manifest_digest(const type_bridge_migration_history_entry_t *, uint8_t *, size_t);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_step_count(const type_bridge_migration_history_entry_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_safety(const type_bridge_migration_history_entry_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_reversible(const type_bridge_migration_history_entry_t *, uint8_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_history_entry_close(type_bridge_migration_history_entry_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_identity_app_label(const type_bridge_migration_identity_t *, type_bridge_byte_view_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_identity_name(const type_bridge_migration_identity_t *, type_bridge_byte_view_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_identity_new(type_bridge_byte_view_t, type_bridge_byte_view_t, type_bridge_migration_identity_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_identity_close(type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_preview_apply(const type_bridge_migration_catalog_t *, const type_bridge_migration_identity_t *const *, size_t, const type_bridge_migration_identity_t *const *, size_t, uint8_t, type_bridge_migration_plan_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_preview_rollback(const type_bridge_migration_catalog_t *, const type_bridge_migration_identity_t *const *, size_t, const type_bridge_migration_identity_t *const *, size_t, type_bridge_migration_plan_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_direction(const type_bridge_migration_plan_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_execution_authorized(const type_bridge_migration_plan_t *, uint8_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_count(const type_bridge_migration_plan_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_at(const type_bridge_migration_plan_t *, size_t, type_bridge_migration_plan_entry_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_approval_builder(const type_bridge_migration_plan_t *, type_bridge_migration_approval_builder_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_authorize(const type_bridge_migration_plan_t *, const type_bridge_migration_approval_set_t *, type_bridge_migration_plan_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_execute(const type_bridge_migration_plan_t *, const type_bridge_database_t *, type_bridge_byte_view_t, type_bridge_migration_execution_outcome_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_cancellation_new(type_bridge_migration_cancellation_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_cancellation_cancel(const type_bridge_migration_cancellation_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_cancellation_is_cancelled(const type_bridge_migration_cancellation_t *, uint8_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_cancellation_close(type_bridge_migration_cancellation_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_execute_with_options(const type_bridge_migration_plan_t *, const type_bridge_database_t *, type_bridge_byte_view_t, const type_bridge_migration_execution_options_v1_t *, type_bridge_migration_execution_outcome_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_close(type_bridge_migration_plan_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_identity(const type_bridge_migration_plan_entry_t *, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_safety(const type_bridge_migration_plan_entry_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_operation_count(const type_bridge_migration_plan_entry_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_transaction_group_count(const type_bridge_migration_plan_entry_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_backfill_count(const type_bridge_migration_plan_entry_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_plan_entry_close(type_bridge_migration_plan_entry_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_approval_builder_approve(type_bridge_migration_approval_builder_t *, size_t, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_approval_builder_finish(type_bridge_migration_approval_builder_t *, type_bridge_migration_approval_set_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_approval_builder_close(type_bridge_migration_approval_builder_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_approval_set_count(const type_bridge_migration_approval_set_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_approval_set_close(type_bridge_migration_approval_set_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_direction(const type_bridge_migration_execution_outcome_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_status(const type_bridge_migration_execution_outcome_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_migration_identity(const type_bridge_migration_execution_outcome_t *, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_position_kind(const type_bridge_migration_execution_outcome_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_position_ordinal(const type_bridge_migration_execution_outcome_t *, size_t *, uint8_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_diagnostics(const type_bridge_migration_execution_outcome_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_backfill_count(const type_bridge_migration_execution_outcome_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_backfill_at(const type_bridge_migration_execution_outcome_t *, size_t, type_bridge_migration_backfill_observation_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_execution_outcome_close(type_bridge_migration_execution_outcome_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_identity(const type_bridge_migration_backfill_observation_t *, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_operation_ordinal(const type_bridge_migration_backfill_observation_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_manifest_step_index(const type_bridge_migration_backfill_observation_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_plan_digest(const type_bridge_migration_backfill_observation_t *, uint8_t *, size_t);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_direction(const type_bridge_migration_backfill_observation_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_counts(const type_bridge_migration_backfill_observation_t *, uint64_t *, uint64_t *, uint64_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_backfill_observation_close(type_bridge_migration_backfill_observation_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_catalog_verify(const type_bridge_migration_catalog_t *, const type_bridge_database_t *, type_bridge_migration_verification_report_t **, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_is_clean(const type_bridge_migration_verification_report_t *, uint8_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_finding_count(const type_bridge_migration_verification_report_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_finding_at(const type_bridge_migration_verification_report_t *, size_t, type_bridge_migration_verification_finding_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_frontier_count(const type_bridge_migration_verification_report_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_frontier_at(const type_bridge_migration_verification_report_t *, size_t, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_report_close(type_bridge_migration_verification_report_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_finding_kind(const type_bridge_migration_verification_finding_t *, uint32_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_finding_pending_count(const type_bridge_migration_verification_finding_t *, size_t *);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_finding_pending_at(const type_bridge_migration_verification_finding_t *, size_t, type_bridge_migration_identity_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_finding_diagnostics(const type_bridge_migration_verification_finding_t *, type_bridge_diagnostics_t **);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_verification_finding_close(type_bridge_migration_verification_finding_t **);

#define TYPE_BRIDGE_PROJECTED_CODEC_OPTIONS_V1 1u
#define TYPE_BRIDGE_PROJECTED_CODEC_HAS_TIMEOUT 1u

#define TYPE_BRIDGE_GENERATED_INPUT_CANONICAL_BYTES                         \
  ((type_bridge_generated_opaque_input_kind_t)37u)
#define TYPE_BRIDGE_GENERATED_INPUT_CANONICAL_ARCHIVE_BUILDER               \
  ((type_bridge_generated_opaque_input_kind_t)38u)
#define TYPE_BRIDGE_GENERATED_INPUT_CANONICAL_ARCHIVE                       \
  ((type_bridge_generated_opaque_input_kind_t)39u)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_STRUCT                        \
  ((type_bridge_generated_opaque_input_kind_t)40u)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_STRUCT_MEMBER                 \
  ((type_bridge_generated_opaque_input_kind_t)41u)
#define TYPE_BRIDGE_GENERATED_INPUT_PROJECTED_CODEC_OPTIONS                 \
  ((type_bridge_generated_opaque_input_kind_t)42u)

/* Plan helpers fence the complete recording before writing nominal outputs. */
#define TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER \
  ((type_bridge_generated_opaque_input_kind_t)43u)

#define TYPE_BRIDGE_GENERATED_INPUT_PLAN_OPTIONS \
  ((type_bridge_generated_opaque_input_kind_t)44u)

typedef struct type_bridge_canonical_archive_builder
    type_bridge_canonical_archive_builder_t;
typedef struct type_bridge_canonical_archive type_bridge_canonical_archive_t;
typedef struct type_bridge_projected_struct type_bridge_projected_struct_t;
typedef struct type_bridge_projected_struct_member
    type_bridge_projected_struct_member_t;

typedef struct type_bridge_projected_codec_options_v1 {
  uint64_t struct_size;
  uint32_t version;
  uint32_t flags;
  uint64_t timeout_milliseconds;
  uint64_t max_input_bytes;
  uint64_t max_output_bytes;
  uint64_t max_depth;
  uint64_t max_records;
  uint64_t max_members;
  const type_bridge_cancellation_t *cancellation;
} type_bridge_projected_codec_options_v1_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_encode_attribute_v1(
    const type_bridge_projected_value_t *value,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_encode_create_v1(
    const type_bridge_projected_create_t *value,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_encode_reference_v1(
    const type_bridge_projected_reference_t *value,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_encode_snapshot_v1(
    const type_bridge_projected_thing_t *value,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_encode_struct_v1(
    const type_bridge_projected_struct_t *value,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_decode_attribute_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_token_v1_t *expected_attribute,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_decode_create_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_token_v1_t *expected_model,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_projected_create_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_decode_reference_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_token_v1_t *expected_model,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_projected_reference_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_decode_snapshot_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_token_v1_t *expected_model,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_projected_thing_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_record_decode_struct_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_token_v1_t *expected_struct,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_projected_struct_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_close(type_bridge_projected_struct_t **value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_at_v1(
    const type_bridge_projected_struct_t *value,
    const type_bridge_projected_token_v1_t *expected_struct,
    size_t index,
    type_bridge_projected_struct_member_t **out_member,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_kind(
    const type_bridge_projected_struct_member_t *value,
    type_bridge_projected_value_kind_t *out_kind);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_text(
    const type_bridge_projected_struct_member_t *value,
    type_bridge_byte_view_t *out_text);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_integer_64(
    const type_bridge_projected_struct_member_t *value,
    int64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_double_64_bits(
    const type_bridge_projected_struct_member_t *value,
    uint64_t *out_bits);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_boolean(
    const type_bridge_projected_struct_member_t *value,
    uint8_t *out_boolean);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_struct_member_close(
    type_bridge_projected_struct_member_t **value);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_builder_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_archive_builder_t **out_builder,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_builder_append_record_v1(
    type_bridge_canonical_archive_builder_t *builder,
    type_bridge_byte_view_t record,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_builder_finish_v1(
    type_bridge_canonical_archive_builder_t **builder,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_builder_close(
    type_bridge_canonical_archive_builder_t **builder);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_open_v1(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t bytes,
    const type_bridge_projected_codec_options_v1_t *options,
    type_bridge_canonical_archive_t **out_archive,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_count(
    const type_bridge_canonical_archive_t *archive,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_record_at(
    const type_bridge_canonical_archive_t *archive,
    size_t index,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_archive_close(type_bridge_canonical_archive_t **archive);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_bytes_view(
    const type_bridge_canonical_bytes_t *bytes,
    type_bridge_byte_view_t *out_view);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_canonical_bytes_close(type_bridge_canonical_bytes_t **bytes);

/*
 * Record JSON: one thing as TypeDB's `fetch { $x.* }` prints it, a JSON
 * object keyed by the schema's labels. Generated <model>_values_from_json
 * and <model>_view_to_json wrap these calls.
 *
 * record_json_load_v1 reads `json` (UTF-8, borrowed for the call) for the
 * generated `model` token through the core loader. A document that breaks a
 * schema rule is refused with the core's code (regex_constraint_violation,
 * record_json_unknown_key, ...) and no record; nothing is sent anywhere.
 * The record owns what it loaded; close it with type_bridge_record_json_close.
 *
 * Each reader names a field token of that model and sets *out_present, false
 * where the document left the field out. integer_64, double_64 and bool read
 * those value types, vector reads a float view, and text reads the others
 * as the NUL-terminated spelling model views use. Float views and strings
 * borrow from the record until it closes. A
 * reader of another kind, or a field holding more than one value, is refused
 * with plan_cell_kind_mismatch.
 *
 * rows_result_view_json prints the read model behind `view`, a view that
 * model_view or collect_view gave from `result` for `model`, as `fetch`
 * prints it: keys sorted, empty fields left out. The caller owns the bytes,
 * which outlive the result; close them with type_bridge_canonical_bytes_close.
 *
 * rows_result_view_snapshot encodes the same read model as its canonical
 * snapshot record: the bytes type_bridge_canonical_record_encode_snapshot_v1
 * gives for that thing without options, which decode_snapshot_v1 reads back.
 */
typedef struct type_bridge_record_json type_bridge_record_json_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_load_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_byte_view_t json,
    type_bridge_record_json_t **out_record,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_integer_64(
    const type_bridge_record_json_t *record,
    const type_bridge_projected_token_v1_t *field, bool *out_present,
    int64_t *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_double_64(
    const type_bridge_record_json_t *record,
    const type_bridge_projected_token_v1_t *field, bool *out_present,
    double *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_bool(
    const type_bridge_record_json_t *record,
    const type_bridge_projected_token_v1_t *field, bool *out_present,
    bool *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_vector(
    const type_bridge_record_json_t *record,
    const type_bridge_projected_token_v1_t *field, bool *out_present,
    type_bridge_float_view_t *out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_text(
    const type_bridge_record_json_t *record,
    const type_bridge_projected_token_v1_t *field, bool *out_present,
    const char **out_value, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_record_json_close(type_bridge_record_json_t **record);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_view_json(
    const type_bridge_rows_result_t *result,
    const type_bridge_projected_token_v1_t *model, const void *view,
    type_bridge_canonical_bytes_t **out_json,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_result_view_snapshot(
    const type_bridge_rows_result_t *result,
    const type_bridge_projected_token_v1_t *model, const void *view,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Raw results own provider JSON bytes. The view returned by raw_result_json
 * stays valid until raw_result_close. Numeric JSON tokens retain full precision.
 * Raw errors reuse diagnostics_json/diagnostics_close: an array containing the
 * code and its category, verbatim message, path [], and details with status,
 * provider_code (nullable) and commit_outcome (nullable, "unknown" or
 * "definitely_aborted"). A provider refusal is provider_operation_failed
 * (category provider) with TypeDB's code in provider_code; a commit TypeDB
 * rejected (such as STC2) is commit_definitely_aborted (category transaction)
 * with TypeDB's code in provider_code; byte limits are resource_limit and
 * lifecycle refusals transaction. Only a commit, or a proxy query that
 * commits, has a commit_outcome; it returns COMMIT_REJECTED or
 * COMMIT_OUTCOME_UNKNOWN (a conflict is not told apart from other
 * rejections). Any other raw error returns EXECUTION_FAILED; after a commit
 * whose outcome is unknown, a later query or rollback is
 * raw_transaction_closed with commit_outcome "unknown". Byte-limit details also include scope (http_request or
 * raw_reply), actual and maximum bytes, and actual_is_lower_bound.
 * These provider fields are not redacted or bounded by
 * the typed diagnostic policy. All outputs must be disjoint from live inputs.
 * Raw transaction handles require exclusive access. Close never commits;
 * commit/rollback keep the handle, and close consumes and clears its slot.
 * Proxy contexts dispatch one query; a second call refuses before any request.
 * A completed proxy write cannot be rolled back. Decode failure after a proxy
 * write reports commit_outcome_unknown. */
typedef struct type_bridge_raw_transaction type_bridge_raw_transaction_t;
#define TYPE_BRIDGE_TRANSACTION_SCHEMA 3u
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_raw_transaction(const type_bridge_database_t *database,
    uint32_t kind, type_bridge_raw_transaction_t **out_transaction,
    type_bridge_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_raw_transaction(const type_bridge_proxy_connection_t *proxy,
    uint32_t kind, type_bridge_raw_transaction_t **out_transaction,
    type_bridge_diagnostics_t **out_diagnostics);
/*
 * Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
 * to TypeDB as written, and TypeDB's output comes back as it
 * answered, in this SDK's native data types. TypeBridge adds no
 * validation, rewriting, hydration, hooks, limits or extra
 * queries. It runs in read, write and schema transactions and
 * accepts any TypeQL, schema-breaking changes included. The caller
 * owns its correctness; TypeBridge makes no promise about its
 * effects. On a proxy connection it posts to the server's opt-in
 * `/v3/raw` endpoint, which is off by default.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_execute_query(const type_bridge_database_t *database,
    type_bridge_byte_view_t query, uint32_t kind, type_bridge_raw_result_t **out_result,
    type_bridge_diagnostics_t **out_diagnostics);
/*
 * Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
 * to TypeDB as written, and TypeDB's output comes back as it
 * answered, in this SDK's native data types. TypeBridge adds no
 * validation, rewriting, hydration, hooks, limits or extra
 * queries. It runs in read, write and schema transactions and
 * accepts any TypeQL, schema-breaking changes included. The caller
 * owns its correctness; TypeBridge makes no promise about its
 * effects. On a proxy connection it posts to the server's opt-in
 * `/v3/raw` endpoint, which is off by default.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_execute_query(const type_bridge_proxy_connection_t *proxy,
    type_bridge_byte_view_t query, uint32_t kind, type_bridge_raw_result_t **out_result,
    type_bridge_diagnostics_t **out_diagnostics);
/*
 * Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
 * to TypeDB as written, and TypeDB's output comes back as it
 * answered, in this SDK's native data types. TypeBridge adds no
 * validation, rewriting, hydration, hooks, limits or extra
 * queries. It runs in read, write and schema transactions and
 * accepts any TypeQL, schema-breaking changes included. The caller
 * owns its correctness; TypeBridge makes no promise about its
 * effects. On a proxy connection it posts to the server's opt-in
 * `/v3/raw` endpoint, which is off by default.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_transaction_execute_query(type_bridge_raw_transaction_t *transaction,
    type_bridge_byte_view_t query, type_bridge_raw_result_t **out_result,
    type_bridge_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_transaction_commit(type_bridge_raw_transaction_t *transaction,
    type_bridge_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_transaction_rollback(type_bridge_raw_transaction_t *transaction,
    type_bridge_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_transaction_close(type_bridge_raw_transaction_t **transaction,
    type_bridge_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_result_json(const type_bridge_raw_result_t *result,
    type_bridge_byte_view_t *out_json);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_raw_result_close(type_bridge_raw_result_t **result);

/* Owned, immutable IID validated as 0x plus one to 256 hexadecimal digits.
 * Spelling is preserved. Invalid text returns INVALID_ARGUMENT and clears a
 * disjoint output. Aliased outputs are rejected untouched. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_iid_open(
    type_bridge_byte_view_t text, type_bridge_iid_t **out_iid);
/* Borrowed text remains valid until iid_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_iid_text(
    const type_bridge_iid_t *iid, type_bridge_byte_view_t *out_text);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_iid_close(
    type_bridge_iid_t **iid);

/* Statements as steps on the plan object. The plan object owns immutable
 * step values named by dense ids: things (of registered types), values,
 * conditions and steps. Values and conditions are written with the typed
 * carriers (tb_integer_64_t, tb_cond_t, ...): a field of a step thing
 * comes from a *_step_field call, arithmetic and comparisons over it stay
 * step values and conditions, and *_step_value names a value by its id
 * (a literal is validated there). Conditions are always tb_cond_t.
 * Carriers of the recording and of steps never mix.
 * A thing's identity is its root call (thing, thing_key, or the thing an
 * insert creates); thing_and refines it without changing that identity.
 * Calls never fail on content: the first unknown id or constant surfaces
 * when a statement is fired or explained.
 * Comparators are TYPE_BRIDGE_PLAN_COMPARE_*. */
/* A statement step borrows the plan that produced it. Passing it to a
 * different plan returns TYPE_BRIDGE_STATUS_INVALID_ARGUMENT. */
typedef struct tb_step {
    const type_bridge_plan_builder_t *_recording;
    uint32_t _id;
} tb_step_t;
#ifdef __cplusplus
static_assert(sizeof(tb_step_t) == 16u && alignof(tb_step_t) == 8u, "step layout");
static_assert(offsetof(tb_step_t, _recording) == 0u && offsetof(tb_step_t, _id) == 8u, "step offsets");
#else
_Static_assert(sizeof(tb_step_t) == 16u && _Alignof(tb_step_t) == 8u, "step layout");
_Static_assert(offsetof(tb_step_t, _recording) == 0u && offsetof(tb_step_t, _id) == 8u, "step offsets");
#endif
typedef struct type_bridge_staged_step type_bridge_staged_step_t;

#define TYPE_BRIDGE_PLAN_STEP_EXACT 1u
#define TYPE_BRIDGE_PLAN_STEP_SUBTYPES 2u

#define TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL 1u
#define TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL 2u
#define TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE 3u
#define TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT 4u

/* How a fired statement answers: every row, at most one, exactly one, the
 * number of rows (written rows after a write, read back nothing), or
 * whether a read matches. */
#define TYPE_BRIDGE_PLAN_STEP_ROWS 0u
#define TYPE_BRIDGE_PLAN_STEP_FIRST 1u
#define TYPE_BRIDGE_PLAN_STEP_ONE 2u
#define TYPE_BRIDGE_PLAN_STEP_COUNT 3u
#define TYPE_BRIDGE_PLAN_STEP_EXISTS 4u

#define TYPE_BRIDGE_PLAN_STEP_ASCENDING 1u
#define TYPE_BRIDGE_PLAN_STEP_DESCENDING 2u

#define TYPE_BRIDGE_PLAN_STEP_NO_VALUE 0xFFFFFFFFu

#define TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT 1u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_SUM 2u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_MIN 3u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_MAX 4u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_MEAN 5u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_MEDIAN 6u
#define TYPE_BRIDGE_PLAN_STEP_REDUCE_STD 7u

/* Things: mode is TYPE_BRIDGE_PLAN_STEP_EXACT or _SUBTYPES; thing_key names
 * the thing whose key ownership `field` equals the step value `value`. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_thing(type_bridge_plan_builder_t *builder, uint32_t mode,
                            uint32_t type, uint32_t *out_thing);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_thing_key(type_bridge_plan_builder_t *builder, uint32_t type,
                                uint32_t field, uint32_t value, uint32_t *out_thing);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_thing_and(type_bridge_plan_builder_t *builder, uint32_t thing,
                                tb_cond_t condition, uint32_t *out_thing);
/* thing_value names the thing itself as a step value id: a reduce's
 * group (the row's cell is its model, TypeQL's `groupby $x`) or a schema
 * function's argument; anywhere else the statement refuses it. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_thing_value(type_bridge_plan_builder_t *builder, uint32_t thing,
                                  uint32_t *out_value);

/* A *_step_field call gives a field of a step thing as a typed carrier;
 * an unknown thing or field poisons. The *_step_value calls name a carrier
 * of this plan, or a literal, as a value id. */
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL
type_bridge_plan_integer_64_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                       uint32_t field);
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL
type_bridge_plan_double_64_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                      uint32_t field);
TYPE_BRIDGE_API tb_bool_t TYPE_BRIDGE_CALL
type_bridge_plan_bool_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                 uint32_t field);
TYPE_BRIDGE_API tb_string_t TYPE_BRIDGE_CALL
type_bridge_plan_string_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                   uint32_t field);
TYPE_BRIDGE_API tb_date_t TYPE_BRIDGE_CALL
type_bridge_plan_date_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                 uint32_t field);
TYPE_BRIDGE_API tb_datetime_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                     uint32_t field);
TYPE_BRIDGE_API tb_datetime_tz_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_tz_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                        uint32_t field);
TYPE_BRIDGE_API tb_decimal_t TYPE_BRIDGE_CALL
type_bridge_plan_decimal_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                    uint32_t field);
TYPE_BRIDGE_API tb_duration_t TYPE_BRIDGE_CALL
type_bridge_plan_duration_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                     uint32_t field);
TYPE_BRIDGE_API tb_vector_t TYPE_BRIDGE_CALL
type_bridge_plan_vector_step_field(type_bridge_plan_builder_t *builder, uint32_t thing,
                                   uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_integer_64_step_value(type_bridge_plan_builder_t *builder,
                                       tb_integer_64_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_double_64_step_value(type_bridge_plan_builder_t *builder,
                                      tb_double_64_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_bool_step_value(type_bridge_plan_builder_t *builder, tb_bool_t value,
                                 uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_string_step_value(type_bridge_plan_builder_t *builder, tb_string_t value,
                                   uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_date_step_value(type_bridge_plan_builder_t *builder, tb_date_t value,
                                 uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_step_value(type_bridge_plan_builder_t *builder,
                                     tb_datetime_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_tz_step_value(type_bridge_plan_builder_t *builder,
                                        tb_datetime_tz_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_decimal_step_value(type_bridge_plan_builder_t *builder,
                                    tb_decimal_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_duration_step_value(type_bridge_plan_builder_t *builder,
                                     tb_duration_t value, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_vector_step_value(type_bridge_plan_builder_t *builder, tb_vector_t value,
                                   uint32_t *out_value);
/* A *_step_function call gives a scalar schema function's result as a
 * typed carrier, as TypeQL's `let $v = f(...)`: `function` is the function's
 * generated token, `arguments` its `count` step value ids in parameter
 * order (a thing's from type_bridge_plan_step_thing_value, a scalar's from
 * *_step_value). The generated <function>_plan wrappers spell it. A null
 * plan poisons; a bad token or id is kept on the plan. */
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL
type_bridge_plan_integer_64_step_function(type_bridge_plan_builder_t *builder,
                                          const type_bridge_projected_token_v1_t *function,
                                          const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL
type_bridge_plan_double_64_step_function(type_bridge_plan_builder_t *builder,
                                         const type_bridge_projected_token_v1_t *function,
                                         const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_bool_t TYPE_BRIDGE_CALL
type_bridge_plan_bool_step_function(type_bridge_plan_builder_t *builder,
                                    const type_bridge_projected_token_v1_t *function,
                                    const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_string_t TYPE_BRIDGE_CALL
type_bridge_plan_string_step_function(type_bridge_plan_builder_t *builder,
                                      const type_bridge_projected_token_v1_t *function,
                                      const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_date_t TYPE_BRIDGE_CALL
type_bridge_plan_date_step_function(type_bridge_plan_builder_t *builder,
                                    const type_bridge_projected_token_v1_t *function,
                                    const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_datetime_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_step_function(type_bridge_plan_builder_t *builder,
                                        const type_bridge_projected_token_v1_t *function,
                                        const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_datetime_tz_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_tz_step_function(type_bridge_plan_builder_t *builder,
                                           const type_bridge_projected_token_v1_t *function,
                                           const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_decimal_t TYPE_BRIDGE_CALL
type_bridge_plan_decimal_step_function(type_bridge_plan_builder_t *builder,
                                       const type_bridge_projected_token_v1_t *function,
                                       const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_duration_t TYPE_BRIDGE_CALL
type_bridge_plan_duration_step_function(type_bridge_plan_builder_t *builder,
                                        const type_bridge_projected_token_v1_t *function,
                                        const uint32_t *arguments, size_t count);
TYPE_BRIDGE_API tb_vector_t TYPE_BRIDGE_CALL
type_bridge_plan_vector_step_function(type_bridge_plan_builder_t *builder,
                                      const type_bridge_projected_token_v1_t *function,
                                      const uint32_t *arguments, size_t count);

/* Conditions, as typed conditions over step values (a null plan or an
 * invalid argument poisons; content failures stay on the plan). has takes
 * present 1 (owns a value) or 0 (owns none); is takes subtypes 1 (or a
 * subtype) or 0 (exactly); reachable spans min_depth..=max_depth hops of
 * the registered relation type, each from its `from` player to its `to`
 * player. */
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_links(type_bridge_plan_builder_t *builder, uint32_t relation,
                            uint32_t role, uint32_t player);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_has(type_bridge_plan_builder_t *builder, uint32_t thing,
                          uint32_t field, uint8_t present);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_is(type_bridge_plan_builder_t *builder, uint32_t thing,
                         uint32_t type, uint8_t subtypes);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_not(type_bridge_plan_builder_t *builder, tb_cond_t condition);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_any(type_bridge_plan_builder_t *builder, const tb_cond_t *conditions,
                          size_t count);
/* The thing's IID is one of `count` IIDs, as TypeQL's
   `{ $x iid A; } or { $x iid B; }`; one IID is `$x iid A;`. An empty set
   matches nothing: a statement whose leading match holds it answers no
   rows and is not sent. */
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_iid_in(type_bridge_plan_builder_t *builder, uint32_t thing,
                             const type_bridge_iid_t *const *iids, size_t count);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_all(type_bridge_plan_builder_t *builder, const tb_cond_t *conditions,
                          size_t count);
TYPE_BRIDGE_API tb_cond_t TYPE_BRIDGE_CALL
type_bridge_plan_step_reachable(type_bridge_plan_builder_t *builder, uint32_t source,
                                uint32_t target, uint32_t relation, uint32_t from,
                                uint32_t to, uint8_t min_depth, uint8_t max_depth);

/* Steps. of is a thing as a statement (rows of its model); set, delete and
 * link (unlink 0) or unlink (unlink 1) write once per matched row and
 * answer the models they wrote; insert (put 0) or put (put 1) returns its
 * step and the thing it creates. A select column is MODEL, OPTIONAL or
 * COLLECT (a thing id: its models matching with the row, read with
 * rows_result_collect_*) or VALUE (a value id); cross selects a pair nothing connects,
 * or declares it for a later write. reduce takes group value ids (a
 * thing_value groups by the thing: its cell is the model) and
 * TYPE_BRIDGE_PLAN_STEP_REDUCE_* reducers over value ids (UINT32_MAX for
 * COUNT); a row holds the groups, then the reductions. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_of(type_bridge_plan_builder_t *builder, uint32_t thing,
                         tb_step_t *out_step);
/* Set fields once per match, then clear fields whose value id is
 * TYPE_BRIDGE_PLAN_STEP_NO_VALUE. A clear must be the last write stage. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_set(type_bridge_plan_builder_t *builder, uint32_t thing,
                          const uint32_t *fields, const uint32_t *values, size_t count,
                          tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_delete(type_bridge_plan_builder_t *builder, uint32_t thing,
                             tb_step_t *out_step);
/* insert_rows inserts (put 0) or puts (put 1) row_count rows, each of
 * field_count literal cells of values and role_count step things of players,
 * one per role of roles. TYPE_BRIDGE_PLAN_STEP_NO_VALUE omits its field or
 * player. This standalone statement answers an entity's rows without
 * players in input order, a relation's rows the things each statement
 * writes in TypeDB's order; a put answers what TypeDB answers. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_insert_rows(type_bridge_plan_builder_t *builder, uint32_t type,
                                  uint8_t put, const uint32_t *fields, size_t field_count,
                                  const uint32_t *values, const uint32_t *roles,
                                  size_t role_count, const uint32_t *players,
                                  size_t row_count, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_link(type_bridge_plan_builder_t *builder, uint32_t relation,
                           uint32_t role, uint32_t player, uint8_t unlink,
                           tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_insert(type_bridge_plan_builder_t *builder, uint32_t type,
                             uint8_t put, const uint32_t *fields, const uint32_t *values,
                             size_t field_count, const uint32_t *roles,
                             const uint32_t *players, size_t player_count,
                             tb_step_t *out_step, uint32_t *out_thing);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_select(type_bridge_plan_builder_t *builder, const uint32_t *kinds,
                             const uint32_t *columns, size_t count, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_cross(type_bridge_plan_builder_t *builder, uint32_t left,
                            uint32_t right, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_sort(type_bridge_plan_builder_t *builder, tb_step_t step,
                           const uint32_t *values, const uint32_t *directions,
                           size_t count, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_offset(type_bridge_plan_builder_t *builder, tb_step_t step,
                             uint64_t rows, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_limit(type_bridge_plan_builder_t *builder, tb_step_t step,
                            uint64_t rows, tb_step_t *out_step);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_reduce(type_bridge_plan_builder_t *builder, tb_step_t step,
                             const uint32_t *groups, size_t group_count,
                             const uint32_t *reducers, const uint32_t *values,
                             size_t reducer_count, tb_step_t *out_step);

/* Firing. A statement is `count` steps joined in order (their stages
 * run in order; the last step is the result), answering as `result`
 * (TYPE_BRIDGE_PLAN_STEP_ROWS, _FIRST, _ONE, _COUNT or _EXISTS). It is
 * built under the target's package, which must be the plan's. read and
 * write run it in their own transaction (write commits); stage_step queues
 * it on a staged transaction and staged_step_rows answers after commit.
 * Firing does not consume the plan. Rows are owned: free them with
 * type_bridge_rows_result_free; they outlive the plan and the transaction,
 * and every view borrows them. COUNT and EXISTS answer one row of one
 * integer_64 or bool cell. explain needs no connection and returns the provider
 * statements in dispatch order, separated by a blank line, as owned UTF-8
 * bytes. plan_bytes needs no connection either and returns the canonical
 * bytes of each plan the statement runs, in execution order, one plan's
 * canonical JSON per line, each line ending in a newline: the bytes every
 * SDK gives for the same statement and caller values, and what a capture
 * build records for each plan it dispatches. Close either buffer with
 * type_bridge_canonical_bytes_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_read(const type_bridge_database_t *database,
                          type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                          size_t count, uint32_t result, type_bridge_rows_result_t **out_rows,
                          type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_write(const type_bridge_database_t *database,
                           type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                           size_t count, uint32_t result, type_bridge_rows_result_t **out_rows,
                           type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_read(const type_bridge_proxy_connection_t *proxy,
                                  type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                  size_t count, uint32_t result,
                                  type_bridge_rows_result_t **out_rows,
                                  type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_write(const type_bridge_proxy_connection_t *proxy,
                                   type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                   size_t count, uint32_t result,
                                   type_bridge_rows_result_t **out_rows,
                                   type_bridge_execution_diagnostics_t **out_diagnostics);
/* In a migration callback, fire on the callback's transaction: it sees the
 * callback's earlier writes, and the engine commits it when the callback
 * succeeds. migration_transaction_read refuses a statement that writes
 * (query_plan_read_only); migration_transaction_write runs any statement
 * except insert_many and put_many rows, which need a staged transaction
 * (plan_batch_requires_staging). */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_transaction_read(const type_bridge_write_transaction_t *transaction,
                                       type_bridge_plan_builder_t *plan,
                                       const tb_step_t *steps, size_t count, uint32_t result,
                                       type_bridge_rows_result_t **out_rows,
                                       type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_migration_transaction_write(const type_bridge_write_transaction_t *transaction,
                                        type_bridge_plan_builder_t *plan,
                                        const tb_step_t *steps, size_t count, uint32_t result,
                                        type_bridge_rows_result_t **out_rows,
                                        type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_explain(type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                              size_t count, uint32_t result,
                              type_bridge_canonical_bytes_t **out_bytes,
                              type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_step_plan_bytes(type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                 size_t count, uint32_t result,
                                 type_bridge_canonical_bytes_t **out_bytes,
                                 type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_transaction_stage_step(
    type_bridge_staged_transaction_t *transaction, type_bridge_plan_builder_t *plan,
    const tb_step_t *steps, size_t count, uint32_t result,
    type_bridge_staged_step_t **out_staged,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_step_rows(const type_bridge_staged_step_t *staged,
                             type_bridge_rows_result_t **out_rows,
                             type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_staged_step_free(type_bridge_staged_step_t **staged);


#ifdef __cplusplus
}
#endif

/* In-tree producers of the removed surfaces only, until they move to steps. */
#if defined(TYPE_BRIDGE_C_LEGACY_V2)
#include "type_bridge_legacy.h"
#endif

#endif /* TYPEBRIDGE_TYPE_BRIDGE_H */
