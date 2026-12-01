/* The C surfaces that ABI 3.0 removes: managers, exact CRUD, projected
 * batches, eager transactions, the query session, the recording, built
 * plans and their answers, and per-transaction options. Only in-tree
 * producers use them, until they move to steps: the runtime exports them
 * only with the legacy-v2 cargo feature, and this header is not installed.
 * Reach it through <typebridge/type_bridge.h> with TYPE_BRIDGE_C_LEGACY_V2. */
#ifndef TYPEBRIDGE_TYPE_BRIDGE_LEGACY_H
#define TYPEBRIDGE_TYPE_BRIDGE_LEGACY_H

#ifndef TYPEBRIDGE_TYPE_BRIDGE_H
#error "include <typebridge/type_bridge.h> with TYPE_BRIDGE_C_LEGACY_V2 defined"
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef struct type_bridge_projected_batch_result
    type_bridge_projected_batch_result_t;
typedef struct type_bridge_read_transaction type_bridge_read_transaction_t;
typedef struct type_bridge_query_session type_bridge_query_session_t;
typedef struct type_bridge_query_binding type_bridge_query_binding_t;
typedef struct type_bridge_query_field type_bridge_query_field_t;
typedef struct type_bridge_query_role type_bridge_query_role_t;
typedef struct type_bridge_query_function type_bridge_query_function_t;
typedef struct type_bridge_query_function_value
    type_bridge_query_function_value_t;
typedef struct type_bridge_query_function_call
    type_bridge_query_function_call_t;
typedef struct type_bridge_query_predicate type_bridge_query_predicate_t;
typedef struct type_bridge_query_order type_bridge_query_order_t;
typedef struct type_bridge_query_selection type_bridge_query_selection_t;
typedef struct type_bridge_query type_bridge_query_t;
typedef struct type_bridge_query_terminal type_bridge_query_terminal_t;
typedef struct type_bridge_query_result type_bridge_query_result_t;
typedef struct type_bridge_query_remote_context
    type_bridge_query_remote_context_t;
typedef struct type_bridge_query_remote_pending
    type_bridge_query_remote_pending_t;
typedef struct type_bridge_query_remote_claim type_bridge_query_remote_claim_t;

#define TYPE_BRIDGE_QUERY_DESCRIPTOR_VERSION 1u
#define TYPE_BRIDGE_QUERY_SELECTED_SLOT_MAX 16u
#define TYPE_BRIDGE_QUERY_ORDER_TERM_MAX 16u
#define TYPE_BRIDGE_QUERY_BOOLEAN_TERM_MAX 256u
#define TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENT_MAX 256u
#define TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENTS_BYTES_MAX 65535u
#define TYPE_BRIDGE_QUERY_OUTPUT_NAME_BYTES_MAX 128u
#define TYPE_BRIDGE_QUERY_REMOTE_ENVELOPE_BYTES_MAX 33554432u

typedef uint32_t type_bridge_query_match_mode_t;
#define TYPE_BRIDGE_QUERY_MATCH_EXACT ((type_bridge_query_match_mode_t)1)
#define TYPE_BRIDGE_QUERY_MATCH_SUBTYPES ((type_bridge_query_match_mode_t)2)

typedef uint32_t type_bridge_query_comparison_t;
#define TYPE_BRIDGE_QUERY_COMPARE_EQUAL ((type_bridge_query_comparison_t)1)
#define TYPE_BRIDGE_QUERY_COMPARE_NOT_EQUAL ((type_bridge_query_comparison_t)2)
#define TYPE_BRIDGE_QUERY_COMPARE_LESS_THAN ((type_bridge_query_comparison_t)3)
#define TYPE_BRIDGE_QUERY_COMPARE_LE ((type_bridge_query_comparison_t)4)
#define TYPE_BRIDGE_QUERY_COMPARE_GREATER_THAN                              \
  ((type_bridge_query_comparison_t)5)
#define TYPE_BRIDGE_QUERY_COMPARE_GE ((type_bridge_query_comparison_t)6)
#define TYPE_BRIDGE_QUERY_COMPARE_CONTAINS ((type_bridge_query_comparison_t)7)
#define TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH                              \
  ((type_bridge_query_comparison_t)8)
#define TYPE_BRIDGE_QUERY_COMPARE_ENDS_WITH ((type_bridge_query_comparison_t)9)
#define TYPE_BRIDGE_QUERY_COMPARE_LIKE ((type_bridge_query_comparison_t)10)

typedef uint32_t type_bridge_query_predicate_combine_t;
#define TYPE_BRIDGE_QUERY_PREDICATE_AND                                    \
  ((type_bridge_query_predicate_combine_t)1)
#define TYPE_BRIDGE_QUERY_PREDICATE_OR                                     \
  ((type_bridge_query_predicate_combine_t)2)
#define TYPE_BRIDGE_QUERY_PREDICATE_NOT                                    \
  ((type_bridge_query_predicate_combine_t)3)

typedef uint32_t type_bridge_query_sort_direction_t;
#define TYPE_BRIDGE_QUERY_SORT_ASCENDING                                   \
  ((type_bridge_query_sort_direction_t)1)
#define TYPE_BRIDGE_QUERY_SORT_DESCENDING                                  \
  ((type_bridge_query_sort_direction_t)2)

typedef uint32_t type_bridge_query_selection_kind_t;
#define TYPE_BRIDGE_QUERY_SELECTION_ONE                                    \
  ((type_bridge_query_selection_kind_t)1)
#define TYPE_BRIDGE_QUERY_SELECTION_COLLECT                                \
  ((type_bridge_query_selection_kind_t)2)

typedef uint32_t type_bridge_query_shape_kind_t;
#define TYPE_BRIDGE_QUERY_SHAPE_POSITIONAL ((type_bridge_query_shape_kind_t)1)
#define TYPE_BRIDGE_QUERY_SHAPE_NAMED ((type_bridge_query_shape_kind_t)2)

typedef uint32_t type_bridge_query_terminal_kind_t;
#define TYPE_BRIDGE_QUERY_TERMINAL_ROWS ((type_bridge_query_terminal_kind_t)1)
#define TYPE_BRIDGE_QUERY_TERMINAL_PAGE ((type_bridge_query_terminal_kind_t)2)
#define TYPE_BRIDGE_QUERY_TERMINAL_COUNT ((type_bridge_query_terminal_kind_t)3)
#define TYPE_BRIDGE_QUERY_TERMINAL_EXISTS ((type_bridge_query_terminal_kind_t)4)
#define TYPE_BRIDGE_QUERY_TERMINAL_REDUCE ((type_bridge_query_terminal_kind_t)5)
#define TYPE_BRIDGE_QUERY_TERMINAL_REDUCE_FIELD                            \
  ((type_bridge_query_terminal_kind_t)6)
#define TYPE_BRIDGE_QUERY_TERMINAL_REDUCE_FIELDS                           \
  ((type_bridge_query_terminal_kind_t)7)
#define TYPE_BRIDGE_QUERY_TERMINAL_FIRST ((type_bridge_query_terminal_kind_t)8)

typedef uint32_t type_bridge_query_row_cardinality_t;
#define TYPE_BRIDGE_QUERY_ROWS_EXACTLY_ONE                                 \
  ((type_bridge_query_row_cardinality_t)1)
#define TYPE_BRIDGE_QUERY_ROWS_BOUNDED_MANY                                \
  ((type_bridge_query_row_cardinality_t)2)

typedef uint32_t type_bridge_query_reducer_kind_t;
#define TYPE_BRIDGE_QUERY_REDUCER_COUNT ((type_bridge_query_reducer_kind_t)1)
#define TYPE_BRIDGE_QUERY_REDUCER_SUM ((type_bridge_query_reducer_kind_t)2)
#define TYPE_BRIDGE_QUERY_REDUCER_MIN ((type_bridge_query_reducer_kind_t)3)
#define TYPE_BRIDGE_QUERY_REDUCER_MAX ((type_bridge_query_reducer_kind_t)4)
#define TYPE_BRIDGE_QUERY_REDUCER_MEAN ((type_bridge_query_reducer_kind_t)5)
#define TYPE_BRIDGE_QUERY_REDUCER_MEDIAN ((type_bridge_query_reducer_kind_t)6)
#define TYPE_BRIDGE_QUERY_REDUCER_STD ((type_bridge_query_reducer_kind_t)7)

typedef uint32_t type_bridge_query_result_kind_t;
#define TYPE_BRIDGE_QUERY_RESULT_ROWS ((type_bridge_query_result_kind_t)1)
#define TYPE_BRIDGE_QUERY_RESULT_PAGE ((type_bridge_query_result_kind_t)2)
#define TYPE_BRIDGE_QUERY_RESULT_COUNT ((type_bridge_query_result_kind_t)3)
#define TYPE_BRIDGE_QUERY_RESULT_REDUCTION ((type_bridge_query_result_kind_t)4)
#define TYPE_BRIDGE_QUERY_RESULT_FIELD_REDUCTION                            \
  ((type_bridge_query_result_kind_t)5)
#define TYPE_BRIDGE_QUERY_RESULT_FIELD_TUPLE_REDUCTION                      \
  ((type_bridge_query_result_kind_t)6)
#define TYPE_BRIDGE_QUERY_RESULT_EXISTS ((type_bridge_query_result_kind_t)7)

typedef uint32_t type_bridge_query_reduction_group_kind_t;
#define TYPE_BRIDGE_QUERY_REDUCTION_GROUP_NONE                              \
  ((type_bridge_query_reduction_group_kind_t)0)
#define TYPE_BRIDGE_QUERY_REDUCTION_GROUP_THING                             \
  ((type_bridge_query_reduction_group_kind_t)1)
#define TYPE_BRIDGE_QUERY_REDUCTION_GROUP_FIELD                             \
  ((type_bridge_query_reduction_group_kind_t)2)
#define TYPE_BRIDGE_QUERY_REDUCTION_GROUP_FIELDS                            \
  ((type_bridge_query_reduction_group_kind_t)3)

typedef uint32_t type_bridge_query_reduced_value_kind_t;
#define TYPE_BRIDGE_QUERY_REDUCED_COUNT                                     \
  ((type_bridge_query_reduced_value_kind_t)1)
#define TYPE_BRIDGE_QUERY_REDUCED_INTEGER                                   \
  ((type_bridge_query_reduced_value_kind_t)2)
#define TYPE_BRIDGE_QUERY_REDUCED_DOUBLE                                    \
  ((type_bridge_query_reduced_value_kind_t)3)

typedef uint32_t type_bridge_query_function_argument_kind_t;
#define TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENT_BINDING                         \
  ((type_bridge_query_function_argument_kind_t)1)
#define TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENT_VALUE                           \
  ((type_bridge_query_function_argument_kind_t)2)
#define TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENT_CALL                            \
  ((type_bridge_query_function_argument_kind_t)3)

/*
 * Every generated nominal argument witness is ABI-layout-identical to this
 * common descriptor. Binding, projected scalar, and prior scalar-call operands
 * are checked by retained session and actual value domain; they do not claim
 * originating-function provenance.
 */
typedef struct type_bridge_query_function_argument_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_query_function_argument_kind_t kind;
  uint32_t reserved0;
  const type_bridge_query_binding_t *binding;
  const type_bridge_query_function_value_t *value;
  const type_bridge_query_function_call_t *call;
  uint64_t reserved[4];
} type_bridge_query_function_argument_v1_t;

/*
 * `members` is a static table in projected FunctionSignature parameter order.
 * Each strictly increasing, non-overlapping offset identifies one by-value
 * common-layout nominal witness within `args`; native code byte-reads those
 * witnesses directly, so generated wrappers need no schema-sized local array.
 */
typedef struct type_bridge_query_function_argument_member_v1 {
  uint32_t struct_size;
  uint32_t version;
  size_t args_offset;
  uint64_t reserved[4];
} type_bridge_query_function_argument_member_v1_t;

/* Common prefix of every generated per-function arguments struct. */
typedef struct type_bridge_query_function_arguments_header_v1 {
  uint32_t struct_size;
  uint32_t version;
  uint64_t reserved[4];
} type_bridge_query_function_arguments_header_v1_t;

typedef struct type_bridge_query_function_arguments_graph_v1 {
  uint32_t struct_size;
  uint32_t version;
  const void *args;
  size_t args_size;
  const type_bridge_query_function_argument_member_v1_t *members;
  size_t member_count;
  uint64_t reserved[3];
} type_bridge_query_function_arguments_graph_v1_t;

/*
 * Graphs through TYPE_BRIDGE_QUERY_FUNCTION_ARGUMENT_MAX members are fully
 * traversed and alias-fenced. A larger member table or hosted object exceeds
 * the safe traversal ceiling and returns RESOURCE_LIMIT read-only: output
 * slots and diagnostics are not initialized, so unwalked input bytes cannot
 * be corrupted through a hostile output alias.
 */

typedef struct type_bridge_query_order_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_query_field_t *field;
  const type_bridge_projected_token_v1_t *expected_field;
  type_bridge_query_sort_direction_t direction;
  uint32_t reserved_missing; /* must be zero */
  uint32_t reserved0;
  uint64_t reserved[4];
} type_bridge_query_order_descriptor_v1_t;

typedef struct type_bridge_query_selection_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_query_binding_t *binding;
  const type_bridge_projected_token_v1_t *expected_model;
  type_bridge_query_match_mode_t expected_mode;
  type_bridge_query_selection_kind_t kind;
  uint8_t distinct;
  uint8_t reserved0[7];
  const type_bridge_query_order_t *const *sorts;
  size_t sort_count;
  uint64_t reserved[4];
} type_bridge_query_selection_descriptor_v1_t;

typedef struct type_bridge_query_shape_slot_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_query_selection_t *selection;
  const type_bridge_projected_token_v1_t *expected_model;
  type_bridge_query_match_mode_t expected_mode;
  type_bridge_query_selection_kind_t expected_kind;
  uint32_t reserved0;
  type_bridge_byte_view_t name;
  uint64_t reserved[4];
} type_bridge_query_shape_slot_v1_t;

typedef struct type_bridge_query_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_query_shape_kind_t shape_kind;
  uint32_t reserved0;
  const type_bridge_query_shape_slot_v1_t *slots;
  size_t slot_count;
  uint64_t reserved[4];
} type_bridge_query_descriptor_v1_t;

typedef struct type_bridge_query_reducer_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_query_reducer_kind_t kind;
  uint32_t reserved0;
  const type_bridge_query_field_t *input;
  const type_bridge_projected_token_v1_t *expected_field;
  uint64_t reserved[4];
} type_bridge_query_reducer_v1_t;

typedef struct type_bridge_query_field_reference_v1 {
  uint32_t struct_size;
  uint32_t version;
  const type_bridge_query_field_t *field;
  const type_bridge_projected_token_v1_t *expected_field;
  uint64_t reserved[4];
} type_bridge_query_field_reference_v1_t;

typedef struct type_bridge_query_terminal_descriptor_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_query_terminal_kind_t kind;
  type_bridge_query_row_cardinality_t cardinality;
  const type_bridge_query_binding_t *root;
  const type_bridge_projected_token_v1_t *expected_root_model;
  type_bridge_query_match_mode_t expected_root_mode;
  uint32_t reserved1;
  const type_bridge_query_order_t *const *sorts;
  size_t sort_count;
  uint64_t offset;
  uint64_t limit;
  uint8_t include_total;
  uint8_t reserved0[7];
  const type_bridge_query_binding_t *group_binding;
  const type_bridge_projected_token_v1_t *expected_group_model;
  type_bridge_query_match_mode_t expected_group_mode;
  uint32_t reserved2;
  const type_bridge_query_field_reference_v1_t *group_fields;
  size_t group_field_count;
  const type_bridge_query_reducer_v1_t *reducers;
  size_t reducer_count;
  uint64_t reserved[4];
} type_bridge_query_terminal_descriptor_v1_t;

typedef struct type_bridge_query_page_metadata_v1 {
  uint32_t struct_size;
  uint32_t version;
  uint64_t offset;
  uint64_t limit;
  uint8_t has_total;
  uint8_t reserved0[7];
  uint64_t total;
  uint64_t reserved[4];
} type_bridge_query_page_metadata_v1_t;

typedef struct type_bridge_query_reduced_value_metadata_v1 {
  uint32_t struct_size;
  uint32_t version;
  type_bridge_query_reduced_value_kind_t kind;
  uint8_t present;
  uint8_t reserved0[3];
  uint64_t reserved[4];
} type_bridge_query_reduced_value_metadata_v1_t;

/*
 * Transaction opens borrow the exact package authority retained by the
 * database; the original package handle may already be closed. Read and write
 * handles are distinct C types. Model operations will borrow these handles;
 * commit, rollback and close consume them; rollback_keep preserves them on
 * success. A commit cancelled before
 * dispatch leaves the write handle live. Once commit dispatch begins, success
 * or the classified provider outcome consumes the handle. Active write close
 * rolls back; read close closes without commit. Every operation on one mutable
 * transaction handle, including its terminal, requires exclusive serialized
 * caller access. If a borrowed provider operation panics, the ABI contains the
 * panic and poisons that C transaction handle. A poisoned handle rejects all
 * later CRUD and write commit before provider I/O; read close and write
 * rollback/close remain permitted and consume the handle normally.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_close(
    type_bridge_read_transaction_t **transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_rollback(
    type_bridge_write_transaction_t **transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* ABI 1.7: successful rollback preserves the same handle for more work.
 * Provider rollback failure consumes the handle; preflight failure retains it.
 * A null owner slot is an idempotent success.
 * A successful rollback also clears a prior borrowed-operation poison state.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_rollback_keep(
    type_bridge_write_transaction_t **transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_close(
    type_bridge_write_transaction_t **transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/*
 * ABI 1.7: deferred transactions. A plan is decoded from canonical
 * query-plan/v3 bytes under declared schema bytes; C never serializes plans.
 * Staging sends nothing. A staged transaction is a reusable logical
 * transaction: commit sends every staged plan in one provider transaction,
 * and commit and rollback keep the handle usable until close, the only
 * release. After every commit outcome the handle stages new work;
 * committing with nothing staged is a no-op success. After
 * TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN (such as a lost proxy reply) the
 * writes may have applied, and the caller reads the database to find out;
 * after COMMIT_REJECTED or COMMIT_CONFLICT nothing applied.
 * Rollback discards staged plans. Stage, commit and rollback on a null handle
 * return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT; close and the frees accept a
 * null owner and clear the owner they release. The open handle keeps its
 * database busy (TYPE_BRIDGE_STATUS_IN_USE on database close) until close.
 * A contained panic during commit poisons the handle: stage and commit
 * then return TYPE_BRIDGE_STATUS_EXECUTION_FAILED with
 * c_transaction_poisoned; rollback recovers it and close releases it.
 * Pending answers and plans outlive the transaction that staged them.
 *
 * Output slots may be unaligned. Outputs that overlap each other, an input
 * buffer, an input handle or bytes it retains return
 * TYPE_BRIDGE_STATUS_INVALID_ARGUMENT before anything is written; otherwise
 * every non-null output is cleared first.
 */
typedef struct type_bridge_plan type_bridge_plan_t;
typedef struct type_bridge_pending type_bridge_pending_t;

typedef enum type_bridge_plan_answer_kind {
    TYPE_BRIDGE_PLAN_ANSWER_ROWS = 1,
    TYPE_BRIDGE_PLAN_ANSWER_COUNT = 2,
    TYPE_BRIDGE_PLAN_ANSWER_EXISTS = 3,
    TYPE_BRIDGE_PLAN_ANSWER_MATCHED = 4,
    TYPE_BRIDGE_PLAN_ANSWER_DOCUMENTS = 5
} type_bridge_plan_answer_kind_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_decode(
    const uint8_t *schema, size_t schema_len,
    const uint8_t *plan, size_t plan_len,
    type_bridge_plan_t **out_plan,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Reports the canonical length in out_len; a null or short buffer returns
 * TYPE_BRIDGE_STATUS_RESOURCE_LIMIT without writing bytes. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_canonical_bytes(
    const type_bridge_plan_t *plan, uint8_t *buffer, size_t capacity,
    size_t *out_len);
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_plan_free(type_bridge_plan_t **plan);
#define TYPE_BRIDGE_STAGED_TRANSACTION_OPTIONS_VERSION UINT32_C(1)
typedef struct type_bridge_staged_transaction_options {
    uint32_t struct_size;
    uint32_t version;
    int64_t timeout_milliseconds;
    uint32_t collect_phase_timestamps;
} type_bridge_staged_transaction_options_t;

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_transaction_with_options(
    const type_bridge_database_t *database, uint32_t kind,
    const type_bridge_staged_transaction_options_t *options,
    type_bridge_staged_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_transaction_stage(
    type_bridge_staged_transaction_t *transaction,
    const type_bridge_plan_t *plan,
    type_bridge_pending_t **out_pending,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Rows and documents report their count as the value; exists reports 0 or 1. Before a
 * commit this returns TYPE_BRIDGE_STATUS_IN_USE; after a failed commit,
 * rollback or close it returns TYPE_BRIDGE_STATUS_EXECUTION_FAILED. A
 * non-OK status leaves both outputs zero. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_answer(
    const type_bridge_pending_t *pending,
    type_bridge_plan_answer_kind_t *out_kind, uint64_t *out_value);
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_pending_free(type_bridge_pending_t **pending);

/* ABI 1.8: immutable borrowed answer cursors. Every cursor and returned
 * byte view expires at pending_free; the transaction and plan may be freed
 * earlier. Getters allocate nothing. Null/foreign cursor kinds, wrong value
 * kinds, unknown fields and out-of-range indices return INVALID_ARGUMENT.
 * Pending cursors return IN_USE before commit and EXECUTION_FAILED after
 * a failed commit/rollback/close. Disjoint outputs are zeroed on errors;
 * outputs overlapping inputs or retained answer bytes are rejected untouched.
 * Double outputs are IEEE-754 bits; boolean outputs are 0/1; temporal and
 * decimal outputs borrow canonical UTF-8 text. Row getters take the projected
 * variable name, without '$'. Thing/absent/list row cells have no scalar getter.
 */
typedef struct type_bridge_document type_bridge_document_t;
typedef struct type_bridge_row type_bridge_row_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_document_count(const type_bridge_pending_t *pending, size_t *out_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_document(const type_bridge_pending_t *pending, size_t index, const type_bridge_document_t **out_document);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_row_count(const type_bridge_pending_t *pending, size_t *out_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_row(const type_bridge_pending_t *pending, size_t index, const type_bridge_row_t **out_row);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_iid(const type_bridge_document_t *doc, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_type(const type_bridge_document_t *doc, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_count(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t *out_count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_kind(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_value_kind_t *out_kind);
/* Optional absent players return OK and a null cursor. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_role(const type_bridge_document_t *doc, size_t index, const type_bridge_document_t **out_player);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_kind(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_value_kind_t *out_kind);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_string(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_string(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_integer_64(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, int64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_integer_64(const type_bridge_row_t *row, type_bridge_byte_view_t variable, int64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_double_64(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, uint64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_double_64(const type_bridge_row_t *row, type_bridge_byte_view_t variable, uint64_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_boolean(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, uint8_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_boolean(const type_bridge_row_t *row, type_bridge_byte_view_t variable, uint8_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_date(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_date(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_datetime(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_datetime(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_datetime_tz(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_datetime_tz(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_decimal(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_decimal(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_document_attribute_duration(const type_bridge_document_t *doc, type_bridge_byte_view_t label, size_t index, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_row_value_duration(const type_bridge_row_t *row, type_bridge_byte_view_t variable, type_bridge_byte_view_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_new_with_package(const type_bridge_schema_package_t *package,
                                          const type_bridge_plan_options_t *options,
                                          type_bridge_plan_builder_t **out_builder);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_new(type_bridge_plan_builder_t **out_builder);

/* Generated nominal handles borrow their recording through builder_free.
 * Check origin before using a dense binding id; recording is never dereferenced.
 * A failed check keeps the builder's first typed diagnostic. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_check_handle(type_bridge_plan_builder_t *builder,
                                       const type_bridge_plan_builder_t *recording,
                                       uint32_t binding);

/* Identities: kind is TYPE_BRIDGE_PLAN_THING_*; owns and role take a
 * registered type id (role takes the declaring relation). */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_type(type_bridge_plan_builder_t *builder,
                              uint32_t kind, type_bridge_byte_view_t label,
                              uint32_t *out_type);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_owns(type_bridge_plan_builder_t *builder,
                              uint32_t owner_type,
                              type_bridge_byte_view_t attribute,
                              uint32_t *out_field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_role(type_bridge_plan_builder_t *builder,
                              uint32_t relation_type,
                              type_bridge_byte_view_t role,
                              uint32_t *out_role);

/* Values: ids usable as TYPE_BRIDGE_PLAN_OPERAND_VALUE and as row cells. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_string(type_bridge_plan_builder_t *builder,
                                      type_bridge_byte_view_t input,
                                      uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_integer_64(type_bridge_plan_builder_t *builder,
                                          int64_t input,
                                          uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_double_64(type_bridge_plan_builder_t *builder,
                                         uint64_t input_bits,
                                         uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_boolean(type_bridge_plan_builder_t *builder,
                                       uint8_t input, uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_date(type_bridge_plan_builder_t *builder,
                                    type_bridge_byte_view_t input,
                                    uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_datetime(type_bridge_plan_builder_t *builder,
                                        type_bridge_byte_view_t input,
                                        uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_datetime_tz(type_bridge_plan_builder_t *builder,
                                           type_bridge_byte_view_t input,
                                           uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_decimal(type_bridge_plan_builder_t *builder,
                                       type_bridge_byte_view_t input,
                                       uint32_t *out_value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_value_duration(type_bridge_plan_builder_t *builder,
                                        type_bridge_byte_view_t input,
                                        uint32_t *out_value);

/* Match. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_exact(type_bridge_plan_builder_t *builder,
                               uint32_t type, uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_subtypes(type_bridge_plan_builder_t *builder,
                                  uint32_t type, uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_field(type_bridge_plan_builder_t *builder,
                               uint32_t owner, uint32_t field,
                               uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_links(type_bridge_plan_builder_t *builder,
                               uint32_t relation, uint32_t role,
                               uint32_t player);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_compare(type_bridge_plan_builder_t *builder,
                                 uint32_t left_kind, uint32_t left,
                                 uint32_t comparator, uint32_t right_kind,
                                 uint32_t right);
/* value_type is a type_bridge_projected_value_kind_t; optional is 0 or 1. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_input(type_bridge_plan_builder_t *builder,
                               type_bridge_byte_view_t name,
                               type_bridge_projected_value_kind_t value_type,
                               uint8_t optional, uint32_t *out_input);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_let(type_bridge_plan_builder_t *builder,
                             type_bridge_byte_view_t name, uint32_t kind,
                             uint32_t id, uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_expr_arith(type_bridge_plan_builder_t *builder,
                                    uint32_t op, uint32_t left_kind,
                                    uint32_t left, uint32_t right_kind,
                                    uint32_t right, uint32_t *out_expr);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_expr_call(type_bridge_plan_builder_t *builder,
                                   uint32_t function, uint32_t first_kind,
                                   uint32_t first, uint32_t second_kind,
                                   uint32_t second, uint32_t *out_expr);

/* Write. Field and player calls on a thing require an insert or put
 * binding; update and thing_field take a plain operand. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_update(type_bridge_plan_builder_t *builder,
                                uint32_t owner, uint32_t field,
                                uint32_t operand_kind, uint32_t operand);
/* Add a player without replacing existing players. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_link(type_bridge_plan_builder_t *builder,
                              uint32_t relation, uint32_t role, uint32_t player);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_update_player(type_bridge_plan_builder_t *builder,
                                       uint32_t relation, uint32_t role,
                                       uint32_t player);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_insert(type_bridge_plan_builder_t *builder,
                                uint32_t type, uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_put(type_bridge_plan_builder_t *builder,
                             uint32_t type, uint32_t *out_binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_thing_field(type_bridge_plan_builder_t *builder,
                                     uint32_t thing, uint32_t field,
                                     uint32_t operand_kind, uint32_t operand);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_thing_player(type_bridge_plan_builder_t *builder,
                                      uint32_t thing, uint32_t role,
                                      uint32_t player);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_delete(type_bridge_plan_builder_t *builder,
                                uint32_t thing);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_delete_field(type_bridge_plan_builder_t *builder,
                                      uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_delete_player(type_bridge_plan_builder_t *builder,
                                       uint32_t relation, uint32_t role,
                                       uint32_t player);

/* Generated bulk calls pass ownership metadata once and consume scalar cells
 * directly. value_type uses type_bridge_projected_value_kind_t. Cells are
 * row-major; present is 0 or 1. Present cells initialize the union member selected
 * by their column (integer for integer_64, double_value for double, boolean for bool,
 * text for other domains). All arrays/views remain readable for this call.
 * Absent cells do not read their union. No literal registry entry is created.
 * Present text requires non-NULL data, even for an empty string. NULL/zero
 * present text records an invalid-value fault, retained for build diagnostics.
 * Generated optional const char* members use bool has_<field>: NULL with has_
 * true is invalid, while has_ false omits the ownership without reading it. */
typedef struct type_bridge_plan_bulk_column {
  uint32_t field;
  int32_t value_type;
} type_bridge_plan_bulk_column_t;
typedef union type_bridge_plan_bulk_literal {
  int64_t integer;
  double double_value;
  uint8_t boolean;
  type_bridge_byte_view_t text;
} type_bridge_plan_bulk_literal_t;
typedef struct type_bridge_plan_bulk_cell {
  uint8_t present;
  type_bridge_plan_bulk_literal_t value;
} type_bridge_plan_bulk_cell_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_model_rows(type_bridge_plan_builder_t *builder,
                                    uint32_t thing,
                                    const type_bridge_plan_bulk_column_t *columns,
                                    size_t column_count,
                                    const type_bridge_plan_bulk_cell_t *cells,
                                    size_t row_count);

/* Generated-only raw host-row layout: int64_t, double, bool, const char*.
 * SIZE_MAX presence_offset marks a required value; otherwise it is offsetof(bool has_field).
 * Offsets, host alignment, row_size and complete row extents are checked before
 * any payload read or recording. Rows and pointed-to strings are borrowed only
 * for this call and copied into the recording. A false flag never reads payload;
 * true with a NULL string is a sticky value fault. No temporary cell frame. */
typedef struct type_bridge_plan_bulk_host_column {
  uint32_t field;
  int32_t value_type;
  size_t value_offset;
  size_t presence_offset;
} type_bridge_plan_bulk_host_column_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_model_host_rows(type_bridge_plan_builder_t *builder,
                                         uint32_t thing,
                                         const type_bridge_plan_bulk_host_column_t *columns,
                                         size_t column_count, const void *rows,
                                         size_t row_count, size_t row_size);

/* Restrict a matched thing by canonical IID; core owns IID validation. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_by_iid(type_bridge_plan_builder_t *builder,
                                uint32_t owner, type_bridge_byte_view_t iid);

/* Rows, output and build. A row holds one value id (or
 * TYPE_BRIDGE_PLAN_VALUE_ABSENT) per input column, in column order. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_row(type_bridge_plan_builder_t *builder,
                             const uint32_t *values, size_t count);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_returning(type_bridge_plan_builder_t *builder,
                                   const uint32_t *bindings, size_t count);
/* Bare roles are required; set required=false to permit an absent player. */
typedef struct type_bridge_fetch_role {
  uint32_t role;
  bool required;
} type_bridge_fetch_role_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_fetch(type_bridge_plan_builder_t *builder,
                               uint32_t thing,
                               const type_bridge_fetch_role_t *roles,
                               size_t n_roles);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_count(type_bridge_plan_builder_t *builder);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_exists(type_bridge_plan_builder_t *builder);
/* A frozen recording rejects mutations; lazy read-only field getters remain valid.
 * Diagnostics snapshots the latest rejection without clearing it (initially empty). */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_require_open(type_bridge_plan_builder_t *builder);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_diagnostics(const type_bridge_plan_builder_t *builder,
                                     type_bridge_execution_diagnostics_t **out_diagnostics);
/* Validates against the package's compiled declared schema and managed
 * semantics, as the Rust SDK builds against its generated package.
 * A bound recording requires its captured package brand; a separate package
 * handle with identical fingerprints is accepted. Raw unbound builders retain
 * explicit-package validation. A package mismatch does not poison the builder. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_build(const type_bridge_plan_builder_t *builder,
                               const type_bridge_schema_package_t *package,
                               type_bridge_plan_t **out_plan,
                               type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_hold(type_bridge_plan_builder_t *builder,
                              uint32_t kind, uint32_t binding,
                              uint32_t model_ordinal, uint32_t *out_selection);
/* Inspect the exact held typed selection (the recording/selection fields of a
 * generated plan marker). Reuses the cached program used by typed staging and
 * freezes the recording. Returns an owned plan for canonical_bytes/explain;
 * free it with type_bridge_plan_free. It may outlive the builder. Split, empty,
 * and multi-plan programs return plan_batch_split; inspect their TRACE events.
 * Output slots must be disjoint and must not overlap the builder or its inputs. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_builder_selection_plan(
    type_bridge_plan_builder_t *builder, uint32_t selection,
    type_bridge_plan_t **out_plan,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_transaction_stage_selection(
    type_bridge_staged_transaction_t *transaction,
    type_bridge_plan_builder_t *builder, uint32_t selection,
    type_bridge_pending_t **out_pending,
    type_bridge_execution_diagnostics_t **out_diagnostics);

typedef struct type_bridge_matched_pending type_bridge_matched_pending_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_matched(type_bridge_plan_builder_t *builder, type_bridge_matched_plan_t *out_plan);
static inline type_bridge_status_t type_bridge_matched_stage(type_bridge_staged_transaction_t *tx, type_bridge_matched_plan_t plan, type_bridge_matched_pending_t **out_pending, type_bridge_execution_diagnostics_t **diagnostics) { return type_bridge_staged_transaction_stage_selection(tx, plan.recording, plan.selection, (type_bridge_pending_t **)out_pending, diagnostics); }
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_matched_pending_result(const type_bridge_matched_pending_t *pending, uint64_t *out_value);
static inline void type_bridge_matched_pending_free(type_bridge_matched_pending_t **pending) { type_bridge_pending_free((type_bridge_pending_t **)pending); }
typedef struct type_bridge_count_pending type_bridge_count_pending_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_count(type_bridge_plan_builder_t *builder, type_bridge_count_plan_t *out_plan);
static inline type_bridge_status_t type_bridge_count_stage(type_bridge_staged_transaction_t *tx, type_bridge_count_plan_t plan, type_bridge_count_pending_t **out_pending, type_bridge_execution_diagnostics_t **diagnostics) { return type_bridge_staged_transaction_stage_selection(tx, plan.recording, plan.selection, (type_bridge_pending_t **)out_pending, diagnostics); }
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_count_pending_result(const type_bridge_count_pending_t *pending, uint64_t *out_value);
static inline void type_bridge_count_pending_free(type_bridge_count_pending_t **pending) { type_bridge_pending_free((type_bridge_pending_t **)pending); }
typedef struct type_bridge_exists_pending type_bridge_exists_pending_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_exists(type_bridge_plan_builder_t *builder, type_bridge_exists_plan_t *out_plan);
static inline type_bridge_status_t type_bridge_exists_stage(type_bridge_staged_transaction_t *tx, type_bridge_exists_plan_t plan, type_bridge_exists_pending_t **out_pending, type_bridge_execution_diagnostics_t **diagnostics) { return type_bridge_staged_transaction_stage_selection(tx, plan.recording, plan.selection, (type_bridge_pending_t **)out_pending, diagnostics); }
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_exists_pending_result(const type_bridge_exists_pending_t *pending, bool *out_value);
static inline void type_bridge_exists_pending_free(type_bridge_exists_pending_t **pending) { type_bridge_pending_free((type_bridge_pending_t **)pending); }

/* Owned authored-model result; all model/string views borrow its lifetime.
 * Freeing an owner invalidates every view obtained from that owner, including
 * nested role-player views. Text is canonical NUL-terminated UTF-8; an embedded
 * NUL is reported as c_plan_view_embedded_nul when constructing the result. */
typedef struct type_bridge_plan_result type_bridge_plan_result_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_plan_result(const type_bridge_pending_t *pending,
                                type_bridge_plan_result_t **out_result,
                                type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API void TYPE_BRIDGE_CALL
type_bridge_plan_result_free(type_bridge_plan_result_t **result);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_result_count(const type_bridge_plan_result_t *result, size_t *out_count);
/* Copy one generated root view; nested pointers borrow result. The exact
 * model token, layout digest admitted at plan_open, and sizeof(view) must match. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_result_view(const type_bridge_plan_result_t *result, size_t row,
                             const type_bridge_projected_token_v1_t *model,
                             void *out_view, size_t view_size);
TYPE_BRIDGE_API tb_integer_64_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_integer_64_t value);
TYPE_BRIDGE_API tb_double_64_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_double_64_t value);
TYPE_BRIDGE_API tb_bool_t TYPE_BRIDGE_CALL type_bridge_plan_bool_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_bool_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_bool_t value);
TYPE_BRIDGE_API tb_string_t TYPE_BRIDGE_CALL type_bridge_plan_string_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_string_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_string_t value);
TYPE_BRIDGE_API tb_date_t TYPE_BRIDGE_CALL type_bridge_plan_date_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_date_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_date_t value);
TYPE_BRIDGE_API tb_datetime_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_t value);
TYPE_BRIDGE_API tb_datetime_tz_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_tz_t value);
TYPE_BRIDGE_API tb_decimal_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_decimal_t value);
TYPE_BRIDGE_API tb_duration_t TYPE_BRIDGE_CALL type_bridge_plan_duration_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_duration_set(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_duration_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_integer_64_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_integer_64_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_integer_64_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_double_64_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_double_64_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_double_64_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_bool_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_bool_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_bool_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_bool_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_string_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_string_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_string_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_string_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_date_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_date_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_date_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_date_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_tz_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_datetime_tz_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_datetime_tz_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_decimal_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_decimal_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_decimal_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_duration_create_field(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_duration_t value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_duration_key(type_bridge_plan_builder_t *builder, uint32_t owner, uint32_t field, tb_duration_t value);
typedef struct type_bridge_rows_pending type_bridge_rows_pending_t;
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_model_column(type_bridge_plan_builder_t *recording, uint32_t binding, uint32_t model_ordinal);
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_integer_64_column(tb_integer_64_t value);
static inline type_bridge_plan_column_t tb_integer_64_column(tb_integer_64_t value) { return type_bridge_plan_integer_64_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_double_64_column(tb_double_64_t value);
static inline type_bridge_plan_column_t tb_double_64_column(tb_double_64_t value) { return type_bridge_plan_double_64_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_bool_column(tb_bool_t value);
static inline type_bridge_plan_column_t tb_bool_column(tb_bool_t value) { return type_bridge_plan_bool_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_string_column(tb_string_t value);
static inline type_bridge_plan_column_t tb_string_column(tb_string_t value) { return type_bridge_plan_string_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_date_column(tb_date_t value);
static inline type_bridge_plan_column_t tb_date_column(tb_date_t value) { return type_bridge_plan_date_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_column(tb_datetime_t value);
static inline type_bridge_plan_column_t tb_datetime_column(tb_datetime_t value) { return type_bridge_plan_datetime_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_datetime_tz_column(tb_datetime_tz_t value);
static inline type_bridge_plan_column_t tb_datetime_tz_column(tb_datetime_tz_t value) { return type_bridge_plan_datetime_tz_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_decimal_column(tb_decimal_t value);
static inline type_bridge_plan_column_t tb_decimal_column(tb_decimal_t value) { return type_bridge_plan_decimal_column(value); }
TYPE_BRIDGE_API type_bridge_plan_column_t TYPE_BRIDGE_CALL
type_bridge_plan_duration_column(tb_duration_t value);
static inline type_bridge_plan_column_t tb_duration_column(tb_duration_t value) { return type_bridge_plan_duration_column(value); }
/* Invalid extents or oversized column arrays fail preflight without touching out_plan. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_plan_returning(type_bridge_plan_builder_t *recording, const type_bridge_plan_column_t *columns, size_t count, type_bridge_rows_plan_t *out_plan);
static inline type_bridge_status_t type_bridge_rows_stage(type_bridge_staged_transaction_t *tx, type_bridge_rows_plan_t plan, type_bridge_rows_pending_t **out_pending, type_bridge_execution_diagnostics_t **diagnostics) { return type_bridge_staged_transaction_stage_selection(tx, plan.recording, plan.selection, (type_bridge_pending_t **)out_pending, diagnostics); }
static inline void type_bridge_rows_pending_free(type_bridge_rows_pending_t **pending) { type_bridge_pending_free((type_bridge_pending_t **)pending); }
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_rows_pending_result(const type_bridge_rows_pending_t *pending, type_bridge_rows_result_t **out_result, type_bridge_execution_diagnostics_t **out_diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_require(type_bridge_plan_builder_t *builder, tb_cond_t condition);

/*
 * Immutable typed queries accept generated tokens only and keep all plans
 * opaque. TYPE_BRIDGE_QUERY_TERMINAL_FIRST is an explicit bounded-many
 * fetch with offset zero and limit one; it returns a rows result containing
 * zero or one row. TYPE_BRIDGE_QUERY_TERMINAL_ROWS with cardinality
 * TYPE_BRIDGE_QUERY_ROWS_EXACTLY_ONE is the distinct exactly-one terminal.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_session_open(const type_bridge_schema_package_t *package,
    type_bridge_query_session_t **out_session,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/*
 * ABI 1.7: open a session whose queries are validated, encoded, and executed
 * under caller-supplied query limits. NULL overrides with a zero count select
 * the canonical defaults. An unknown name, a repeated name, or an unsupported
 * value returns TYPE_BRIDGE_STATUS_INVALID_ARGUMENT and opens nothing.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_session_open_with_limits(
    const type_bridge_schema_package_t *package,
    const type_bridge_query_limit_override_v1_t *overrides,
    size_t override_count,
    type_bridge_query_session_t **out_session,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_session_close(type_bridge_query_session_t **session);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_binding_open(const type_bridge_query_session_t *session,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_query_match_mode_t mode, type_bridge_query_binding_t **out_binding,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_binding_close(type_bridge_query_binding_t **binding);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_open(const type_bridge_query_binding_t *binding,
    const type_bridge_projected_token_v1_t *field,
    type_bridge_query_field_t **out_field,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_close(type_bridge_query_field_t **field);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_role_open(const type_bridge_query_binding_t *binding,
    const type_bridge_projected_token_v1_t *role,
    type_bridge_query_role_t **out_role,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_role_close(type_bridge_query_role_t **role);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_open(const type_bridge_query_session_t *session,
    const type_bridge_projected_token_v1_t *function,
    type_bridge_query_function_t **out_function,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_close(type_bridge_query_function_t **function);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_value_open(
    const type_bridge_query_session_t *session,
    const type_bridge_projected_value_t *value,
    type_bridge_query_function_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_value_close(
    type_bridge_query_function_value_t **value);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_call_open(
    const type_bridge_query_function_t *function,
    const type_bridge_projected_token_v1_t *expected_function,
    const type_bridge_query_function_arguments_graph_v1_t *arguments,
    type_bridge_query_function_call_t **out_call,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_call_close(type_bridge_query_function_call_t **call);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_call_compare_field(
    const type_bridge_query_function_call_t *call,
    type_bridge_query_comparison_t comparison,
    const type_bridge_query_field_t *field,
    const type_bridge_projected_token_v1_t *expected_field,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_call_compare_value(
    const type_bridge_query_function_call_t *call,
    type_bridge_query_comparison_t comparison,
    const type_bridge_query_function_value_t *value,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_function_call_compare_call(
    const type_bridge_query_function_call_t *call,
    type_bridge_query_comparison_t comparison,
    const type_bridge_query_function_call_t *other,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_compare_function(
    const type_bridge_query_field_t *field,
    const type_bridge_projected_token_v1_t *expected_field,
    type_bridge_query_comparison_t comparison,
    const type_bridge_query_function_call_t *call,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_binding_iid(const type_bridge_query_binding_t *binding,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode, const type_bridge_iid_t *iid,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_binding_iid_in(const type_bridge_query_binding_t *binding,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode,
    const type_bridge_iid_t *const *iids, size_t iid_count,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_compare_value(const type_bridge_query_field_t *field,
    const type_bridge_projected_token_v1_t *expected_field,
    type_bridge_query_comparison_t comparison,
    const type_bridge_projected_value_t *value,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_compare_field(const type_bridge_query_field_t *left,
    const type_bridge_projected_token_v1_t *expected_left,
    type_bridge_query_comparison_t comparison,
    const type_bridge_query_field_t *right,
    const type_bridge_projected_token_v1_t *expected_right,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_field_presence(const type_bridge_query_field_t *field,
    const type_bridge_projected_token_v1_t *expected_field, uint8_t present,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_role_links(const type_bridge_query_role_t *role,
    const type_bridge_projected_token_v1_t *expected_role,
    const type_bridge_query_binding_t *player,
    const type_bridge_projected_token_v1_t *expected_player_model,
    type_bridge_query_match_mode_t expected_player_mode,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_session_reachable(const type_bridge_query_session_t *session,
    const type_bridge_projected_token_v1_t *relation,
    const type_bridge_projected_token_v1_t *role_from,
    const type_bridge_projected_token_v1_t *role_to,
    const type_bridge_query_binding_t *source,
    const type_bridge_projected_token_v1_t *expected_source_model,
    type_bridge_query_match_mode_t expected_source_mode,
    const type_bridge_query_binding_t *target,
    const type_bridge_projected_token_v1_t *expected_target_model,
    type_bridge_query_match_mode_t expected_target_mode, uint8_t min_depth,
    uint8_t max_depth, type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_predicate_combine(type_bridge_query_predicate_combine_t operation,
    const type_bridge_query_predicate_t *left,
    const type_bridge_query_predicate_t *right,
    type_bridge_query_predicate_t **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_predicate_close(type_bridge_query_predicate_t **predicate);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_order_open(
    const type_bridge_query_order_descriptor_v1_t *descriptor,
    type_bridge_query_order_t **out_order,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_order_close(type_bridge_query_order_t **order);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_selection_open(
    const type_bridge_query_selection_descriptor_v1_t *descriptor,
    type_bridge_query_selection_t **out_selection,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_selection_close(type_bridge_query_selection_t **selection);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_open(const type_bridge_query_session_t *session,
    const type_bridge_query_descriptor_v1_t *descriptor,
    type_bridge_query_t **out_query,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Match an additional binding without adding it to the selected output. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_match(const type_bridge_query_t *query,
    const type_bridge_query_binding_t *binding,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode, type_bridge_query_t **out_query,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_where(const type_bridge_query_t *query,
    const type_bridge_query_predicate_t *predicate,
    type_bridge_query_t **out_query,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_allow_cross_join(const type_bridge_query_t *query,
    const type_bridge_query_binding_t *left,
    const type_bridge_projected_token_v1_t *expected_left_model,
    type_bridge_query_match_mode_t expected_left_mode,
    const type_bridge_query_binding_t *right,
    const type_bridge_projected_token_v1_t *expected_right_model,
    type_bridge_query_match_mode_t expected_right_mode,
    type_bridge_query_t **out_query,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_close(type_bridge_query_t **query);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_terminal_open(const type_bridge_query_t *query,
    const type_bridge_query_terminal_descriptor_v1_t *descriptor,
    type_bridge_query_terminal_t **out_terminal,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_terminal_close(type_bridge_query_terminal_t **terminal);
/* ABI 1.11: stage an immutable typed terminal on a database or proxy
 * transaction. NULL limits use defaults; kind, package, budget, cancellation
 * and output-alias fences match execute. Manager terminals are unsupported.
 * No provider transaction opens until commit. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_staged_query_stage(
    type_bridge_staged_transaction_t *transaction,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_pending_t **out_pending,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* IN_USE before commit, with NULL outputs. After commit, returns an owned
 * query result using the existing accessors. Authoring handles, transaction,
 * and pending may close independently; free pending with type_bridge_pending_free.
 * Repeated reads share the materialized projection. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_pending_query_result(const type_bridge_pending_t *pending,
    type_bridge_query_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_query_execute(const type_bridge_database_t *database,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_query_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_query_execute(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_query_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* ABI 1.7: a deferred transaction on the proxy. Open fetches the server's
 * staged advertisement, which must name the connection's executor and reply
 * key; nothing else is sent until commit, one signed exchange carrying every
 * staged plan. The transaction may outlive the connection; stage, commit,
 * rollback and close are those of
 * type_bridge_database_transaction. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_transaction_with_options(
    const type_bridge_proxy_connection_t *proxy, uint32_t kind,
    const type_bridge_staged_transaction_options_t *options,
    type_bridge_staged_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Decode canonical plan bytes under the authority, as type_bridge_plan_decode
 * does under its declared schema, and refuse a plan built under another
 * authority with query_plan_managed_semantic_mismatch. Free the plan with
 * type_bridge_plan_free. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_schema_authority_decode_plan(
    const type_bridge_schema_authority_t *authority,
    const uint8_t *plan, size_t plan_len,
    type_bridge_plan_t **out_plan,
    type_bridge_execution_diagnostics_t **out_diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_query_execute(const type_bridge_proxy_connection_t *proxy,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_query_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/*
 * The remote context is the exchange extension point for hosts that own the
 * route to a TypeBridge server: it is not a second session. Terminals come
 * from the same query session, and the context only replaces the built-in
 * route with a caller-driven open/prepare/send/claim/decode exchange; its
 * limits are the connection ceiling every prepared request is constrained by.
 * Caller-transport remote execution performs no hidden network operation.
 * Context open copies and authenticates one capability advertisement against
 * the exact retained generated package. Prepare mints a fresh invocation and
 * owns exact request bytes until pending close. The request view is borrowed
 * from the pending handle. The pending handle reports the maximum response
 * snapshot before caller-owned transport begins. Claim is atomic and one-shot
 * while both pending and claim handles remain explicitly closeable. Decode
 * snapshots at most that reported limit, consumes the claim on every semantic
 * outcome after successful FFI preflight, and returns the same owned result
 * family as direct execution. Preflight and boundary-allocation failures leave
 * the claim recoverable. Cancellation covers local preparation/decode only;
 * caller-owned transport cancellation remains the caller's responsibility.
 */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_context_open(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t advertisement,
    const type_bridge_query_execution_limits_v1_t *limits,
    type_bridge_query_remote_context_t **out_context,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_context_close(
    type_bridge_query_remote_context_t **context);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_prepare(
    const type_bridge_query_remote_context_t *context,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_query_remote_pending_t **out_pending,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_pending_request_bytes(
    const type_bridge_query_remote_pending_t *pending,
    type_bridge_byte_view_t *out_request);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_pending_claim(
    const type_bridge_query_remote_pending_t *pending,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_query_remote_claim_t **out_claim,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_pending_close(
    type_bridge_query_remote_pending_t **pending);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_pending_response_snapshot_limit(
    const type_bridge_query_remote_pending_t *pending, size_t *out_limit);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_claim_decode(
    const type_bridge_query_remote_claim_t *claim,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_byte_view_t response, type_bridge_query_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_remote_claim_close(
    type_bridge_query_remote_claim_t **claim);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_kind(const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t *out_kind);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_row_count(const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_kind, size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_row_slot_count(const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t slot_index,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode,
    type_bridge_query_selection_kind_t expected_kind, size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_row_slot_thing_at(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t slot_index, size_t thing_index,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode,
    type_bridge_query_selection_kind_t expected_kind,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_page_metadata(
    const type_bridge_query_result_t *result,
    type_bridge_query_page_metadata_v1_t *out_metadata,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_count(const type_bridge_query_result_t *result,
    uint64_t *out_count, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_exists(const type_bridge_query_result_t *result,
    uint8_t *out_exists, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_row_count(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_group_kind(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    type_bridge_query_reduction_group_kind_t *out_kind,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_group_thing(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_query_match_mode_t expected_mode,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_group_field_count(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t *out_count, type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_group_field_at(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t field_index,
    const type_bridge_projected_token_v1_t *expected_field,
    type_bridge_projected_value_t **out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_value_metadata(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t value_index,
    type_bridge_query_reduced_value_kind_t expected_value_kind,
    type_bridge_query_reduced_value_metadata_v1_t *out_metadata,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_value_count(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t value_index, uint64_t *out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_value_integer_64(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t value_index, int64_t *out_value,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_reduction_value_double_64_bits(
    const type_bridge_query_result_t *result,
    type_bridge_query_result_kind_t expected_result_kind, size_t row_index,
    size_t value_index, uint64_t *out_bits,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_query_result_close(type_bridge_query_result_t **result);

typedef int32_t type_bridge_projected_batch_operation_t;
#define TYPE_BRIDGE_PROJECTED_BATCH_OPERATION_INSERT                         \
  ((type_bridge_projected_batch_operation_t)1)
#define TYPE_BRIDGE_PROJECTED_BATCH_OPERATION_PUT                            \
  ((type_bridge_projected_batch_operation_t)2)
#define TYPE_BRIDGE_PROJECTED_BATCH_OPERATION_UPDATE                         \
  ((type_bridge_projected_batch_operation_t)3)
#define TYPE_BRIDGE_PROJECTED_BATCH_OPERATION_DELETE                         \
  ((type_bridge_projected_batch_operation_t)4)

typedef struct type_bridge_projected_batch_builder
    type_bridge_projected_batch_builder_t;
typedef struct type_bridge_projected_batch type_bridge_projected_batch_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_open(
    const type_bridge_database_t *database,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_read_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_open(
    const type_bridge_database_t *database,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_write_transaction_t **out_transaction,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_commit(
    type_bridge_write_transaction_t **transaction,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Policy-aware exact entity CRUD. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_insert(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_put(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_get_by_iid(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_update(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_delete_by_iid(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_entity_count(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_entity_get_by_iid(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_entity_count(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_insert(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_put(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_get_by_iid(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_update(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_delete_by_iid(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_entity_count(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Policy-aware exact relation CRUD. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_insert(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_put(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_get_by_iid(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_update(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_delete_by_iid(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_relation_count(
    const type_bridge_database_t *database,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_relation_get_by_iid(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_relation_count(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_insert(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_put(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_get_by_iid(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_update(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_projected_create_t *create,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_delete_by_iid(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_relation_count(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Immutable exact-model manager filters. Each append copies its inputs and
 * returns a new owner; source filters and IID/value owners remain caller-owned.
 * An empty IID list matches none. Comparison tags are QUERY_COMPARE_EQUAL
 * through QUERY_COMPARE_GE (1 through 6). */
typedef struct type_bridge_manager_filter type_bridge_manager_filter_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_open(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_manager_filter_t **out_filter,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_iid(
    const type_bridge_manager_filter_t *source, const type_bridge_iid_t *iid,
    type_bridge_manager_filter_t **out_filter,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_iids(
    const type_bridge_manager_filter_t *source,
    const type_bridge_iid_t *const *iids, size_t length,
    type_bridge_manager_filter_t **out_filter,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_compare(
    const type_bridge_manager_filter_t *source,
    const type_bridge_projected_token_v1_t *field,
    type_bridge_query_comparison_t comparison,
    const type_bridge_projected_value_t *value,
    type_bridge_manager_filter_t **out_filter,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_validate_model(
    const type_bridge_manager_filter_t *filter,
    const type_bridge_manager_filter_t *owner,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_execution_diagnostics_t **diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_filter_close(type_bridge_manager_filter_t **filter);

/* Canonical manager reads share the same plan compiler on every target.
 * Empty IID filters return empty/absent/zero without provider requests. */
typedef struct type_bridge_manager_result type_bridge_manager_result_t;
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_all(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_manager_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_first(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_count(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_exists(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint8_t *out_exists,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_all(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_manager_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_first(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_count(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_exists(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint8_t *out_exists,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_all(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_manager_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_first(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_count(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_exists(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint8_t *out_exists,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_all(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_manager_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_first(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_count(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint64_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_exists(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    uint8_t *out_exists,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_result_count(
    const type_bridge_manager_result_t *result,
    const type_bridge_projected_token_v1_t *model, size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_result_at(
    const type_bridge_manager_result_t *result,
    const type_bridge_projected_token_v1_t *model, size_t index,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_manager_result_close(type_bridge_manager_result_t **result);

/* Filter mutations execute one shared atomic operation. Update returns every
 * written root; delete has no returned objects and performs no prefetch. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_projected_batch_execute(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_projected_batch_delete_returning(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Explain twins: same arguments and checks as the execute peers, returning the
 * canonical typebridge.execution-program-explanation/v1 JSON instead of
 * executing. No provider I/O. Close with type_bridge_canonical_bytes_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_projected_batch_explain(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_projected_batch_explain_delete_returning(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Returning deletes retain complete snapshots and omit missing IIDs.
 * Empty IID lists perform no provider I/O. Inputs and outputs must be disjoint. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_delete_returning(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_delete_many_returning(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_delete_returning(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_delete_many_returning(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_delete_returning(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_delete_many_returning(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_insert(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_put(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_insert(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_put(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_insert(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_put(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out,
    type_bridge_execution_diagnostics_t **diagnostics);

TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_update(
    const type_bridge_database_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_delete(
    const type_bridge_database_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_update(
    const type_bridge_write_transaction_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_delete(
    const type_bridge_write_transaction_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_update(
    const type_bridge_proxy_connection_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_delete(
    const type_bridge_proxy_connection_t *owner, const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_execution_diagnostics_t **out_diagnostics);

/* Explain: each function takes its execute peer's arguments and returns,
 * instead of a result, the owned canonical
 * `typebridge.execution-program-explanation/v1` JSON of the program that
 * peer would run, with the same refusals. No transaction is opened and no
 * request is sent; an uncached proxy policy marks the program provisional.
 * Close the buffer with type_bridge_canonical_bytes_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_query_explain(
    const type_bridge_database_t *database,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_query_explain(
    const type_bridge_read_transaction_t *transaction,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_query_explain(
    const type_bridge_proxy_connection_t *proxy,
    const type_bridge_query_terminal_t *terminal,
    type_bridge_query_terminal_kind_t expected_terminal_kind,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_all(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_first(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_count(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_exists(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_explain_all(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_explain_first(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_explain_count(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_read_transaction_manager_explain_exists(
    const type_bridge_read_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_all(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_first(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_count(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_exists(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_all(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_first(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_count(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_exists(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_insert(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_put(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_update(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_delete(
    const type_bridge_database_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_delete_returning(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_manager_explain_delete_many_returning(
    const type_bridge_database_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_insert(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_put(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_update(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_delete(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_delete_returning(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_manager_explain_delete_many_returning(
    const type_bridge_write_transaction_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_insert(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_put(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_create_t *input,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_update(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_projected_create_t *replacement,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_delete(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_manager_filter_t *filter,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_delete_returning(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *iid,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_proxy_connection_manager_explain_delete_many_returning(
    const type_bridge_proxy_connection_t *owner,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_iid_t *const *iids, size_t count,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Bounded homogeneous projected mutation batches. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_builder_open_v1(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *model,
    type_bridge_projected_batch_operation_t operation,
    const type_bridge_query_execution_limits_v1_t *construction_limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_builder_t **out_builder,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Insert/put require a NULL IID. Update/delete copy a validated IID owner;
 * the caller may close that IID after this call. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_builder_add_v1(
    type_bridge_projected_batch_builder_t *builder,
    const type_bridge_iid_t *iid,
    const type_bridge_projected_create_t *create,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_builder_finish(
    type_bridge_projected_batch_builder_t **builder,
    type_bridge_projected_batch_t **out_batch,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_builder_close(
    type_bridge_projected_batch_builder_t **builder);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_close(type_bridge_projected_batch_t **batch);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_projected_batch_execute_v1(
    const type_bridge_database_t *database,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_projected_batch_execute_v1(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Capture and return complete deleted roots, omitting missing IIDs. Only delete
 * batches are admitted. Database calls map before commit; borrowed calls keep
 * the caller's transaction. Use count/thing_at/item and close the result. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_projected_batch_delete_returning(
    const type_bridge_database_t *target,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_projected_batch_delete_returning(
    const type_bridge_write_transaction_t *target,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_projected_batch_result_t **out_result,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Explain twins of the four calls above: same arguments and checks, returning
 * the canonical typebridge.execution-program-explanation/v1 JSON instead of
 * executing. No provider I/O. Close with type_bridge_canonical_bytes_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_projected_batch_explain_v1(
    const type_bridge_database_t *database,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_projected_batch_explain_v1(
    const type_bridge_write_transaction_t *transaction,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_database_projected_batch_explain_delete_returning(
    const type_bridge_database_t *target,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_write_transaction_projected_batch_explain_delete_returning(
    const type_bridge_write_transaction_t *target,
    const type_bridge_projected_batch_t *batch,
    const type_bridge_query_execution_limits_v1_t *limits,
    const type_bridge_cancellation_t *cancellation,
    type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_result_count(
    const type_bridge_projected_batch_result_t *result,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_projected_batch_operation_t expected_operation,
    size_t *out_count,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Return an owned item only for exactly one root; otherwise OK and NULL.
 * The returned thing is independent of the result's lifetime. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_result_item(
    const type_bridge_projected_batch_result_t *result,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_projected_batch_operation_t expected_operation,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_result_thing_at(
    const type_bridge_projected_batch_result_t *result,
    const type_bridge_projected_token_v1_t *expected_model,
    type_bridge_projected_batch_operation_t expected_operation,
    size_t index,
    type_bridge_projected_thing_t **out_thing,
    type_bridge_execution_diagnostics_t **out_diagnostics);
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL
type_bridge_projected_batch_result_close(
    type_bridge_projected_batch_result_t **result);

/* ABI 1.9: exact executed program as owned canonical JSON. Caller values
 * carried in given rows are omitted; embedded plan constants remain visible.
 * Close the buffer with type_bridge_canonical_bytes_close. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_explain(
    const type_bridge_plan_t *plan, type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);
/* Every plan the plan stages, in order, as owned canonical
 * `typebridge.execution-program-explanation/v1` JSON. */
TYPE_BRIDGE_API type_bridge_status_t TYPE_BRIDGE_CALL type_bridge_plan_explain_program(
    const type_bridge_plan_t *plan, type_bridge_canonical_bytes_t **out_bytes,
    type_bridge_execution_diagnostics_t **out_diagnostics);

#ifdef __cplusplus
}
#endif

#endif /* TYPEBRIDGE_TYPE_BRIDGE_LEGACY_H */
