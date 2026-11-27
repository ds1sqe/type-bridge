#define _POSIX_C_SOURCE 200809L

#include <arpa/inet.h>
#include <errno.h>
#include <inttypes.h>
#include <netinet/in.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

/* These fixtures expect one root. Exercise the result owner, then its item. */
#define TEST_SINGLE_WRITE(MODEL, OP, CALL, OUT, DIAG)                           \
  ((write_status = (CALL)) != TYPE_BRIDGE_STATUS_OK ? write_status :            \
   ((write_status = MODEL##_##OP##_batch_result_item(                           \
         MODEL##_##OP##_result, (OUT), (DIAG))) != TYPE_BRIDGE_STATUS_OK ?       \
    ((void)MODEL##_##OP##_batch_result_close(&MODEL##_##OP##_result),            \
     write_status) :                                                          \
    (MODEL##_##OP##_batch_result_close(&MODEL##_##OP##_result) !=               \
         TYPE_BRIDGE_STATUS_OK ? TYPE_BRIDGE_STATUS_INVALID_ARGUMENT :         \
     (*(OUT) != NULL ? TYPE_BRIDGE_STATUS_OK : TYPE_BRIDGE_STATUS_INVALID_ARGUMENT))))


#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "generated C entity check failed at line %d\n",         \
              __LINE__);                                                       \
      return __LINE__;                                                         \
    }                                                                          \
  } while (0)

/* Reuse one caller-owned validated argument between synchronous calls. */
static const type_bridge_iid_t *checked_iid(type_bridge_byte_view_t text,
                                          type_bridge_iid_t **owner) {
  if (type_bridge_iid_close(owner) != TYPE_BRIDGE_STATUS_OK ||
      type_bridge_iid_open(text, owner) != TYPE_BRIDGE_STATUS_OK) {
    fputs("invalid test IID argument\n", stderr);
    abort();
  }
  return *owner;
}

static type_bridge_byte_view_t view_of(const char *text) {
  type_bridge_byte_view_t view;
  view.data = (const uint8_t *)text;
  view.length = strlen(text);
  return view;
}

static int same_text(type_bridge_byte_view_t actual, const char *expected) {
  const size_t expected_length = strlen(expected);
  return actual.length == expected_length && actual.data != NULL &&
         memcmp(actual.data, expected, expected_length) == 0;
}

static int copy_stable_text(type_bridge_byte_view_t value, char *output,
                            size_t capacity) {
  size_t index;
  if (value.data == NULL || value.length == 0u || value.length >= capacity) {
    return 0;
  }
  for (index = 0u; index < value.length; ++index) {
    const uint8_t byte = value.data[index];
    if (byte < 0x20u || byte > 0x7eu || byte == '"' || byte == '\\') {
      return 0;
    }
  }
  memcpy(output, value.data, value.length);
  output[value.length] = '\0';
  return 1;
}

static int emit_observation(const char *observation_ref,
                               const char *proof_kind,
                               const char *canonical_json) {
  const char *cursor;
  if (observation_ref == NULL || proof_kind == NULL || canonical_json == NULL ||
      canonical_json[0] != '{') {
    return 0;
  }
  for (cursor = canonical_json; *cursor != '\0'; ++cursor) {
    if (*cursor == '\t' || *cursor == '\r' || *cursor == '\n') {
      return 0;
    }
  }
  return printf("TYPE_BRIDGE_C_FACT\t%s\t%s\t%s\n", observation_ref,
                proof_kind, canonical_json) > 0;
}

static int emit_observationf(const char *observation_ref,
                                const char *proof_kind,
                                const char *format, ...) {
  char canonical_json[4096];
  int length;
  va_list arguments;
  va_start(arguments, format);
  length = vsnprintf(canonical_json, sizeof(canonical_json), format, arguments);
  va_end(arguments);
  if (length < 0 || (size_t)length >= sizeof(canonical_json)) {
    return 0;
  }
  return emit_observation(observation_ref, proof_kind, canonical_json);
}

/* One explained terminal, as the runtime's canonical explanation JSON. */
#define SDK_EXPLANATION_CAPACITY 16384u
typedef char sdk_explanation_t[SDK_EXPLANATION_CAPACITY];

static int read_explanation(type_bridge_status_t status,
                            type_bridge_canonical_bytes_t **bytes,
                            char *output) {
  type_bridge_byte_view_t view = {NULL, 0u};
  int read = status == TYPE_BRIDGE_STATUS_OK && *bytes != NULL &&
             type_bridge_canonical_bytes_view(*bytes, &view) ==
                 TYPE_BRIDGE_STATUS_OK &&
             view.length < SDK_EXPLANATION_CAPACITY;
  if (read) {
    memcpy(output, view.data, view.length);
    output[view.length] = '\0';
  }
  if (*bytes != NULL) {
    (void)type_bridge_canonical_bytes_close(bytes);
  }
  return read;
}

/* Emits {"name":<explanation>,...}; names are given in sorted order so the
 * object is canonical. */
static int emit_explanations(const char *observation_ref, size_t count,
                             const char *const *names,
                             sdk_explanation_t *values) {
  static char json[SDK_EXPLANATION_CAPACITY * 9u];
  size_t length = 0u;
  size_t index;
  int written;
  json[length++] = '{';
  for (index = 0u; index < count; ++index) {
    written = snprintf(json + length, sizeof(json) - length, "%s\"%s\":%s",
                       index == 0u ? "" : ",", names[index], values[index]);
    if (written < 0 || (size_t)written >= sizeof(json) - length) {
      return 0;
    }
    length += (size_t)written;
  }
  if (length + 2u > sizeof(json)) {
    return 0;
  }
  json[length++] = '}';
  json[length] = '\0';
  return emit_observation(observation_ref, "diagnostic", json);
}

typedef struct sdk_person_rows_observation {
  size_t count;
  char keys[4][64];
  int64_t scores[4];
  char first_alias[64];
  char first_nickname[64];
  char first_reference_key[64];
  uint32_t first_scalar_domain_mask;
} sdk_person_rows_observation_t;

#define SDK_SCALAR_DOMAIN_MASK_ALL UINT32_C(0x1ff)

typedef struct sdk_reducer_observation {
  uint64_t count;
  int64_t sum;
  int64_t minimum;
  int64_t maximum;
  uint64_t mean_bits;
  uint64_t median_bits;
  uint64_t standard_deviation_bits;
  char binding_keys[2][64];
  uint64_t binding_counts[2];
  int64_t field_keys[2];
  uint64_t field_counts[2];
  int64_t tuple_keys[2][2];
  uint64_t tuple_counts[2];
} sdk_reducer_observation_t;

typedef struct sdk_not_unique_observation {
  type_bridge_execution_diagnostic_category_t category;
  type_bridge_execution_diagnostic_path_kind_t path_kind;
  type_bridge_execution_diagnostic_detail_kind_t detail_kind;
  uint64_t actual;
  int redacted;
  char code[64];
  char message[256];
  char detail_key[64];
} sdk_not_unique_observation_t;

typedef struct sdk_topology_observation {
  size_t cross_pair_count;
  char cross_pairs[4][2][64];
  char reachable_from[64];
  char reachable_to[64];
  size_t max_hops;
} sdk_topology_observation_t;

typedef struct sdk_selection_shape_observation {
  char named_origin[64];
  char named_participants[2][64];
  char positional_origin[64];
  char positional_participants[2][64];
  size_t named_participant_count;
  size_t positional_participant_count;
  int collected_distinct;
  type_bridge_query_sort_direction_t collection_order;
} sdk_selection_shape_observation_t;

typedef struct sdk_query_lifecycle_observation {
  int direct_lane_observed;
  int remote_lane_observed;
  int ancestor_usable_after_descendant_close;
  int close_idempotent;
  int descendant_usable_after_ancestor_close;
  int handle_invalidated;
  size_t post_close_io_count;
  int post_close_rejected;
  int session_usable_after_query_close;
  int sibling_usable;
  int result_usable_after_query_close;
} sdk_query_lifecycle_observation_t;

typedef struct sdk_resource_limit_observation {
  type_bridge_execution_diagnostic_category_t category;
  size_t zero_dimensions;
  size_t plus_one_dimensions;
  size_t past_maximum_refusals;
  int no_partial_result;
  char code[64];
  char dimension[64];
} sdk_resource_limit_observation_t;

static int emit_model_values_observation(
    const char *proof_kind,
    const sdk_person_rows_observation_t *observation) {
  if (observation == NULL || observation->count != 1u) {
    return 0;
  }
  if (observation->first_alias[0] == '\0' ||
      observation->first_nickname[0] == '\0' ||
      observation->first_reference_key[0] == '\0' ||
      observation->first_scalar_domain_mask !=
          SDK_SCALAR_DOMAIN_MASK_ALL) {
    return 0;
  }
  return emit_observationf(
      "model_values_and_references", proof_kind,
      "{\"aliases\":[\"%s\"],\"key\":\"%s\",\"model\":\"person\","
      "\"nickname\":\"%s\",\"reference\":{\"key\":\"%s\",\"model\":"
      "\"person\"},\"scalar_domains\":[\"boolean\",\"date\",\"datetime\","
      "\"datetime_tz\",\"decimal\",\"double\",\"duration\",\"long\","
      "\"string\"]}",
      observation->first_alias, observation->keys[0],
      observation->first_nickname, observation->first_reference_key);
}

static int emit_owner_iid_observation(
    const char *proof_kind,
    const sdk_person_rows_observation_t *owners,
    const sdk_person_rows_observation_t *optional) {
  if (owners == NULL || owners->count != 2u || optional == NULL ||
      optional->count != 1u) {
    return 0;
  }
  return emit_observationf(
      "owner_iid_set", proof_kind,
      "{\"iid_set_keys\":[\"%s\",\"%s\"],\"optional_field\":\"nickname\","
      "\"optional_present_keys\":[\"%s\"],\"owner_field\":\"score\","
      "\"owner_keys\":[\"%s\",\"%s\"]}",
      owners->keys[0], owners->keys[1], optional->keys[0], owners->keys[0],
      owners->keys[1]);
}

static int emit_scalar_domain_observation(
    const char *proof_kind,
    const sdk_person_rows_observation_t *observation,
    type_bridge_query_comparison_t comparison, int64_t operand) {
  if (observation == NULL || observation->count != 1u ||
      comparison != TYPE_BRIDGE_QUERY_COMPARE_GE) {
    return 0;
  }
  return emit_observationf(
      "scalar_domain", proof_kind,
      "{\"domain\":\"long\",\"keys\":[\"%s\"],\"operand\":%" PRId64
      ",\"operator\":\"gte\"}",
      observation->keys[0], operand);
}

static int emit_schema_function_observation(
    const char *proof_kind, int64_t minimum,
    const sdk_person_rows_observation_t *outer,
    const sdk_person_rows_observation_t *nested) {
  if (outer == NULL || outer->count != 2u || nested == NULL ||
      nested->count != 2u) {
    return 0;
  }
  return emit_observationf(
      "schema_function", proof_kind,
      "{\"minimum\":%" PRId64 ",\"nested_values\":[%" PRId64 ",%" PRId64
      "],\"values\":[%" PRId64 ",%" PRId64 "]}",
      minimum, nested->scores[0], nested->scores[1], outer->scores[0],
      outer->scores[1]);
}

static int emit_grouped_reducer_observation(
    const char *proof_kind, const sdk_reducer_observation_t *value) {
  if (value == NULL) {
    return 0;
  }
  return emit_observationf(
      "grouped_reducer", proof_kind,
      "{\"groups\":{\"binding\":[{\"count\":%" PRIu64
      ",\"key\":\"%s\",\"model\":\"person\"},{\"count\":%" PRIu64
      ",\"key\":\"%s\",\"model\":\"person\"}],\"field\":[{\"count\":"
      "%" PRIu64 ",\"key\":%" PRId64 "},{\"count\":%" PRIu64
      ",\"key\":%" PRId64 "}],\"field_tuple\":[{\"count\":%" PRIu64
      ",\"key\":[%" PRId64 ",%" PRId64 "]},{\"count\":%" PRIu64
      ",\"key\":[%" PRId64 ",%" PRId64
      "]}]},\"reducers\":{\"count\":%" PRIu64 ",\"max\":%" PRId64
      ",\"mean_bits\":\"%016" PRIx64 "\",\"median_bits\":\"%016" PRIx64
      "\",\"min\":%" PRId64 ",\"std_bits\":\"%016" PRIx64
      "\",\"sum\":%" PRId64 "}}",
      value->binding_counts[0], value->binding_keys[0],
      value->binding_counts[1], value->binding_keys[1],
      value->field_counts[0], value->field_keys[0], value->field_counts[1],
      value->field_keys[1], value->tuple_counts[0], value->tuple_keys[0][0],
      value->tuple_keys[0][1], value->tuple_counts[1],
      value->tuple_keys[1][0], value->tuple_keys[1][1], value->count,
      value->maximum, value->mean_bits, value->median_bits, value->minimum,
      value->standard_deviation_bits, value->sum);
}

static int emit_exact_subtypes_observation(const char *proof_kind,
                                           const char *exact_key,
                                           const char *employee_key,
                                           const char *manager_key) {
  return emit_observationf(
      "exact_subtypes", proof_kind,
      "{\"declared_model\":\"employee\",\"exact\":[{\"key\":\"%s\","
      "\"model\":\"employee\"}],\"subtypes\":[{\"key\":\"%s\",\"model\":"
      "\"employee\"},{\"key\":\"%s\",\"model\":\"manager\"}]}",
      exact_key, employee_key, manager_key);
}

static int emit_hydrated_result_observation(const char *proof_kind,
                                            const char *member_key) {
  return emit_observationf(
      "hydrated_result", proof_kind,
      "{\"rows\":[{\"model\":\"membership\",\"roles\":{\"member\":[{"
      "\"key\":\"%s\",\"model\":\"person\"}]}}]}",
      member_key);
}

static int emit_roles_observation(const char *proof_kind,
                                  const char *member_key,
                                  const char *origin_key,
                                  const char *destination_key,
                                  const char *first_participant_key,
                                  const char *second_participant_key) {
  return emit_observationf(
      "roles", proof_kind,
      "{\"membership\":{\"players\":[{\"key\":\"%s\",\"model\":"
      "\"person\"}],\"relation\":\"membership\",\"role\":\"member\"},"
      "\"network_link\":{\"destination\":\"%s\",\"origin\":\"%s\","
      "\"participants\":[\"%s\",\"%s\"],\"relation\":\"network-link\"}}",
      member_key, destination_key, origin_key, first_participant_key,
      second_participant_key);
}

static int emit_scalar_boolean_observation(
    const char *proof_kind, const sdk_person_rows_observation_t *and_rows,
    const sdk_person_rows_observation_t *field_rows,
    const sdk_person_rows_observation_t *not_rows,
    const sdk_person_rows_observation_t *or_rows) {
  if (and_rows == NULL || and_rows->count != 1u || field_rows == NULL ||
      field_rows->count != 1u || not_rows == NULL || not_rows->count != 1u ||
      or_rows == NULL || or_rows->count != 2u) {
    return 0;
  }
  return emit_observationf(
      "scalar_boolean", proof_kind,
      "{\"and_keys\":[\"%s\"],\"field_comparison_keys\":[\"%s\"],"
      "\"not_keys\":[\"%s\"],\"or_keys\":[\"%s\",\"%s\"]}",
      and_rows->keys[0], field_rows->keys[0], not_rows->keys[0],
      or_rows->keys[0], or_rows->keys[1]);
}

static int emit_selection_shapes_observation(
    const char *proof_kind,
    const sdk_selection_shape_observation_t *observation) {
  if (observation == NULL || observation->named_participant_count != 2u ||
      observation->positional_participant_count != 2u ||
      !observation->collected_distinct ||
      observation->collection_order != TYPE_BRIDGE_QUERY_SORT_ASCENDING) {
    return 0;
  }
  return emit_observationf(
      "selection_shapes", proof_kind,
      "{\"collected_distinct\":%s,\"collection_order\":\"identifier_asc\","
      "\"named\":{\"origin\":\"%s\",\"participants\":[\"%s\",\"%s\"]},"
      "\"positional\":[\"%s\",[\"%s\",\"%s\"]]}",
      observation->collected_distinct ? "true" : "false",
      observation->named_origin, observation->named_participants[0],
      observation->named_participants[1], observation->positional_origin,
      observation->positional_participants[0],
      observation->positional_participants[1]);
}

static int emit_topology_observation(
    const char *proof_kind,
    const sdk_topology_observation_t *observation) {
  if (observation == NULL || observation->cross_pair_count != 4u ||
      observation->max_hops == 0u) {
    return 0;
  }
  return emit_observationf(
      "topology", proof_kind,
      "{\"cross_join_pairs\":[[\"%s\",\"%s\"],[\"%s\",\"%s\"],[\"%s\","
      "\"%s\"],[\"%s\",\"%s\"]],\"reachable\":[{\"from\":\"%s\","
      "\"max_hops\":%zu,\"to\":\"%s\"}]}",
      observation->cross_pairs[0][0], observation->cross_pairs[0][1],
      observation->cross_pairs[1][0], observation->cross_pairs[1][1],
      observation->cross_pairs[2][0], observation->cross_pairs[2][1],
      observation->cross_pairs[3][0], observation->cross_pairs[3][1],
      observation->reachable_from, observation->max_hops,
      observation->reachable_to);
}

static int emit_terminals_observation(
    const char *proof_kind, uint64_t count, int exists,
    const char *first_key, const char *one_key,
    const sdk_person_rows_observation_t *page,
    const sdk_person_rows_observation_t *rows, uint64_t offset,
    uint64_t limit, uint64_t total) {
  if (page == NULL || page->count != 1u || rows == NULL || rows->count != 2u) {
    return 0;
  }
  return emit_observationf(
      "terminals", proof_kind,
      "{\"count\":%" PRIu64 ",\"exists\":%s,\"first\":\"%s\",\"one\":"
      "\"%s\",\"page\":{\"items\":[\"%s\"],\"limit\":%" PRIu64
      ",\"offset\":%" PRIu64 ",\"total\":%" PRIu64 "},\"rows\":[\"%s\","
      "\"%s\"]}",
      count, exists ? "true" : "false", first_key, one_key, page->keys[0],
      limit, offset, total, rows->keys[0], rows->keys[1]);
}

static int emit_structured_query_diagnostic_observation(
    const sdk_not_unique_observation_t *observation) {
  if (observation == NULL ||
      observation->category != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT ||
      observation->path_kind !=
          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_RESULT ||
      observation->detail_kind != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COUNT ||
      !observation->redacted) {
    return 0;
  }
  return emit_observationf(
      "structured_query_diagnostic", "diagnostic",
      "{\"category\":\"invalid_input\",\"code\":\"%s\",\"details\":{"
      "\"%s\":{\"kind\":\"count\",\"value\":\"%" PRIu64
      "\"}},\"message\":\"%s\",\"path\":[{\"kind\":\"result\"}],"
      "\"query_category\":\"cardinality\",\"redacted\":true}",
      observation->code, observation->detail_key, observation->actual,
      observation->message);
}

static int emit_query_lifecycle_observation(
    const sdk_query_lifecycle_observation_t *observation) {
  if (observation == NULL || !observation->direct_lane_observed ||
      !observation->remote_lane_observed) {
    return 0;
  }
  return emit_observationf(
      "query_resource_lifecycle", "lifecycle",
      "{\"lanes\":[\"direct\",\"remote\"],\"query\":{"
      "\"ancestor_usable_after_descendant_close\":%s,\"close_idempotent\":%s,"
      "\"descendant_usable_after_ancestor_close\":%s,\"handle_invalidated\":"
      "%s,\"post_close_io_count\":%zu,\"post_close_rejected\":%s,"
      "\"session_usable_after_query_close\":%s,\"sibling_usable\":%s},"
      "\"result_usable_after_query_close\":%s}",
      observation->ancestor_usable_after_descendant_close ? "true" : "false",
      observation->close_idempotent ? "true" : "false",
      observation->descendant_usable_after_ancestor_close ? "true" : "false",
      observation->handle_invalidated ? "true" : "false",
      observation->post_close_io_count,
      observation->post_close_rejected ? "true" : "false",
      observation->session_usable_after_query_close ? "true" : "false",
      observation->sibling_usable ? "true" : "false",
      observation->result_usable_after_query_close ? "true" : "false");
}

static int emit_resource_limits_observation(
    const char *proof_kind,
    const type_bridge_query_execution_limits_v1_t *policy,
    const sdk_resource_limit_observation_t *observation) {
  if (policy == NULL || observation == NULL ||
      observation->category != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT ||
      observation->code[0] == '\0' || observation->dimension[0] == '\0') {
    return 0;
  }
  return emit_observationf(
      "resource_limits", proof_kind,
      "{\"defaults\":{\"attribute_values\":%" PRIu64
      ",\"bytes\":%" PRIu64 ",\"collection_members\":%" PRIu64
      ",\"graph_nodes\":%" PRIu64 ",\"items\":%" PRIu64
      ",\"role_players\":%" PRIu64 ",\"statements\":%u,"
      "\"timeout_milliseconds\":%" PRIu64 "},"
      "\"enforced\":{\"category\":\"resource_limit\",\"code\":\"%s\","
      "\"dimension\":\"%s\","
      "\"no_partial_result\":%s},\"past_maximum_refused\":%s,"
      "\"plus_one_kept_all\":%s,\"zero_tightening_all\":%s}",
      policy->attribute_values,
      policy->bytes,
      policy->collection_members,
      policy->graph_nodes, policy->items,
      policy->role_players,
      policy->statements,
      (uint64_t)policy->timeout_milliseconds,
      observation->code, observation->dimension,
      observation->no_partial_result ? "true" : "false",
      observation->past_maximum_refusals == 1u ? "true" : "false",
      observation->plus_one_dimensions == 7u ? "true" : "false",
      observation->zero_dimensions == 8u ? "true" : "false");
}

static int execution_code_is(
    const type_bridge_execution_diagnostics_t *diagnostics,
    const char *expected) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  const size_t expected_length = strlen(expected);
  if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &diagnostic) !=
      TYPE_BRIDGE_STATUS_OK) return 0;
  if (diagnostic.code.length == expected_length &&
      memcmp(diagnostic.code.data, expected, expected_length) == 0) return 1;
  fprintf(stderr, "expected diagnostic %s, got %.*s\n", expected,
          (int)diagnostic.code.length, (const char *)diagnostic.code.data);
  return 0;
}

static int check_structured_execution_diagnostic(
    const type_bridge_execution_diagnostics_t *diagnostics,
    type_bridge_execution_diagnostic_category_t expected_category,
    const char *expected_code) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  size_t count = 0u;
  size_t index;
  CHECK(diagnostics != NULL);
  CHECK(type_bridge_execution_diagnostics_count(diagnostics, &count) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 1u);
  CHECK(type_bridge_execution_diagnostics_get_v1(diagnostics, 0u,
                                                  &diagnostic) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == expected_category);
  if (expected_code != NULL) {
    CHECK(same_text(diagnostic.code, expected_code));
  } else {
    CHECK(diagnostic.code.data != NULL && diagnostic.code.length != 0u);
  }
  CHECK(diagnostic.message.data != NULL && diagnostic.message.length != 0u);
  CHECK(diagnostic.path_count != 0u);
  for (index = 0u; index < diagnostic.path_count; ++index) {
    type_bridge_execution_diagnostic_path_view_v1_t path = {0};
    CHECK(type_bridge_execution_diagnostics_path_get_v1(
              diagnostics, 0u, index, &path) == TYPE_BRIDGE_STATUS_OK);
    CHECK(path.kind != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_UNKNOWN);
  }
  for (index = 0u; index < diagnostic.detail_count; ++index) {
    type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
    CHECK(type_bridge_execution_diagnostics_detail_get_v1(
              diagnostics, 0u, index, &detail) == TYPE_BRIDGE_STATUS_OK);
    CHECK(detail.kind != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_UNKNOWN);
    CHECK(detail.key.data != NULL && detail.key.length != 0u);
  }
  return 0;
}

static int observe_resource_limit_diagnostic(
    const type_bridge_execution_diagnostics_t *diagnostics,
    const char *dimension, sdk_resource_limit_observation_t *observation) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  CHECK(diagnostics != NULL && dimension != NULL && observation != NULL);
  memset(observation, 0, sizeof(*observation));
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &diagnostic) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT);
  observation->category = diagnostic.category;
  CHECK(copy_stable_text(diagnostic.code, observation->code,
                         sizeof(observation->code)));
  CHECK(snprintf(observation->dimension, sizeof(observation->dimension), "%s",
                 dimension) > 0);
  return 0;
}

static int check_not_unique_diagnostic(
    const type_bridge_execution_diagnostics_t *diagnostics,
    sdk_not_unique_observation_t *observation) {
  static const char expected_message[] =
      "The typed query result does not satisfy the requested cardinality";
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  type_bridge_execution_diagnostic_path_view_v1_t path = {0};
  type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
  type_bridge_execution_diagnostic_detail_view_v1_t category_detail = {0};
  CHECK(diagnostics != NULL && observation != NULL);
  memset(observation, 0, sizeof(*observation));
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &diagnostic) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT);
  CHECK(same_text(diagnostic.code, "not_unique"));
  CHECK(same_text(diagnostic.message, expected_message));
  CHECK(diagnostic.path_count == 1u && diagnostic.detail_count == 2u);
  CHECK(type_bridge_execution_diagnostics_path_get_v1(
            diagnostics, 0u, 0u, &path) == TYPE_BRIDGE_STATUS_OK);
  CHECK(path.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_QUERY_RESULT);
  CHECK(type_bridge_execution_diagnostics_detail_get_v1(
            diagnostics, 0u, 0u, &detail) == TYPE_BRIDGE_STATUS_OK);
  CHECK(detail.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COUNT);
  CHECK(same_text(detail.key, "actual") && detail.unsigned_value == 2u);
  CHECK(type_bridge_execution_diagnostics_detail_get_v1(
            diagnostics, 0u, 1u, &category_detail) == TYPE_BRIDGE_STATUS_OK);
  CHECK(category_detail.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_TEXT);
  CHECK(same_text(category_detail.key, "query_category") &&
        same_text(category_detail.primary, "cardinality"));
  CHECK(strstr(expected_message, "query-ada") == NULL &&
        strstr(expected_message, "query-dana") == NULL);
  observation->category = diagnostic.category;
  observation->path_kind = path.kind;
  observation->detail_kind = detail.kind;
  observation->actual = detail.unsigned_value;
  CHECK(copy_stable_text(diagnostic.code, observation->code,
                         sizeof(observation->code)));
  CHECK(copy_stable_text(diagnostic.message, observation->message,
                         sizeof(observation->message)));
  CHECK(copy_stable_text(detail.key, observation->detail_key,
                         sizeof(observation->detail_key)));
  observation->redacted = strstr(observation->message, "query-ada") == NULL &&
                          strstr(observation->message, "query-dana") == NULL;
  return 0;
}

static uint32_t required_http_port(void) {
  const char *text = getenv("TYPEDB_HTTP_PORT");
  char *end = NULL;
  unsigned long value;
  if (text == NULL || text[0] == '\0') {
    return 0u;
  }
  errno = 0;
  value = strtoul(text, &end, 10);
  if (errno != 0 || end == text || *end != '\0' || value == 0ul ||
      value > 65535ul) {
    return 0u;
  }
  return (uint32_t)value;
}

typedef struct caller_http_body {
  uint8_t *data;
  size_t length;
} caller_http_body_t;

static uint16_t required_remote_port(void) {
  const char *text = getenv("TYPE_BRIDGE_C_REMOTE_PORT");
  char *end = NULL;
  unsigned long value;
  if (text == NULL || text[0] == '\0') {
    return 0u;
  }
  errno = 0;
  value = strtoul(text, &end, 10);
  if (errno != 0 || end == text || *end != '\0' || value == 0ul ||
      value > 65535ul) {
    return 0u;
  }
  return (uint16_t)value;
}

static int send_all(int socket_fd, const uint8_t *data, size_t length) {
  size_t offset = 0u;
  while (offset < length) {
    const ssize_t written =
        send(socket_fd, data + offset, length - offset, 0);
    if (written <= 0) {
      return 0;
    }
    offset += (size_t)written;
  }
  return 1;
}

/* The acceptance server returns bounded identity bodies with Content-Length.
 * This deliberately tiny client performs transport in ordinary C: the native
 * query ABI only prepares/authenticates bytes and never opens a socket. */
static FILE *plan_witness = NULL;
static char *plan_advertisement = NULL;
static int plan_call_open = 0;
static int plan_call_seen = 0;
static int plan_request_seen = 0;

static void witness_hex(FILE *file, const uint8_t *bytes, size_t length) {
  size_t index;
  for (index = 0u; index < length; ++index) fprintf(file, "%02x", bytes[index]);
}

static void witness_stop(void) {
  if (plan_witness != NULL && plan_call_open) {
    fputs("]}", plan_witness);
    plan_call_open = 0;
  }
}

static void witness_mark(const char *name) {
  if (plan_witness == NULL || name == NULL) return;
  witness_stop();
  fprintf(plan_witness, "%s\"%s\":{\"source\":\"exchange\",\"requests\":[",
          plan_call_seen ? "," : "", name);
  plan_call_seen = 1;
  plan_call_open = 1;
  plan_request_seen = 0;
}

static void witness_exchange(const uint8_t *request, size_t length) {
  const char *policy = "{\"timeout_milliseconds\":60000,\"items\":65536,"
      "\"bytes\":33554432,\"graph_nodes\":65536,\"attribute_values\":65536,"
      "\"collection_members\":65536,\"role_players\":65536,\"statements\":null}";
  if (plan_witness == NULL || !plan_call_open) return;
  if (plan_request_seen++) { fputs("extra selected exchange\n", stderr); abort(); }
  fputs("{\"request_hex\":\"", plan_witness);
  witness_hex(plan_witness, request, length);
  fprintf(plan_witness, "\",\"advertisement_hex\":\"%s\",\"caller\":%s,"
      "\"session\":%s,\"proxy_defaults\":%s,\"caller_deadline_ms\":60000}",
      plan_advertisement, policy, policy, policy);
}

static const char *witness_terminal_name(const char *terminal) {
  static const char *const names[][2] = {
    {"one_terminal", "terminals.one"}, {"first_terminal", "terminals.first"},
    {"rows_terminal", "terminals.rows"}, {"page_terminal", "terminals.page"},
    {"count_terminal", "terminals.count"}, {"exists_terminal", "terminals.exists"},
    {"nickname_terminal", "owner_iid_set.optional_present_keys"},
    {"nested_terminal", "schema_function.nested"},
    {"exact_terminal", "exact_subtypes.exact"}, {"subtype_terminal", "exact_subtypes.subtypes"},
    {"global_terminal", "grouped_reducer.global"}, {"binding_terminal", "grouped_reducer.binding"},
    {"field_terminal", "grouped_reducer.field"}, {"tuple_terminal", "grouped_reducer.field_tuple"},
    {"role_terminal", "roles.membership"}, {"topology_terminal", "roles.network"},
    {"reachable_terminal", "topology.reachable"}, {"cross_terminal", "topology.cross_join"},
    {"or_terminal", "scalar_boolean.or"}, {"not_terminal", "scalar_boolean.not"},
    {"field_comparison_terminal", "scalar_boolean.field_comparison"},
    {"named_terminal", "selection_shapes.named"}, {"positional_terminal", "selection_shapes.positional"},
  };
  size_t index;
  for (index = 0u; index < sizeof(names) / sizeof(names[0]); ++index)
    if (strcmp(names[index][0], terminal) == 0) return names[index][1];
  return NULL;
}

static int caller_http_exchange(uint16_t port, const char *method,
                                const char *path, const uint8_t *request_body,
                                size_t request_length, size_t body_limit,
                                caller_http_body_t *out_body) {
  struct sockaddr_in address;
  char header[512];
  int header_length;
  int socket_fd = -1;
  uint8_t *response = NULL;
  size_t response_length = 0u;
  size_t response_capacity = 0u;
  size_t header_end = 0u;
  size_t index;

  out_body->data = NULL;
  out_body->length = 0u;
  if (strcmp(method, "POST") == 0 && strcmp(path, "/v3/staged") == 0)
    witness_exchange(request_body, request_length);
  socket_fd = socket(AF_INET, SOCK_STREAM, 0);
  if (socket_fd < 0) {
    return 0;
  }
  memset(&address, 0, sizeof(address));
  address.sin_family = AF_INET;
  address.sin_port = htons(port);
  if (inet_pton(AF_INET, "127.0.0.1", &address.sin_addr) != 1 ||
      connect(socket_fd, (const struct sockaddr *)&address,
              sizeof(address)) != 0) {
    (void)close(socket_fd);
    return 0;
  }
  header_length = snprintf(
      header, sizeof(header),
      "%s %s HTTP/1.1\r\nHost: 127.0.0.1:%u\r\nConnection: close\r\n"
      "Content-Type: application/json\r\nContent-Length: %zu\r\n\r\n",
      method, path, (unsigned int)port, request_length);
  if (header_length <= 0 || (size_t)header_length >= sizeof(header) ||
      !send_all(socket_fd, (const uint8_t *)header, (size_t)header_length) ||
      (request_length != 0u &&
       !send_all(socket_fd, request_body, request_length))) {
    (void)close(socket_fd);
    return 0;
  }
  for (;;) {
    uint8_t block[4096];
    const ssize_t received = recv(socket_fd, block, sizeof(block), 0);
    if (received < 0) {
      free(response);
      (void)close(socket_fd);
      return 0;
    }
    if (received == 0) {
      break;
    }
    if (response_length + (size_t)received > body_limit + 16384u) {
      free(response);
      (void)close(socket_fd);
      return 0;
    }
    if (response_length + (size_t)received > response_capacity) {
      size_t capacity = response_capacity == 0u ? 8192u : response_capacity;
      uint8_t *grown;
      while (capacity < response_length + (size_t)received) {
        capacity *= 2u;
      }
      grown = (uint8_t *)realloc(response, capacity);
      if (grown == NULL) {
        free(response);
        (void)close(socket_fd);
        return 0;
      }
      response = grown;
      response_capacity = capacity;
    }
    memcpy(response + response_length, block, (size_t)received);
    response_length += (size_t)received;
  }
  (void)close(socket_fd);
  if (response_length < 12u ||
      (memcmp(response, "HTTP/1.1 200", 12u) != 0 &&
       memcmp(response, "HTTP/1.0 200", 12u) != 0)) {
    free(response);
    return 0;
  }
  for (index = 0u; index + 3u < response_length; ++index) {
    if (response[index] == '\r' && response[index + 1u] == '\n' &&
        response[index + 2u] == '\r' && response[index + 3u] == '\n') {
      header_end = index + 4u;
      break;
    }
  }
  if (header_end == 0u || response_length - header_end > body_limit) {
    free(response);
    return 0;
  }
  out_body->length = response_length - header_end;
  out_body->data = (uint8_t *)malloc(out_body->length == 0u ? 1u
                                                            : out_body->length);
  if (out_body->data == NULL) {
    free(response);
    return 0;
  }
  memcpy(out_body->data, response + header_end, out_body->length);
  free(response);
  return 1;
}

static int open_person_create(
    const type_bridge_schema_package_t *package, const char *identifier_text,
    int64_t score_number, fixture_person_create **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  char alias_text[96];
  fixture_aliases *alias = NULL;
  const fixture_aliases *aliases[1];
  fixture_person_create_field_aliases_chunks_v1_t aliases_chunk = {0};
  fixture_person_create_args_v1_t args = {0};
  fixture_person_create *empty_optional_create = NULL;
  fixture_person_create *missing_required_create =
      (fixture_person_create *)(uintptr_t)1u;
  fixture_foo_zubar *foo = NULL;
  fixture_identifier *identifier = NULL;
  fixture_nickname *nickname = NULL;
  fixture_score *score = NULL;
  fixture_score_zugte *score_gte = NULL;
  fixture_val_bool *boolean_value = NULL;
  fixture_val_constrained *constrained = NULL;
  fixture_val_date *date = NULL;
  fixture_val_datetime *datetime = NULL;
  fixture_val_datetime_tz *datetime_tz = NULL;
  fixture_val_decimal *decimal = NULL;
  fixture_val_double *double_value = NULL;
  fixture_val_duration *duration = NULL;
  const int is_temporal = strcmp(identifier_text, "temporal-fidelity") == 0;
  const int is_query_ada = strcmp(identifier_text, "query-ada") == 0;
  const int is_query_dana = strcmp(identifier_text, "query-dana") == 0;
  const int is_serialization_live = strcmp(identifier_text, "v5-live-person") == 0;
  const int is_sdk = is_query_ada || is_query_dana || is_serialization_live;
  const char *alias_value =
      is_query_ada ? "analyst" : (is_query_dana ? "engineer" : alias_text);
  const char *date_value = is_query_dana ? "2026-08-13" : "2026-08-12";
  const char *datetime_value =
      is_query_dana ? "2026-08-13T10:45:00" : "2026-08-12T09:30:00";
  const char *datetime_tz_value =
      is_query_dana ? "2026-08-13T10:45:00Z" : "2026-08-12T09:30:00Z";
  const char *decimal_value_text = is_query_dana ? "45.5" : "38.5";
  const char *duration_value = is_query_dana ? "PT45S" : "PT38S";
  const uint64_t double_bits = is_query_dana
                                   ? UINT64_C(0x4046800000000000)
                                   : UINT64_C(0x4043000000000000);

  CHECK(snprintf(alias_text, sizeof(alias_text), "%s-alias", identifier_text) >
        0);
  if (!is_serialization_live) {
    CHECK(fixture_aliases_open(package, view_of(alias_value), &alias,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    aliases[0] = alias;
    CHECK(fixture_foo_zubar_open(package, score_number + 100, &foo,
                                  out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_identifier_open(package, view_of(identifier_text), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  if (!is_query_dana && !is_serialization_live) {
    CHECK(fixture_nickname_open(
              package, view_of(is_query_ada ? "Ada" : identifier_text),
              &nickname, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_score_open(package, score_number, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  if (!is_serialization_live) {
    CHECK(fixture_score_zugte_open(package,
                                    is_sdk ? 40 : score_number - 1,
                                    &score_gte,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_val_bool_open(package, is_query_ada ? 0u : 1u,
                               &boolean_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_open(package,
                                      is_serialization_live
                                          ? 55
                                          : is_sdk
                                          ? (is_query_dana ? 45 : 38)
                                          : 40,
                                      &constrained,
                                      out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_open(
            package,
            view_of(is_temporal ? "-0001-01-01" : is_serialization_live ? "2026-08-03"
                               : (is_sdk ? date_value : "2026-08-11")),
            &date,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_open(
            package,
            view_of(is_temporal ? "2024-01-01T00:00:00.123456789" : is_serialization_live
                        ? "2026-08-03T03:55:00"
                        : (is_sdk ? datetime_value
                                        : "2026-08-11T07:30:00.5")),
            &datetime,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_open(
            package,
            view_of(is_temporal ? "2024-01-01T00:00:00.123456789[Asia/Seoul]" : is_serialization_live
                        ? "2026-08-03T03:55:00Z"
                        : (is_sdk ? datetime_tz_value
                                        : "2026-08-11T07:30:00Z")),
            &datetime_tz,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_open(
            package,
            view_of(is_serialization_live ? "128.45"
                               : (is_sdk ? decimal_value_text : "12.5")),
            &decimal,
                                  out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_open(
            package,
            is_serialization_live ? UINT64_C(0x402047ae147ae148)
                       : (is_sdk ? double_bits
                                       : UINT64_C(0x3ff8000000000000)),
            &double_value,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_open(
            package,
            view_of(is_temporal ? "P1M" : is_serialization_live ? "P6D"
                               : (is_sdk ? duration_value : "P1D")),
            &duration,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);

  aliases_chunk.struct_size = sizeof(aliases_chunk);
  aliases_chunk.version = FIXTURE_CREATE_ARGS_VERSION;
  aliases_chunk.values = is_serialization_live ? NULL : aliases;
  aliases_chunk.count = is_serialization_live ? 0u : 1u;
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_aliases_chunks = is_serialization_live ? NULL : &aliases_chunk;
  args.field_foo_zubar = foo;
  args.field_identifier = identifier;
  args.field_nickname = nickname;
  args.field_score = score;
  args.field_score_zugte = score_gte;
  args.field_val_bool = boolean_value;
  args.field_val_constrained = constrained;
  args.field_val_date = date;
  args.field_val_datetime = datetime;
  args.field_val_datetime_tz = datetime_tz;
  args.field_val_decimal = decimal;
  args.field_val_double = double_value;
  args.field_val_duration = duration;

  CHECK(fixture_person_create_open(package, &args, out_create,
                                   out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_create != NULL && *out_diagnostics == NULL);

  /* NULL optional scalar and sequence inputs are omitted from the streaming
     builder and normalized by the projected-create contract. */
  args.field_aliases_chunks = NULL;
  args.field_foo_zubar = NULL;
  args.field_nickname = NULL;
  args.field_score_zugte = NULL;
  CHECK(fixture_person_create_open(package, &args, &empty_optional_create,
                                   out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(empty_optional_create != NULL && *out_diagnostics == NULL);
  CHECK(fixture_person_create_close(&empty_optional_create) ==
        TYPE_BRIDGE_STATUS_OK);

  args.field_score = NULL;
  CHECK(fixture_person_create_open(package, &args, &missing_required_create,
                                   out_diagnostics) ==
        TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  CHECK(missing_required_create == NULL && *out_diagnostics != NULL);
  CHECK(execution_code_is(*out_diagnostics, "missing_required_field"));
  CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_foo_zubar_close(&foo) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_nickname_close(&nickname) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_zugte_close(&score_gte) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_bool_close(&boolean_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_close(&constrained) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_close(&datetime_tz) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_close(&decimal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_close(&double_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int open_employee_create(
    const type_bridge_schema_package_t *package, const char *identifier_text,
    int64_t rank_number, fixture_employee_create **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_employee_create_args_v1_t args = {0};
  fixture_identifier *identifier = NULL;
  fixture_party_name *party_name = NULL;
  fixture_rank *rank = NULL;

  CHECK(fixture_identifier_open(package, view_of(identifier_text), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_party_name_open(package, view_of("Query Employee"), &party_name,
                                 out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_rank_open(package, rank_number, &rank, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_identifier = identifier;
  args.field_party_name = party_name;
  args.field_rank = rank;
  CHECK(fixture_employee_create_open(package, &args, out_create,
                                     out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_create != NULL && *out_diagnostics == NULL);
  CHECK(fixture_rank_close(&rank) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_party_name_close(&party_name) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int open_manager_create(
    const type_bridge_schema_package_t *package, const char *identifier_text,
    int64_t rank_number, fixture_manager_create **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_manager_create_args_v1_t args = {0};
  fixture_identifier *identifier = NULL;
  fixture_manager_note *manager_note = NULL;
  fixture_party_name *party_name = NULL;
  fixture_rank *rank = NULL;

  CHECK(fixture_identifier_open(package, view_of(identifier_text), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_manager_note_open(package, view_of("query lead"), &manager_note,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_party_name_open(package, view_of("Query Manager"), &party_name,
                                 out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_rank_open(package, rank_number, &rank, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_identifier = identifier;
  args.field_manager_note = manager_note;
  args.field_party_name = party_name;
  args.field_rank = rank;
  CHECK(fixture_manager_create_open(package, &args, out_create,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_create != NULL && *out_diagnostics == NULL);
  CHECK(fixture_rank_close(&rank) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_party_name_close(&party_name) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_manager_note_close(&manager_note) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int open_network_link_create(
    const type_bridge_schema_package_t *package,
    type_bridge_byte_view_t origin_iid,
    type_bridge_byte_view_t destination_iid,
    fixture_network_link_create **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_network_link_create_args_v1_t args = {0};
  fixture_network_link_create_role_participant_chunks_v1_t participants_chunk =
      {0};
  fixture_identifier *identifier = NULL;
  fixture_nickname *nickname = NULL;
  fixture_person_ref *origin_reference = NULL;
  fixture_person_ref *destination_reference = NULL;
  fixture_network_link_origin_player *origin = NULL;
  fixture_network_link_destination_player *destination = NULL;
  fixture_network_link_participant_player *origin_participant = NULL;
  fixture_network_link_participant_player *destination_participant = NULL;
  const fixture_network_link_participant_player *participants[2];

  CHECK(fixture_identifier_open(package, view_of("query-link"), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_nickname_open(package, view_of("query route"), &nickname,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_from_iid(package, origin_iid, &origin_reference,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_from_iid(package, destination_iid,
                                    &destination_reference,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_origin_player_from_person(
            origin_reference, &origin, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_destination_player_from_person(
            destination_reference, &destination, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_participant_player_from_person(
            origin_reference, &origin_participant, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_participant_player_from_person(
            destination_reference, &destination_participant,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  participants[0] = origin_participant;
  participants[1] = destination_participant;
  participants_chunk.struct_size = sizeof(participants_chunk);
  participants_chunk.version = FIXTURE_CREATE_ARGS_VERSION;
  participants_chunk.values = participants;
  participants_chunk.count = 2u;
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_identifier = identifier;
  args.field_nickname = nickname;
  args.role_destination = destination;
  args.role_origin = origin;
  args.role_participant_chunks = &participants_chunk;
  CHECK(fixture_network_link_create_open(package, &args, out_create,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_create != NULL && *out_diagnostics == NULL);
  CHECK(fixture_network_link_participant_player_close(
            &destination_participant) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_participant_player_close(&origin_participant) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_destination_player_close(&destination) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_origin_player_close(&origin) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&destination_reference) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&origin_reference) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_nickname_close(&nickname) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_person(
    const fixture_person *person, const char *expected_identifier,
    int64_t expected_score,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  char expected_alias[96];
  fixture_aliases *alias = NULL;
  fixture_foo_zubar *foo = NULL;
  fixture_identifier *identifier = NULL;
  fixture_nickname *nickname = NULL;
  fixture_score *score = NULL;
  fixture_score_zugte *score_gte = NULL;
  fixture_val_bool *boolean_value = NULL;
  fixture_val_constrained *constrained = NULL;
  fixture_val_date *date = NULL;
  fixture_val_datetime *datetime = NULL;
  fixture_val_datetime_tz *datetime_tz = NULL;
  fixture_val_decimal *decimal = NULL;
  fixture_val_double *double_value = NULL;
  fixture_val_duration *duration = NULL;
  fixture_person_ref *reference = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  int64_t long_value = 0;
  uint64_t bits = 0u;
  uint8_t bool_value = 0u;
  size_t aliases_count = 0u;
  const int is_query_ada = strcmp(expected_identifier, "query-ada") == 0;
  const int is_query_dana = strcmp(expected_identifier, "query-dana") == 0;
  const int is_sdk = is_query_ada || is_query_dana;
  const char *expected_alias_value =
      is_query_ada ? "analyst" : (is_query_dana ? "engineer" : expected_alias);

  CHECK(snprintf(expected_alias, sizeof(expected_alias), "%s-alias",
                 expected_identifier) > 0);
  CHECK(fixture_person_aliases_count(person, &aliases_count,
                                     out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(aliases_count == 1u);
  CHECK(fixture_person_aliases_at(person, 0u, &alias, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_aliases_value(alias, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, expected_alias_value));
  CHECK(fixture_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_person_foo_zubar(person, &foo, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_foo_zubar_value(foo, &long_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(long_value == expected_score + 100);
  CHECK(fixture_foo_zubar_close(&foo) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier(person, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, expected_identifier));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_nickname(person, &nickname, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  if (is_query_dana) {
    CHECK(nickname == NULL);
  } else {
    CHECK(fixture_nickname_value(nickname, &text, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(same_text(text, is_query_ada ? "Ada" : expected_identifier));
    CHECK(fixture_nickname_close(&nickname) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_person_score(person, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_value(score, &long_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(long_value == expected_score);
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score_zugte(person, &score_gte, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_zugte_value(score_gte, &long_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(long_value == (is_sdk ? 40 : expected_score - 1));
  CHECK(fixture_score_zugte_close(&score_gte) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_bool(person, &boolean_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_bool_value(boolean_value, &bool_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(bool_value == (is_query_ada ? 0u : 1u));
  CHECK(fixture_val_bool_close(&boolean_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_constrained(person, &constrained,
                                        out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_value(constrained, &long_value,
                                       out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(long_value == (is_sdk ? (is_query_dana ? 45 : 38) : 40));
  CHECK(fixture_val_constrained_close(&constrained) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_date(person, &date, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_value(date, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, is_sdk
                            ? (is_query_dana ? "2026-08-13" : "2026-08-12")
                            : "2026-08-11"));
  CHECK(fixture_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_datetime(person, &datetime, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_value(datetime, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text,
                  is_sdk
                      ? (is_query_dana ? "2026-08-13T10:45:00"
                                       : "2026-08-12T09:30:00")
                      : "2026-08-11T07:30:00.5"));
  CHECK(fixture_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_datetime_tz(person, &datetime_tz,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_value(datetime_tz, &text,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text,
                  is_sdk
                      ? (is_query_dana ? "2026-08-13T10:45:00Z"
                                       : "2026-08-12T09:30:00Z")
                      : "2026-08-11T07:30:00Z"));
  CHECK(fixture_val_datetime_tz_close(&datetime_tz) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_decimal(person, &decimal, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_value(decimal, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, is_sdk
                            ? (is_query_dana ? "45.5" : "38.5")
                            : "12.5"));
  CHECK(fixture_val_decimal_close(&decimal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_double(person, &double_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_value(double_value, &bits, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(bits == (is_sdk
                     ? (is_query_dana ? UINT64_C(0x4046800000000000)
                                      : UINT64_C(0x4043000000000000))
                     : UINT64_C(0x3ff8000000000000)));
  CHECK(fixture_val_double_close(&double_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_duration(person, &duration, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_value(duration, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, is_sdk
                            ? (is_query_dana ? "PT45S" : "PT38S")
                            : "P1D"));
  CHECK(fixture_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_person_reference(person, &reference, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_identifier_key(reference, &identifier,
                                           out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, expected_identifier));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&reference) == TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_diagnostics == NULL);
  return 0;
}

static int copy_person_iid(const fixture_person *person, uint8_t *storage,
                           size_t capacity, size_t *out_length,
                           type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_byte_view_t iid = {NULL, 0u};
  CHECK(fixture_person_iid(person, &iid, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(iid.data != NULL && iid.length != 0u && iid.length <= capacity);
  memcpy(storage, iid.data, iid.length);
  *out_length = iid.length;
  return 0;
}

static int check_reference_constructors(
    const type_bridge_schema_package_t *package, type_bridge_byte_view_t iid,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_identifier *identifier = NULL;
  fixture_identifier *key = NULL;
  fixture_person_ref *reference = NULL;
  type_bridge_byte_view_t actual = {NULL, 0u};

  CHECK(fixture_person_ref_from_iid(package, iid, &reference,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_iid(reference, &actual, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(actual.length == iid.length &&
        memcmp(actual.data, iid.data, iid.length) == 0);
  CHECK(fixture_person_ref_close(&reference) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_identifier_open(package, view_of("query-ada"), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_from_key(package, identifier, &reference,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_identifier_key(reference, &key, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(key, &actual, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(actual, "query-ada"));
  CHECK(fixture_identifier_close(&key) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&reference) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_diagnostics == NULL);
  return 0;
}

static int open_membership_create(
    const type_bridge_schema_package_t *package, type_bridge_byte_view_t person_iid,
    fixture_membership_create **out_create,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_person_ref *person_reference = NULL;
  fixture_person_ref *extracted_reference = NULL;
  fixture_membership_member_player *member = NULL;
  fixture_membership_create_args_v1_t args = {0};
  fixture_membership_member_player_kind_t kind =
      fixture_membership_member_player_kind_unknown;
  type_bridge_byte_view_t extracted_iid = {NULL, 0u};

  CHECK(fixture_person_ref_from_iid(package, person_iid, &person_reference,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_member_player_from_person(
            person_reference, &member, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(member != NULL && *out_diagnostics == NULL);
  CHECK(fixture_membership_member_player_kind(member, &kind,
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(kind == fixture_membership_member_player_kind_person);
  CHECK(fixture_membership_member_player_as_person(
            member, &extracted_reference, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(extracted_reference != NULL);
  CHECK(fixture_person_ref_iid(extracted_reference, &extracted_iid,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(extracted_iid.length == person_iid.length &&
        memcmp(extracted_iid.data, person_iid.data, person_iid.length) == 0);

  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.role_member = member;
  CHECK(fixture_membership_create_open(package, &args, out_create,
                                        out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_create != NULL && *out_diagnostics == NULL);
  /* The create snapshots the union; both the union and its extracted reference
     remain independently owned and reusable. */
  kind = fixture_membership_member_player_kind_unknown;
  CHECK(fixture_membership_member_player_kind(member, &kind,
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(kind == fixture_membership_member_player_kind_person);
  CHECK(fixture_person_ref_close(&extracted_reference) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_member_player_close(&member) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&person_reference) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_membership(
    const fixture_membership *membership,
    type_bridge_byte_view_t expected_person_iid,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_membership_member_player *member = NULL;
  fixture_membership_member_player_kind_t kind =
      fixture_membership_member_player_kind_unknown;
  fixture_person_ref *person_reference = NULL;
  fixture_membership_ref *membership_reference = NULL;
  type_bridge_byte_view_t actual_iid = {NULL, 0u};

  CHECK(fixture_membership_reference(membership, &membership_reference,
                                      out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(membership_reference != NULL);
  CHECK(fixture_membership_ref_close(&membership_reference) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_member(membership, &member, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(member != NULL);
  CHECK(fixture_membership_member_player_kind(member, &kind,
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(kind == fixture_membership_member_player_kind_person);
  CHECK(fixture_membership_member_player_as_person(
            member, &person_reference, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(person_reference != NULL);
  CHECK(fixture_person_ref_iid(person_reference, &actual_iid,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(actual_iid.length == expected_person_iid.length &&
        memcmp(actual_iid.data, expected_person_iid.data,
               expected_person_iid.length) == 0);
  CHECK(fixture_person_ref_close(&person_reference) == TYPE_BRIDGE_STATUS_OK);
  /* Extracted references are clones; closing one does not consume the union. */
  kind = fixture_membership_member_player_kind_unknown;
  CHECK(fixture_membership_member_player_kind(member, &kind,
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(kind == fixture_membership_member_player_kind_person);
  CHECK(fixture_membership_member_player_close(&member) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(*out_diagnostics == NULL);
  return 0;
}

static int copy_membership_iid(
    const fixture_membership *membership, uint8_t *storage, size_t capacity,
    size_t *out_length,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_byte_view_t iid = {NULL, 0u};
  CHECK(fixture_membership_iid(membership, &iid, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(iid.data != NULL && iid.length != 0u && iid.length <= capacity);
  memcpy(storage, iid.data, iid.length);
  *out_length = iid.length;
  return 0;
}

static int check_query_person_score(
    const fixture_person *person, int64_t minimum,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_score *score = NULL;
  int64_t value = 0;
  CHECK(fixture_person_score(person, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(score != NULL);
  CHECK(fixture_score_value(score, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(value >= minimum);
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_query_person_identifier(
    const fixture_person *person, const char *expected,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_identifier *identifier = NULL;
  type_bridge_byte_view_t value = {NULL, 0u};
  CHECK(fixture_person_identifier(person, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(value, expected));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int read_query_person_identifier(
    const fixture_person *person, char *output, size_t capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_identifier *identifier = NULL;
  type_bridge_byte_view_t value = {NULL, 0u};
  CHECK(fixture_person_identifier(person, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_stable_text(value, output, capacity));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int read_query_person_score(
    const fixture_person *person, int64_t *out_score,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_score *score = NULL;
  CHECK(out_score != NULL);
  CHECK(fixture_person_score(person, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_value(score, out_score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int observe_query_person_model_values(
    const fixture_person *person,
    sdk_person_rows_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_aliases *alias = NULL;
  fixture_val_bool *boolean_value = NULL;
  fixture_val_date *date = NULL;
  fixture_val_datetime *datetime = NULL;
  fixture_val_datetime_tz *datetime_tz = NULL;
  fixture_val_decimal *decimal = NULL;
  fixture_val_double *double_value = NULL;
  fixture_val_duration *duration = NULL;
  fixture_identifier *identifier = NULL;
  fixture_nickname *nickname = NULL;
  fixture_person_ref *reference = NULL;
  fixture_score *score = NULL;
  type_bridge_byte_view_t value = {NULL, 0u};
  uint8_t bool_value = 0u;
  uint64_t double_bits = 0u;
  int64_t long_value = 0;
  size_t alias_count = 0u;

  CHECK(person != NULL && observation != NULL);
  CHECK(fixture_person_aliases_count(person, &alias_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(alias_count != 0u);
  CHECK(fixture_person_aliases_at(person, 0u, &alias, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_aliases_value(alias, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_stable_text(value, observation->first_alias,
                         sizeof(observation->first_alias)));
  CHECK(fixture_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_person_nickname(person, &nickname, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  if (nickname != NULL) {
    CHECK(fixture_nickname_value(nickname, &value, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(copy_stable_text(value, observation->first_nickname,
                           sizeof(observation->first_nickname)));
    CHECK(fixture_nickname_close(&nickname) == TYPE_BRIDGE_STATUS_OK);
  }

  CHECK(fixture_person_reference(person, &reference, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_identifier_key(reference, &identifier,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_stable_text(value, observation->first_reference_key,
                         sizeof(observation->first_reference_key)));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&reference) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_person_val_bool(person, &boolean_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_bool_value(boolean_value, &bool_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 0;
  CHECK(fixture_val_bool_close(&boolean_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_date(person, &date, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_value(date, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 1;
  CHECK(fixture_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_datetime(person, &datetime, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_value(datetime, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 2;
  CHECK(fixture_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_datetime_tz(person, &datetime_tz,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_value(datetime_tz, &value,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 3;
  CHECK(fixture_val_datetime_tz_close(&datetime_tz) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_decimal(person, &decimal, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_value(decimal, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 4;
  CHECK(fixture_val_decimal_close(&decimal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_double(person, &double_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_value(double_value, &double_bits, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 5;
  CHECK(fixture_val_double_close(&double_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_val_duration(person, &duration, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_value(duration, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 6;
  CHECK(fixture_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score(person, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_value(score, &long_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 7;
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier(person, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  observation->first_scalar_domain_mask |= UINT32_C(1) << 8;
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int observe_person_rows(
    fixture_query_rows_result *result,
    sdk_person_rows_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  size_t row_count = 0u;
  size_t row_index;
  CHECK(observation != NULL);
  memset(observation, 0, sizeof(*observation));
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count <= 4u);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_person *person = NULL;
    CHECK(fixture_person_query_exact_one_at(
              fixture_person_query_exact_one_result_slot_v1_t_rows(result,
                                                                    0u),
              row_index, &person, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(read_query_person_identifier(person, observation->keys[row_index],
                                       sizeof(observation->keys[row_index]),
                                       out_diagnostics) == 0);
    CHECK(read_query_person_score(person, &observation->scores[row_index],
                                  out_diagnostics) == 0);
    CHECK(check_person(person, observation->keys[row_index],
                       observation->scores[row_index], out_diagnostics) == 0);
    if (row_index == 0u) {
      CHECK(observe_query_person_model_values(person, observation,
                                              out_diagnostics) == 0);
    }
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  }
  observation->count = row_count;
  return 0;
}

static int check_rows_identifiers(
    fixture_query_rows_result *result, const char *const *expected,
    size_t expected_count,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_query_row_result_ref_v1_t result_ref =
      fixture_query_rows_result_ref(result);
  size_t row_count = 0u;
  size_t row_index;
  CHECK(fixture_query_result_row_count(result_ref, &row_count,
                                       out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == expected_count);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_person_query_exact_one_result_slot_v1_t slot =
        fixture_person_query_exact_one_result_slot_v1_t_rows(result, 0u);
    fixture_person *person = NULL;
    CHECK(fixture_person_query_exact_one_at(slot, row_index, &person,
                                            out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_query_person_identifier(person, expected[row_index],
                                        out_diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  }
  return 0;
}

static int check_rows_result(
    fixture_query_rows_result *result, size_t expected_count,
    int64_t minimum,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_query_row_result_ref_v1_t result_ref =
      fixture_query_rows_result_ref(result);
  size_t row_count = 0u;
  size_t row_index;
  int seen_38 = 0;
  int seen_45 = 0;
  CHECK(fixture_query_result_row_count(result_ref, &row_count,
                                       out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == expected_count);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_person_query_exact_one_result_slot_v1_t slot =
        fixture_person_query_exact_one_result_slot_v1_t_rows(result, 0u);
    fixture_person *person = NULL;
    fixture_score *score = NULL;
    int64_t score_value = 0;
    CHECK(fixture_person_query_exact_one_at(slot, row_index, &person,
                                            out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(person != NULL);
    CHECK(check_query_person_score(person, minimum, out_diagnostics) == 0);
    CHECK(fixture_person_score(person, &score, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_score_value(score, &score_value, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    if (expected_count == 2u && minimum == 30 &&
        (score_value == 38 || score_value == 45)) {
      CHECK(check_person(person,
                         score_value == 38 ? "query-ada" : "query-dana",
                         score_value, out_diagnostics) == 0);
    }
    seen_38 += score_value == 38;
    seen_45 += score_value == 45;
    CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  }
  if (expected_count == 2u && minimum == 30) {
    CHECK(seen_38 == 1 && seen_45 == 1);
  }
  return 0;
}

static int check_employee_exact_result(
    fixture_query_rows_result *result, char *out_key, size_t key_capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_employee *value = NULL;
  fixture_identifier *identifier = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  size_t row_count = 0u;
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_employee_query_exact_one_at(
            fixture_employee_query_exact_one_result_slot_v1_t_rows(result,
                                                                    0u),
            0u, &value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_identifier(value, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "query-employee"));
  CHECK(copy_stable_text(text, out_key, key_capacity));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_close(&value) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_employee_subtype_result(
    fixture_query_rows_result *result, char *out_employee_key,
    size_t employee_key_capacity, char *out_manager_key,
    size_t manager_key_capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_employee_query_subtypes_result *first = NULL;
  fixture_employee_query_subtypes_result *second = NULL;
  fixture_employee_query_subtypes_result_kind_t first_kind =
      fixture_employee_query_subtypes_result_kind_unknown;
  fixture_employee_query_subtypes_result_kind_t second_kind =
      fixture_employee_query_subtypes_result_kind_unknown;
  fixture_employee *employee_value = NULL;
  fixture_manager *manager_value = NULL;
  fixture_identifier *identifier = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  size_t row_count = 0u;
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 2u);
  CHECK(fixture_employee_query_subtypes_one_at(
            fixture_employee_query_subtypes_one_result_slot_v1_t_rows(result,
                                                                       0u),
            0u, &first, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_one_at(
            fixture_employee_query_subtypes_one_result_slot_v1_t_rows(result,
                                                                       0u),
            1u, &second, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_result_kind(
            first, &first_kind, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_result_kind(
            second, &second_kind, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(first_kind == fixture_employee_query_subtypes_result_kind_employee);
  CHECK(second_kind == fixture_employee_query_subtypes_result_kind_manager);
  CHECK(fixture_employee_query_subtypes_result_as_employee(
            first, &employee_value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_identifier(employee_value, &identifier,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "query-employee"));
  CHECK(copy_stable_text(text, out_employee_key, employee_key_capacity));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_result_as_manager(
            second, &manager_value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_manager_identifier(manager_value, &identifier,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "query-manager"));
  CHECK(copy_stable_text(text, out_manager_key, manager_key_capacity));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_close(&employee_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_manager_close(&manager_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_result_close(&second) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employee_query_subtypes_result_close(&first) ==
        TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int read_person_reference_key(
    const fixture_person_ref *reference, const char *expected,
    char *output, size_t capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_identifier *identifier = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  CHECK(fixture_person_ref_identifier_key(reference, &identifier, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, expected));
  CHECK(copy_stable_text(text, output, capacity));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_membership_query_result(
    fixture_query_rows_result *result, type_bridge_byte_view_t ada_iid,
    char *out_member_key, size_t member_key_capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_membership *membership = NULL;
  fixture_membership_member_player *player = NULL;
  fixture_person_ref *member = NULL;
  size_t row_count = 0u;
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_membership_query_exact_one_at(
            fixture_membership_query_exact_one_result_slot_v1_t_rows(result,
                                                                      0u),
            0u, &membership, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_membership(membership, ada_iid, out_diagnostics) == 0);
  CHECK(fixture_membership_member(membership, &player, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_member_player_as_person(player, &member, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(read_person_reference_key(member, "query-ada", out_member_key, member_key_capacity, out_diagnostics) == 0);
  CHECK(fixture_person_ref_close(&member) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_member_player_close(&player) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_membership_close(&membership) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_network_topology_result(
    fixture_query_rows_result *result, char *out_source_key,
    size_t source_key_capacity, char *out_target_key,
    size_t target_key_capacity,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_network_link *link = NULL;
  fixture_identifier *identifier = NULL;
  fixture_person_ref *source = NULL;
  fixture_person_ref *target = NULL;
  fixture_network_link_origin_player *origin = NULL;
  fixture_network_link_destination_player *destination = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  size_t row_count = 0u;
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_network_link_query_exact_one_at(
            fixture_network_link_query_exact_one_result_slot_v1_t_rows(result,
                                                                         0u),
            0u, &link, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_identifier(link, &identifier, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "query-link"));
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_origin(link, &origin, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_destination(link, &destination, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_origin_player_as_person(origin, &source, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_destination_player_as_person(destination, &target, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(read_person_reference_key(source, "query-ada", out_source_key, source_key_capacity, out_diagnostics) == 0);
  CHECK(read_person_reference_key(target, "query-dana", out_target_key, target_key_capacity, out_diagnostics) == 0);
  CHECK(fixture_person_ref_close(&target) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&source) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_origin_player_close(&origin) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_destination_player_close(&destination) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_network_link_close(&link) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_reachable_result(
    fixture_query_rows_result *result,
    sdk_topology_observation_t *observation, size_t max_hops,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_person *source = NULL;
  fixture_person *target = NULL;
  size_t row_count = 0u;
  CHECK(observation != NULL && max_hops != 0u);
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_rows(result, 0u),
            0u, &source, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_rows(result, 1u),
            0u, &target, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_query_person_identifier(source, "query-ada", out_diagnostics) ==
        0);
  CHECK(check_query_person_identifier(target, "query-dana", out_diagnostics) ==
        0);
  CHECK(read_query_person_identifier(source, observation->reachable_from,
                                     sizeof(observation->reachable_from),
                                     out_diagnostics) == 0);
  CHECK(read_query_person_identifier(target, observation->reachable_to,
                                     sizeof(observation->reachable_to),
                                     out_diagnostics) == 0);
  observation->max_hops = max_hops;
  CHECK(fixture_person_close(&target) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&source) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_cross_join_result(
    fixture_query_rows_result *result,
    sdk_topology_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  int seen[4] = {0, 0, 0, 0};
  size_t row_count = 0u;
  size_t row_index;
  CHECK(observation != NULL);
  CHECK(fixture_query_result_row_count(fixture_query_rows_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 4u);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_person *left = NULL;
    fixture_person *right = NULL;
    fixture_identifier *left_identifier = NULL;
    fixture_identifier *right_identifier = NULL;
    type_bridge_byte_view_t left_text = {NULL, 0u};
    type_bridge_byte_view_t right_text = {NULL, 0u};
    int left_index;
    int right_index;
    CHECK(fixture_person_query_exact_one_at(
              fixture_person_query_exact_one_result_slot_v1_t_rows(result,
                                                                    0u),
              row_index, &left, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_at(
              fixture_person_query_exact_one_result_slot_v1_t_rows(result,
                                                                    1u),
              row_index, &right, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier(left, &left_identifier,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier(right, &right_identifier,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_identifier_value(left_identifier, &left_text,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_identifier_value(right_identifier, &right_text,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    left_index = same_text(left_text, "query-ada")
                     ? 0
                     : (same_text(left_text, "query-dana") ? 1 : -1);
    right_index = same_text(right_text, "query-ada")
                      ? 0
                      : (same_text(right_text, "query-dana") ? 1 : -1);
    CHECK(left_index >= 0 && right_index >= 0);
    CHECK(seen[left_index * 2 + right_index] == 0);
    seen[left_index * 2 + right_index] = 1;
    CHECK(copy_stable_text(
        left_text, observation->cross_pairs[left_index * 2 + right_index][0],
        sizeof(observation->cross_pairs[left_index * 2 + right_index][0])));
    CHECK(copy_stable_text(
        right_text, observation->cross_pairs[left_index * 2 + right_index][1],
        sizeof(observation->cross_pairs[left_index * 2 + right_index][1])));
    CHECK(fixture_identifier_close(&right_identifier) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_identifier_close(&left_identifier) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_close(&right) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_close(&left) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(seen[0] == 1 && seen[1] == 1 && seen[2] == 1 && seen[3] == 1);
  observation->cross_pair_count = row_count;
  return 0;
}

static int check_selection_shape_result(
    fixture_query_page_result *result,
    char *out_origin, size_t origin_capacity,
    char out_participants[2][64], size_t *out_participant_count,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  const char *const expected_participants[2] = {"query-ada", "query-dana"};
  fixture_person *origin = NULL;
  fixture_person_query_exact_collect_result_slot_v1_t participants =
      fixture_person_query_exact_collect_result_slot_v1_t_page(result, 1u);
  size_t participant_count = 0u;
  size_t participant_index;
  size_t row_count = 0u;
  CHECK(out_origin != NULL && out_participants != NULL &&
        out_participant_count != NULL);
  *out_participant_count = 0u;
  CHECK(fixture_query_result_row_count(fixture_query_page_result_ref(result),
                                       &row_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_page(result, 0u),
            0u, &origin, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_query_person_identifier(origin, "query-ada", out_diagnostics) ==
        0);
  CHECK(read_query_person_identifier(origin, out_origin, origin_capacity,
                                     out_diagnostics) == 0);
  CHECK(fixture_person_close(&origin) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_collect_count(
            participants, 0u, &participant_count, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(participant_count == 2u);
  for (participant_index = 0u; participant_index < participant_count;
       ++participant_index) {
    fixture_person *participant = NULL;
    CHECK(fixture_person_query_exact_collect_at(
              participants, 0u, participant_index, &participant,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_query_person_identifier(participant,
                                        expected_participants[participant_index],
                                        out_diagnostics) == 0);
    CHECK(read_query_person_identifier(
              participant, out_participants[participant_index],
              sizeof(out_participants[participant_index]), out_diagnostics) ==
          0);
    CHECK(fixture_person_close(&participant) == TYPE_BRIDGE_STATUS_OK);
  }
  *out_participant_count = participant_count;
  return 0;
}

static int check_sdk_reducers(
    fixture_query_reduction_result_ref_v1_t result,
    sdk_reducer_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  const int64_t expected_longs[3] = {83, 38, 45};
  const uint64_t expected_doubles[3] = {
      UINT64_C(0x4044c00000000000), UINT64_C(0x4044c00000000000),
      UINT64_C(0x4013cc8a99af5453)};
  type_bridge_query_reduction_group_kind_t group_kind = 0u;
  type_bridge_query_reduced_value_metadata_v1_t metadata = {0};
  uint64_t count = 0u;
  size_t row_count = 0u;
  size_t index;

  CHECK(observation != NULL);
  CHECK(fixture_query_reduction_result_row_count(
            result, &row_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 1u);
  CHECK(fixture_query_reduction_group_kind(
            result, 0u, &group_kind, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(group_kind == TYPE_BRIDGE_QUERY_REDUCTION_GROUP_NONE);
  CHECK(fixture_query_reduced_count_value(
            fixture_query_reduced_count_slot(result, 0u), 0u, &count,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 2u);
  observation->count = count;
  for (index = 0u; index < 3u; ++index) {
    int64_t value = 0;
    fixture_query_reduced_integer_64_slot_v1_t slot =
        fixture_query_reduced_integer_64_slot(result, index + 1u);
    CHECK(fixture_query_reduced_integer_64_metadata(
              slot, 0u, &metadata, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(metadata.kind == TYPE_BRIDGE_QUERY_REDUCED_INTEGER &&
          metadata.present == 1u);
    CHECK(fixture_query_reduced_integer_64_value(
              slot, 0u, &value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(value == expected_longs[index]);
    if (index == 0u) {
      observation->sum = value;
    } else if (index == 1u) {
      observation->minimum = value;
    } else {
      observation->maximum = value;
    }
  }
  for (index = 0u; index < 3u; ++index) {
    uint64_t bits = 0u;
    fixture_query_reduced_double_64_slot_v1_t slot =
        fixture_query_reduced_double_64_slot(result, index + 4u);
    CHECK(fixture_query_reduced_double_64_metadata(
              slot, 0u, &metadata, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(metadata.kind == TYPE_BRIDGE_QUERY_REDUCED_DOUBLE &&
          metadata.present == 1u);
    CHECK(fixture_query_reduced_double_64_bits(
              slot, 0u, &bits, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(bits == expected_doubles[index]);
    if (index == 0u) {
      observation->mean_bits = bits;
    } else if (index == 1u) {
      observation->median_bits = bits;
    } else {
      observation->standard_deviation_bits = bits;
    }
  }
  return 0;
}

static int check_sdk_binding_groups(
    fixture_query_reduction_result_ref_v1_t result,
    sdk_reducer_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  size_t row_count = 0u;
  size_t row_index;
  int seen_ada = 0;
  int seen_dana = 0;

  CHECK(observation != NULL);
  CHECK(fixture_query_reduction_result_row_count(
            result, &row_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 2u);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_person *person = NULL;
    fixture_identifier *identifier = NULL;
    type_bridge_byte_view_t text = {NULL, 0u};
    type_bridge_query_reduction_group_kind_t group_kind = 0u;
    uint64_t count = 0u;
    CHECK(fixture_query_reduction_group_kind(
              result, row_index, &group_kind, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(group_kind == TYPE_BRIDGE_QUERY_REDUCTION_GROUP_THING);
    CHECK(fixture_person_query_exact_reduction_group_slot_v1_t_thing_at(
              fixture_person_query_exact_reduction_group_slot_v1_t_thing(
                  result),
              row_index, &person, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier(person, &identifier, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    seen_ada += same_text(text, "query-ada");
    seen_dana += same_text(text, "query-dana");
    CHECK(fixture_query_reduced_count_value(
              fixture_query_reduced_count_slot(result, 0u), row_index, &count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 1u);
    if (same_text(text, "query-ada")) {
      CHECK(copy_stable_text(text, observation->binding_keys[0],
                             sizeof(observation->binding_keys[0])));
      observation->binding_counts[0] = count;
    } else {
      CHECK(same_text(text, "query-dana"));
      CHECK(copy_stable_text(text, observation->binding_keys[1],
                             sizeof(observation->binding_keys[1])));
      observation->binding_counts[1] = count;
    }
    CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(seen_ada == 1 && seen_dana == 1);
  return 0;
}

static int check_sdk_field_groups(
    fixture_query_reduction_result_ref_v1_t result,
    sdk_reducer_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  size_t row_count = 0u;
  size_t row_index;
  int seen_38 = 0;
  int seen_45 = 0;

  CHECK(observation != NULL);
  CHECK(fixture_query_reduction_result_row_count(
            result, &row_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 2u);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_score *score = NULL;
    type_bridge_query_reduction_group_kind_t group_kind = 0u;
    int64_t value = 0;
    uint64_t count = 0u;
    CHECK(fixture_query_reduction_group_kind(
              result, row_index, &group_kind, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(group_kind == TYPE_BRIDGE_QUERY_REDUCTION_GROUP_FIELD);
    CHECK(fixture_person_score_query_field_reduction_group_slot_v1_t_value(
              fixture_person_score_query_field_reduction_group_slot_v1_t_from_result(
                  result, 0u),
              row_index, &score, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_score_value(score, &value, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    seen_38 += value == 38;
    seen_45 += value == 45;
    CHECK(fixture_query_reduced_count_value(
              fixture_query_reduced_count_slot(result, 0u), row_index, &count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 1u);
    if (value == 38) {
      observation->field_keys[0] = value;
      observation->field_counts[0] = count;
    } else {
      CHECK(value == 45);
      observation->field_keys[1] = value;
      observation->field_counts[1] = count;
    }
    CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(seen_38 == 1 && seen_45 == 1);
  return 0;
}

static int check_sdk_field_tuple_groups(
    fixture_query_reduction_result_ref_v1_t result,
    sdk_reducer_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  size_t row_count = 0u;
  size_t row_index;
  int seen_38 = 0;
  int seen_45 = 0;

  CHECK(observation != NULL);
  CHECK(fixture_query_reduction_result_row_count(
            result, &row_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(row_count == 2u);
  for (row_index = 0u; row_index < row_count; ++row_index) {
    fixture_score *score = NULL;
    fixture_score_zugte *score_gte = NULL;
    type_bridge_query_reduction_group_kind_t group_kind = 0u;
    size_t field_count = 0u;
    int64_t score_value = 0;
    int64_t score_gte_value = 0;
    uint64_t count = 0u;
    CHECK(fixture_query_reduction_group_kind(
              result, row_index, &group_kind, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(group_kind == TYPE_BRIDGE_QUERY_REDUCTION_GROUP_FIELDS);
    CHECK(fixture_query_reduction_group_field_count(
              result, row_index, &field_count, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(field_count == 2u);
    CHECK(fixture_person_score_query_field_reduction_group_slot_v1_t_value(
              fixture_person_score_query_field_reduction_group_slot_v1_t_from_result(
                  result, 0u),
              row_index, &score, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_zugte_query_field_reduction_group_slot_v1_t_value(
              fixture_person_score_zugte_query_field_reduction_group_slot_v1_t_from_result(
                  result, 1u),
              row_index, &score_gte, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_score_value(score, &score_value, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_score_zugte_value(score_gte, &score_gte_value,
                                     out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(score_gte_value == 40);
    seen_38 += score_value == 38;
    seen_45 += score_value == 45;
    CHECK(fixture_query_reduced_count_value(
              fixture_query_reduced_count_slot(result, 0u), row_index, &count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 1u);
    if (score_value == 38) {
      observation->tuple_keys[0][0] = score_value;
      observation->tuple_keys[0][1] = score_gte_value;
      observation->tuple_counts[0] = count;
    } else {
      CHECK(score_value == 45);
      observation->tuple_keys[1][0] = score_value;
      observation->tuple_keys[1][1] = score_gte_value;
      observation->tuple_counts[1] = count;
    }
    CHECK(fixture_score_zugte_close(&score_gte) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(seen_38 == 1 && seen_45 == 1);
  return 0;
}

/* One program, two configurations: a terminal runs on a direct database or a
 * built-in proxy connection through the matching *_query_execute_v1 call. */
typedef struct query_connection {
  const char *name;
  const type_bridge_database_t *database;
  const type_bridge_proxy_connection_t *proxy;
} query_connection_t;

typedef struct connection_terminals_observation {
  sdk_person_rows_observation_t rows;
  sdk_person_rows_observation_t first;
  sdk_person_rows_observation_t nickname;
  type_bridge_query_page_metadata_v1_t page_metadata;
  char page_key[64];
  uint64_t count;
  uint8_t exists;
  char refusal_code[96];
} connection_terminals_observation_t;

/* Dispatches one terminal to the generated execute wrapper of the
 * connection's transport; both wrappers return the same typed result. */
#define CONNECTION_EXECUTE(kind, connection, terminal, limits, out_result,     \
                           out_diagnostics)                                    \
  ((connection)->proxy != NULL                                                 \
       ? fixture_proxy_query_execute_##kind((connection)->proxy, (terminal),   \
                                            (limits), NULL, (out_result),      \
                                            (out_diagnostics))                 \
       : fixture_database_query_execute_##kind(                                \
             (connection)->database, (terminal), (limits), NULL, (out_result), \
             (out_diagnostics)))

static int observe_connection_terminals(
    const query_connection_t *connection,
    const fixture_query_rows_terminal *rows_terminal,
    const fixture_query_first_terminal *first_terminal,
    const fixture_query_rows_terminal *nickname_terminal,
    const fixture_query_page_terminal *page_terminal,
    const fixture_query_count_terminal *count_terminal,
    const fixture_query_exists_terminal *exists_terminal,
    connection_terminals_observation_t *observation,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_query_execution_limits_v1_t one_item =
      TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  fixture_query_rows_result *rows_result = NULL;
  fixture_query_page_result *page_result = NULL;
  fixture_query_count_result *count_result = NULL;
  fixture_query_exists_result *exists_result = NULL;
  fixture_person *page_person = NULL;
  memset(observation, 0, sizeof(*observation));

  CHECK(CONNECTION_EXECUTE(rows, connection, rows_terminal, NULL,
                           &rows_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(observe_person_rows(rows_result, &observation->rows,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&rows_result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(CONNECTION_EXECUTE(first, connection, first_terminal, NULL,
                           &rows_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(observe_person_rows(rows_result, &observation->first,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&rows_result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(CONNECTION_EXECUTE(rows, connection, nickname_terminal, NULL,
                           &rows_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(observe_person_rows(rows_result, &observation->nickname,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&rows_result) == TYPE_BRIDGE_STATUS_OK);

  CHECK(CONNECTION_EXECUTE(page, connection, page_terminal, NULL,
                           &page_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_page_metadata(page_result, &observation->page_metadata,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_page(page_result,
                                                                  0u),
            0u, &page_person, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(read_query_person_identifier(page_person, observation->page_key,
                                     sizeof(observation->page_key),
                                     out_diagnostics) == 0);
  CHECK(fixture_person_close(&page_person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_page_result_close(&page_result) == TYPE_BRIDGE_STATUS_OK);

  CHECK(CONNECTION_EXECUTE(count, connection, count_terminal, NULL,
                           &count_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_result_value(count_result, &observation->count,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_result_close(&count_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(CONNECTION_EXECUTE(exists, connection, exists_terminal, NULL,
                           &exists_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_result_value(exists_result, &observation->exists,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_result_close(&exists_result) ==
        TYPE_BRIDGE_STATUS_OK);

  /* A two-row answer under a one-item limit is refused the same way on both
   * transports. */
  one_item.items = 1u;
  CHECK(CONNECTION_EXECUTE(rows, connection, rows_terminal, &one_item,
                           &rows_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
  CHECK(rows_result == NULL);
  CHECK(type_bridge_execution_diagnostics_get_v1(*out_diagnostics, 0u,
                                                 &diagnostic) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT);
  CHECK(copy_stable_text(diagnostic.code, observation->refusal_code,
                         sizeof(observation->refusal_code)));
  CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  return 0;
}

/* The authored insert and typed count share one provider transaction. */
static int check_staged_write_then_typed_read(
    const type_bridge_schema_package_t *package,
    const query_connection_t *connection,
    type_bridge_execution_diagnostics_t **diagnostics) {
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_plan_builder_t *builder = NULL;
  fixture_robot_insert_t values = {0};
  fixture_robot_plan_t insert;
  fixture_robot_pending_t *insert_pending = NULL;
  fixture_query_session *session = NULL;
  fixture_robot_query_exact_binding *binding = NULL;
  fixture_robot_query_exact_one_selection *selection = NULL;
  fixture_query *query = NULL;
  fixture_query_count_terminal *terminal = NULL;
  type_bridge_pending_t *pending = NULL;
  type_bridge_query_result_t *result = NULL;
  uint64_t count = 0u;
  fixture_robot_handle_t robot;
  type_bridge_matched_plan_t deletion;
  type_bridge_matched_pending_t *deleted = NULL;
  values.robot_id = 27004;
  values.val_constrained = 10;
  CHECK(fixture_plan_open(NULL, &builder, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert(builder, &values, &insert) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_session_open(package, &session, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_query_exact_binding_open(session, &binding, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_query_exact_one_selection_open(binding, &selection, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_positional_1(session, fixture_robot_query_exact_one_selection_ref(selection), &query, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_by(fixture_robot_query_exact_binding_root(query, binding), &terminal, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK((connection->proxy != NULL
      ? type_bridge_proxy_connection_transaction(connection->proxy, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction, diagnostics)
      : type_bridge_database_transaction(connection->database, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction, diagnostics)) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_stage(transaction, insert, &insert_pending, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_staged_query_stage(transaction, (const type_bridge_query_terminal_t *)terminal,
      TYPE_BRIDGE_QUERY_TERMINAL_COUNT, NULL, NULL, &pending, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_pending_query_result(pending, &result, diagnostics) == TYPE_BRIDGE_STATUS_IN_USE);
  CHECK(result == NULL && *diagnostics == NULL);
  CHECK(fixture_query_count_terminal_close(&terminal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_query_exact_one_selection_close(&selection) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_query_exact_binding_close(&binding) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_session_close(&session) == TYPE_BRIDGE_STATUS_OK);
  type_bridge_plan_builder_free(&builder);
  CHECK(type_bridge_staged_transaction_commit(transaction, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  type_bridge_staged_transaction_close(&transaction);
  CHECK(type_bridge_pending_query_result(pending, &result, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_query_result_count(result, &count, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 1u);
  type_bridge_pending_free(&pending);
  fixture_robot_pending_free(&insert_pending);
  CHECK(type_bridge_query_result_close(&result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_plan_open(NULL, &builder, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_match(builder, 27004, &robot) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_delete(builder, robot, &deletion) == TYPE_BRIDGE_STATUS_OK);
  CHECK((connection->proxy != NULL
      ? type_bridge_proxy_connection_transaction(connection->proxy, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction, diagnostics)
      : type_bridge_database_transaction(connection->database, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction, diagnostics)) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_matched_stage(transaction, deletion, &deleted, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_staged_transaction_commit(transaction, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_matched_pending_free(&deleted);
  type_bridge_plan_builder_free(&builder);
  return 0;
}

static int check_proxy_connection_parity(
    const type_bridge_schema_package_t *package,
    const type_bridge_database_t *database, uint16_t remote_port,
    const fixture_query_rows_terminal *rows_terminal,
    const fixture_query_first_terminal *first_terminal,
    const fixture_query_rows_terminal *nickname_terminal,
    const fixture_query_page_terminal *page_terminal,
    const fixture_query_count_terminal *count_terminal,
    const fixture_query_exists_terminal *exists_terminal,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  char endpoint[64];
  type_bridge_proxy_connection_options_v1_t options;
  type_bridge_proxy_connection_t *proxy = NULL;
  query_connection_t configurations[2];
  connection_terminals_observation_t observations[2];
  size_t index;
  CHECK(snprintf(endpoint, sizeof(endpoint), "http://127.0.0.1:%u",
                 (unsigned)remote_port) > 0);
  memset(&options, 0, sizeof(options));
  options.struct_size = (uint32_t)sizeof(options);
  options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
  options.endpoint = view_of(endpoint);
  options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  CHECK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy,
                                             out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  configurations[0].name = "direct";
  configurations[0].database = database;
  configurations[0].proxy = NULL;
  configurations[1].name = "proxy";
  configurations[1].database = NULL;
  configurations[1].proxy = proxy;
  for (index = 0u; index < 2u; ++index) {
    CHECK(check_staged_write_then_typed_read(package, &configurations[index], out_diagnostics) == 0);
    if (observe_connection_terminals(
            &configurations[index], rows_terminal, first_terminal,
            nickname_terminal, page_terminal, count_terminal, exists_terminal,
            &observations[index], out_diagnostics) != 0) {
      fprintf(stderr, "connection parity failed under the %s configuration\n",
              configurations[index].name);
      (void)type_bridge_proxy_connection_close(&proxy);
      return 1;
    }
  }
  CHECK(type_bridge_proxy_connection_close(&proxy) == TYPE_BRIDGE_STATUS_OK);
  CHECK(proxy == NULL);
  CHECK(observations[0].rows.count == 2u && observations[0].count == 2u &&
        observations[0].exists == 1u);
  CHECK(memcmp(&observations[0].rows, &observations[1].rows,
               sizeof(observations[0].rows)) == 0);
  CHECK(memcmp(&observations[0].first, &observations[1].first,
               sizeof(observations[0].first)) == 0);
  CHECK(memcmp(&observations[0].nickname, &observations[1].nickname,
               sizeof(observations[0].nickname)) == 0);
  CHECK(observations[0].page_metadata.offset ==
            observations[1].page_metadata.offset &&
        observations[0].page_metadata.limit ==
            observations[1].page_metadata.limit &&
        observations[0].page_metadata.has_total ==
            observations[1].page_metadata.has_total &&
        observations[0].page_metadata.total ==
            observations[1].page_metadata.total);
  CHECK(strcmp(observations[0].page_key, observations[1].page_key) == 0);
  CHECK(observations[0].count == observations[1].count);
  CHECK(observations[0].exists == observations[1].exists);
  if (strcmp(observations[0].refusal_code, observations[1].refusal_code) !=
      0) {
    fprintf(stderr, "limit refusal differs: direct=%s proxy=%s\n",
            observations[0].refusal_code, observations[1].refusal_code);
    return 1;
  }
  puts("05.4 one program under direct and built-in proxy connections: passed");
  return 0;
}

static int person_identifier_predicate(
    const type_bridge_schema_package_t *package,
    const fixture_person_query_exact_binding *binding, const char *key,
    fixture_query_predicate **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_person_identifier_query_field *field = NULL;
  fixture_identifier *value = NULL;
  CHECK(fixture_person_identifier_query_field_from_exact(binding, &field, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_open(package, view_of(key), &value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_compare_value(field, TYPE_BRIDGE_QUERY_COMPARE_EQUAL, value, out_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_close(&field) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int person_identifier_scope(
    const type_bridge_schema_package_t *package,
    const fixture_person_query_exact_binding *binding,
    fixture_query_predicate **out_predicate,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_query_predicate *ada = NULL;
  fixture_query_predicate *dana = NULL;
  CHECK(person_identifier_predicate(package, binding, "query-ada", &ada, out_diagnostics) == 0);
  CHECK(person_identifier_predicate(package, binding, "query-dana", &dana, out_diagnostics) == 0);
  CHECK(fixture_query_predicate_or(ada, dana, out_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&dana) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&ada) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int run_typed_query_function_and_remote(
    const type_bridge_schema_package_t *package,
    const type_bridge_database_t *database,
    type_bridge_byte_view_t ada_iid, type_bridge_byte_view_t dana_iid,
    type_bridge_byte_view_t membership_iid,
    type_bridge_byte_view_t network_link_iid,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_iid_t *iid_argument = NULL;
  type_bridge_iid_t *iid_ada = NULL;
  type_bridge_iid_t *iid_dana = NULL;
  const int64_t minimum_number = 30;
  const int64_t threshold_number = 40;
  const type_bridge_query_comparison_t threshold_comparison =
      TYPE_BRIDGE_QUERY_COMPARE_GE;
  const uint16_t remote_port = required_remote_port();
  fixture_query_session *session = NULL;
  fixture_person_query_exact_binding *person_binding = NULL;
  fixture_person_identifier_query_field *identifier_field = NULL;
  fixture_person_nickname_query_field *nickname_field = NULL;
  fixture_person_score_query_field *score_field = NULL;
  fixture_person_query_exact_one_selection *selection = NULL;
  fixture_qualifying_score *function = NULL;
  fixture_qualifying_score_query_call *call = NULL;
  fixture_query_function_integer_input *minimum_input = NULL;
  fixture_query_predicate *predicate = NULL;
  fixture_query_predicate *iid_predicate = NULL;
  fixture_query_predicate *people_scope = NULL;
  fixture_query_predicate *filtered_predicate = NULL;
  fixture_query_predicate *threshold_predicate = NULL;
  fixture_query_predicate *dana_predicate = NULL;
  fixture_query_predicate *nickname_present = NULL;
  fixture_query_predicate *nickname_scoped_predicate = NULL;
  fixture_query_predicate *score_present = NULL;
  fixture_query_predicate *owner_iid_predicate = NULL;
  fixture_query *query = NULL;
  fixture_query *filtered = NULL;
  fixture_query *sdk_query = NULL;
  fixture_query *dana_query = NULL;
  fixture_query *nickname_query = NULL;
  fixture_query_rows_terminal *terminal = NULL;
  fixture_query_rows_terminal *one_terminal = NULL;
  fixture_query_first_terminal *first_terminal = NULL;
  fixture_query_rows_terminal *rows_terminal = NULL;
  fixture_query_rows_terminal *nickname_terminal = NULL;
  fixture_query_page_terminal *page_terminal = NULL;
  fixture_query_count_terminal *count_terminal = NULL;
  fixture_query_exists_terminal *exists_terminal = NULL;
  fixture_query_rows_result *direct_result = NULL;
  fixture_query_rows_result *remote_result = NULL;
  fixture_query_rows_result *one_result = NULL;
  fixture_query_rows_result *first_result = NULL;
  fixture_query_rows_result *rows_result = NULL;
  fixture_query_rows_result *nickname_result = NULL;
  fixture_query_rows_result *read_rows_result = NULL;
  fixture_query_page_result *page_result = NULL;
  fixture_query_count_result *count_result = NULL;
  fixture_query_exists_result *exists_result = NULL;
  fixture_query_remote_context *remote_context = NULL;
  fixture_query_rows_remote_pending *pending = NULL;
  fixture_query_rows_remote_claim *claim = NULL;
  fixture_score *minimum = NULL;
  fixture_score *threshold = NULL;
  fixture_query_order *identifier_order = NULL;
  const fixture_query_order *orders[1];
  const type_bridge_iid_t *sdk_iids[2] = {checked_iid(ada_iid, &iid_ada), checked_iid(dana_iid, &iid_dana)};
  const char *const expected_rows[2] = {"query-ada", "query-dana"};
  const char *const expected_dana[1] = {"query-dana"};
  const char *const expected_ada[1] = {"query-ada"};
  caller_http_body_t advertisement = {NULL, 0u};
  caller_http_body_t response = {NULL, 0u};
  type_bridge_byte_view_t request = {NULL, 0u};
  const type_bridge_query_execution_limits_v1_t current_defaults =
      TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  /* Replay the frozen 30 s policy explicitly; the current default is 60 s. */
  type_bridge_query_execution_limits_v1_t limits = {
      .struct_size = (uint32_t)sizeof(type_bridge_query_execution_limits_v1_t),
      .version = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_VERSION,
      .timeout_milliseconds = 30000u,
      .items = 65536u,
      .bytes = 33554432u,
      .graph_nodes = 65536u,
      .attribute_values = 65536u,
      .collection_members = 65536u,
      .role_players = 65536u,
      .statements = 3u,
  };
  fixture_qualifying_score_query_arguments_v1_t arguments = {0};
  size_t response_limit = 0u;
  size_t remote_exchange_count = 0u;
  size_t remote_one_exchange_count = 0u;
  size_t zero_limit_dimension_count = 0u;
  size_t plus_one_limit_dimension_count = 0u;
  size_t past_maximum_refusal_count = 0u;
  uint64_t count_value = 0u;
  uint64_t direct_terminal_count = 0u;
  uint64_t remote_terminal_count = 0u;
  uint8_t exists_value = 0u;
  uint8_t direct_terminal_exists = 0u;
  uint8_t remote_terminal_exists = 0u;
  type_bridge_query_page_metadata_v1_t page_metadata = {0};
  type_bridge_query_page_metadata_v1_t direct_page_metadata = {0};
  type_bridge_query_page_metadata_v1_t remote_page_metadata = {0};
  type_bridge_read_transaction_t *read_transaction = NULL;
  sdk_person_rows_observation_t direct_model_rows = {0};
  sdk_person_rows_observation_t remote_model_rows = {0};
  sdk_person_rows_observation_t direct_owner_rows = {0};
  sdk_person_rows_observation_t remote_owner_rows = {0};
  sdk_person_rows_observation_t direct_and_rows = {0};
  sdk_person_rows_observation_t remote_and_rows = {0};
  sdk_person_rows_observation_t direct_scalar_rows = {0};
  sdk_person_rows_observation_t remote_scalar_rows = {0};
  sdk_person_rows_observation_t direct_function_rows = {0};
  sdk_person_rows_observation_t remote_function_rows = {0};
  sdk_person_rows_observation_t direct_nested_function_rows = {0};
  sdk_person_rows_observation_t remote_nested_function_rows = {0};
  sdk_person_rows_observation_t direct_sdk_rows = {0};
  sdk_person_rows_observation_t remote_sdk_rows = {0};
  sdk_person_rows_observation_t direct_nickname_rows = {0};
  sdk_person_rows_observation_t remote_nickname_rows = {0};
  sdk_person_rows_observation_t direct_first_rows = {0};
  sdk_person_rows_observation_t remote_first_rows = {0};
  sdk_person_rows_observation_t direct_one_rows = {0};
  sdk_person_rows_observation_t remote_one_rows = {0};
  sdk_person_rows_observation_t direct_page_rows = {0};
  sdk_person_rows_observation_t remote_page_rows = {0};
  sdk_reducer_observation_t direct_reducers = {0};
  sdk_reducer_observation_t remote_reducers = {0};
  sdk_resource_limit_observation_t resource_limit_observation = {0};
  sdk_topology_observation_t direct_topology = {0};
  sdk_topology_observation_t remote_topology = {0};
  int remote_representative_zero_limit = 0;
  int remote_plus_one_kept_all = 0;
  char direct_membership_member_key[64] = {0};
  char remote_membership_member_key[64] = {0};
  char direct_topology_source_key[64] = {0};
  char direct_topology_target_key[64] = {0};
  char remote_topology_source_key[64] = {0};
  char remote_topology_target_key[64] = {0};

  (void)network_link_iid;

  CHECK(current_defaults.timeout_milliseconds == 60000u);
  CHECK(remote_port != 0u);
  CHECK(fixture_query_session_open(package, &session, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_binding_open(
            session, &person_binding, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score_query_field_from_exact(
            person_binding, &score_field, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_from_exact(
            person_binding, &identifier_field, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_nickname_query_field_from_exact(
            person_binding, &nickname_field, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_nickname_query_field_presence(
            nickname_field, 1u, &nickname_present, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score_query_field_presence(
            score_field, 1u, &score_present, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_order(
            identifier_field, TYPE_BRIDGE_QUERY_SORT_ASCENDING,
            &identifier_order,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  orders[0] = identifier_order;
  CHECK(fixture_person_query_exact_one_selection_open(
            person_binding, &selection, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_open(package, minimum_number, &minimum,
                           out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_query_function_input_open(
            session, minimum, &minimum_input, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_qualifying_score_query_open(session, &function,
                                             out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  arguments.header.struct_size = sizeof(arguments);
  arguments.header.version = TYPE_BRIDGE_QUERY_DESCRIPTOR_VERSION;
  arguments.argument_person =
      fixture_person_query_function_argument_v1_t_from_person_exact(
          person_binding);
  arguments.argument_minimum =
      fixture_query_function_integer_argument_from_input(minimum_input);
  CHECK(fixture_qualifying_score_query_call_open(
            function, &arguments, &call, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_qualifying_score_query_call_ge_field(
            call,
            fixture_person_score_query_field_function_field(score_field),
            &predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_binding_iid_in(
            person_binding, sdk_iids, 2u, &iid_predicate,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(person_identifier_scope(package, person_binding, &people_scope, out_diagnostics) == 0);
  CHECK(fixture_query_predicate_and(
            people_scope, predicate, &filtered_predicate,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_positional_1(
            session,
            fixture_person_query_exact_one_selection_ref(selection), &query,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_and(
            nickname_present, people_scope, &nickname_scoped_predicate,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_where(query, nickname_scoped_predicate,
                            &nickname_query, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows(nickname_query, orders, 1u, 0u, 2u,
                           &nickname_terminal, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_where(query, filtered_predicate, &filtered,
                            out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows(filtered, orders, 1u, 0u, 2u, &terminal,
                           out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_database_query_execute_rows(
            database, terminal, NULL, NULL, &direct_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_result(direct_result, 2u, minimum_number,
                          out_diagnostics) == 0);
  CHECK(observe_person_rows(direct_result, &direct_function_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_database_query_execute_rows(
            database, nickname_terminal, NULL, NULL, &nickname_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_identifiers(nickname_result, expected_ada, 1u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(nickname_result, &direct_nickname_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&nickname_result) ==
        TYPE_BRIDGE_STATUS_OK);
  puts("C18 direct typed query and G02 schema function: passed");

  CHECK(fixture_score_open(package, threshold_number, &threshold,
                           out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score_query_field_compare_value(
            score_field, threshold_comparison, threshold, &threshold_predicate,
            out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(person_identifier_predicate(package, person_binding, "query-dana", &dana_predicate, out_diagnostics) == 0);
  CHECK(fixture_query_predicate_and(score_present, people_scope,
                                    &owner_iid_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_where(query, people_scope, &sdk_query,
                            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_where(query, dana_predicate, &dana_query,
                            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_one(dana_query, NULL, 0u, &one_terminal,
                          out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_first(sdk_query, orders, 1u, &first_terminal,
                            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows(sdk_query, orders, 1u, 0u, 2u,
                           &rows_terminal, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  {
    fixture_query_root_v1_t root =
        fixture_person_query_exact_binding_root(sdk_query,
                                                person_binding);
    CHECK(fixture_query_page_by(root, orders, 1u, 0u, 1u, 1u, &page_terminal,
                             out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_by(root, &count_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_exists_by(root, &exists_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_database_query_execute_rows(
            database, one_terminal, NULL, NULL, &one_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_identifiers(one_result, expected_dana, 1u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(one_result, &direct_one_rows, out_diagnostics) ==
        0);
  CHECK(fixture_database_query_execute_first(
            database, first_terminal, NULL, NULL, &first_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_identifiers(first_result, expected_ada, 1u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(first_result, &direct_first_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_database_query_execute_rows(
            database, rows_terminal, NULL, NULL, &rows_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_identifiers(rows_result, expected_rows, 2u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(rows_result, &direct_sdk_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_database_query_execute_page(
            database, page_terminal, NULL, NULL, &page_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_page_metadata(page_result, &page_metadata,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(page_metadata.offset == 0u && page_metadata.limit == 1u &&
        page_metadata.has_total == 1u && page_metadata.total == 2u);
  direct_page_metadata = page_metadata;
  {
    fixture_person_query_exact_one_result_slot_v1_t page_slot =
        fixture_person_query_exact_one_result_slot_v1_t_page(page_result, 0u);
    fixture_person *page_person = NULL;
    CHECK(fixture_person_query_exact_one_at(page_slot, 0u, &page_person,
                                            out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_query_person_identifier(page_person, "query-ada",
                                        out_diagnostics) == 0);
    CHECK(read_query_person_identifier(page_person, direct_page_rows.keys[0],
                                       sizeof(direct_page_rows.keys[0]),
                                       out_diagnostics) == 0);
    CHECK(read_query_person_score(page_person, &direct_page_rows.scores[0],
                                  out_diagnostics) == 0);
    direct_page_rows.count = 1u;
    CHECK(fixture_person_close(&page_person) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_database_query_execute_count(
            database, count_terminal, NULL, NULL, &count_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_result_value(count_result, &count_value,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count_value == 2u);
  direct_terminal_count = count_value;
  CHECK(fixture_database_query_execute_exists(
            database, exists_terminal, NULL, NULL, &exists_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_result_value(exists_result, &exists_value,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(exists_value == 1u);
  direct_terminal_exists = exists_value;
  puts("C13/C15/C18/C19 direct one/first/rows/page/count/exists: passed");
  {
    /* Rootless count/exists are count_by/exists_by on the one selected root. */
    static const char *const names[] = {"count",  "count_by", "exists",
                                        "exists_by", "first", "one",
                                        "page_by", "rows"};
    static sdk_explanation_t explained[8];
    type_bridge_canonical_bytes_t *bytes = NULL;
    CHECK(read_explanation(fixture_database_query_explain_count(
                               database, count_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[0]));
    memcpy(explained[1], explained[0], sizeof(explained[0]));
    CHECK(read_explanation(fixture_database_query_explain_exists(
                               database, exists_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[2]));
    memcpy(explained[3], explained[2], sizeof(explained[2]));
    CHECK(read_explanation(fixture_database_query_explain_first(
                               database, first_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[4]));
    CHECK(read_explanation(fixture_database_query_explain_rows(
                               database, one_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[5]));
    CHECK(read_explanation(fixture_database_query_explain_page(
                               database, page_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[6]));
    CHECK(read_explanation(fixture_database_query_explain_rows(
                               database, rows_terminal, NULL, NULL, &bytes,
                               out_diagnostics),
                           &bytes, explained[7]));
    CHECK(emit_explanations("terminal_explanations", 8u, names, explained));
  }
  CHECK(fixture_query_count_result_close(&count_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_result_close(&exists_result) ==
        TYPE_BRIDGE_STATUS_OK);

  CHECK(type_bridge_read_transaction_open(database, NULL,  NULL, &read_transaction,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_read_transaction_query_execute_rows(
            read_transaction, rows_terminal, NULL, NULL,
            &read_rows_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(check_rows_identifiers(read_rows_result, expected_rows, 2u,
                               out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&read_rows_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_read_transaction_query_execute_count(
            read_transaction, count_terminal, NULL, NULL, &count_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_result_value(count_result, &count_value,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count_value == 2u);
  CHECK(fixture_query_count_result_close(&count_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_read_transaction_query_execute_exists(
            read_transaction, exists_terminal, NULL, NULL, &exists_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_result_value(exists_result, &exists_value,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(exists_value == 1u);
  CHECK(fixture_query_exists_result_close(&exists_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_read_transaction_close(&read_transaction,
                                           out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  puts("C19 borrowed read transaction query reuse: passed");
  CHECK(fixture_query_page_result_close(&page_result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&rows_result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&first_result) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&one_result) == TYPE_BRIDGE_STATUS_OK);

  CHECK(caller_http_exchange(remote_port, "GET", "/v3/capabilities", NULL,
                             0u, 1024u * 1024u, &advertisement));
  CHECK(fixture_query_remote_context_open(
            package,
            (type_bridge_byte_view_t){advertisement.data,
                                      advertisement.length},
            NULL, &remote_context, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  if (getenv("TYPE_BRIDGE_SDK_PLAN_WITNESS") != NULL) {
    size_t index;
    const char *profile = getenv("TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE");
    const char *const names[4] = {"query-ada", "query-dana", "query-membership", "query-link"};
    const type_bridge_byte_view_t ids[4] = {ada_iid, dana_iid, membership_iid, network_link_iid};
    plan_witness = fopen(getenv("TYPE_BRIDGE_SDK_PLAN_WITNESS"), "wx");
    CHECK(plan_witness != NULL);
    plan_advertisement = malloc(advertisement.length * 2u + 1u);
    CHECK(plan_advertisement != NULL);
    for (index = 0u; index < advertisement.length; ++index)
      snprintf(plan_advertisement + index * 2u, 3u, "%02x", advertisement.data[index]);
    fprintf(plan_witness, "{\"format\":\"typebridge.sdk-plan-witness/v1\","
        "\"suite\":\"queries\",\"binding\":\"c\",\"semantic_profile\":\"%s\",\"records\":{",
        profile == NULL ? "typedb-3.13.6/v1" : profile);
    for (index = 0u; index < 4u; ++index)
      fprintf(plan_witness, "%s\"%s\":[\"%.*s\"]", index ? "," : "", names[index],
              (int)ids[index].length, (const char *)ids[index].data);
    fputs("},\"calls\":{", plan_witness);
  }
  free(advertisement.data);
  advertisement.data = NULL;
  advertisement.length = 0u;
  CHECK(fixture_query_remote_prepare_rows(
            remote_context, terminal, NULL, &pending, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_pending_request_bytes(pending, &request) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(request.data != NULL && request.length != 0u);
  CHECK(fixture_query_rows_remote_pending_response_snapshot_limit(
            pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
  CHECK(response_limit != 0u);
  witness_mark("schema_function.simple");
  /* Exactly one caller-owned terminal request/response exchange. */
  CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged", request.data,
                             request.length, response_limit, &response));
  ++remote_exchange_count;
  witness_stop();
  CHECK(fixture_query_rows_remote_pending_claim(
            pending, NULL, &claim, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_pending_close(&pending) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_claim_decode(
            claim, NULL,
            (type_bridge_byte_view_t){response.data, response.length},
            &remote_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  free(response.data);
  response.data = NULL;
  response.length = 0u;
  CHECK(check_rows_result(remote_result, 2u, minimum_number,
                          out_diagnostics) == 0);
  CHECK(observe_person_rows(remote_result, &remote_function_rows,
                            out_diagnostics) == 0);
  puts("C22 caller-transport remote hydrated rows: passed");

  CHECK(fixture_query_rows_remote_claim_close(&claim) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&remote_result) ==
        TYPE_BRIDGE_STATUS_OK);

#define RUN_REMOTE_QUERY(family, terminal_value, out_result_value)              \
  do {                                                                          \
    witness_mark(witness_terminal_name(#terminal_value));                       \
    fixture_query_##family##_remote_pending *round_pending = NULL;              \
    fixture_query_##family##_remote_claim *round_claim = NULL;                  \
    request.data = NULL;                                                        \
    request.length = 0u;                                                        \
    response_limit = 0u;                                                        \
    CHECK(fixture_query_remote_prepare_##family(                                \
              remote_context, terminal_value, NULL, &round_pending,             \
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);                       \
    CHECK(fixture_query_##family##_remote_pending_request_bytes(                \
              round_pending, &request) == TYPE_BRIDGE_STATUS_OK);               \
    CHECK(request.data != NULL && request.length != 0u);                         \
    CHECK(fixture_query_##family##_remote_pending_response_snapshot_limit(      \
              round_pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);         \
    CHECK(response_limit != 0u);                                                 \
    CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged",             \
                               request.data, request.length, response_limit,     \
                               &response));                                      \
    ++remote_exchange_count;                                                     \
    CHECK(fixture_query_##family##_remote_pending_claim(                        \
              round_pending, NULL, &round_claim, out_diagnostics) ==            \
          TYPE_BRIDGE_STATUS_OK);                                                \
    CHECK(fixture_query_##family##_remote_pending_close(&round_pending) ==       \
          TYPE_BRIDGE_STATUS_OK);                                                \
    CHECK(fixture_query_##family##_remote_claim_decode(                         \
              round_claim, NULL,                                                \
              (type_bridge_byte_view_t){response.data, response.length},         \
              &(out_result_value), out_diagnostics) == TYPE_BRIDGE_STATUS_OK);   \
    free(response.data);                                                         \
    response.data = NULL;                                                        \
    response.length = 0u;                                                        \
    CHECK(fixture_query_##family##_remote_claim_close(&round_claim) ==           \
          TYPE_BRIDGE_STATUS_OK);                                                \
    witness_stop();                                                             \
  } while (0)

  {
    const char *const names[5] = {"model_values_and_references.person", "owner_iid_set.owner_keys", "owner_iid_set.iid_set_keys", "scalar_boolean.and", "scalar_domain.rows"};
    size_t index;
    for (index = 0u; index < 5u; ++index) {
      fixture_query_predicate *extra_predicate = NULL;
      fixture_query_predicate *extra_conjunction = NULL;
      fixture_query_predicate *boolean_predicate = NULL;
      fixture_person_val_bool_query_field *boolean_field = NULL;
      fixture_val_bool *true_value = NULL;
      fixture_query *extra_query = NULL;
      fixture_query_rows_terminal *extra_terminal = NULL;
      fixture_query_rows_result *extra_result = NULL;
      sdk_person_rows_observation_t direct_extra = {0};
      sdk_person_rows_observation_t remote_extra = {0};
      if (index == 0u) {
        CHECK(person_identifier_predicate(package, person_binding, "query-ada", &extra_predicate, out_diagnostics) == 0);
      } else if (index == 1u) {
        CHECK(fixture_query_predicate_and(score_present, people_scope, &extra_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      } else if (index == 2u) {
        CHECK(fixture_person_query_exact_binding_iid_in(person_binding, sdk_iids, 2u, &extra_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      } else if (index == 3u) {
        CHECK(fixture_person_val_bool_query_field_from_exact(person_binding, &boolean_field, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_val_bool_open(package, 1u, &true_value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_person_val_bool_query_field_compare_value(boolean_field, TYPE_BRIDGE_QUERY_COMPARE_EQUAL, true_value, &boolean_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_query_predicate_and(threshold_predicate, boolean_predicate, &extra_conjunction, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_query_predicate_and(people_scope, extra_conjunction, &extra_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      } else {
        CHECK(fixture_query_predicate_and(people_scope, threshold_predicate, &extra_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      }
      CHECK(fixture_query_where(query, extra_predicate, &extra_query, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      if (index == 0u) {
        CHECK(fixture_query_one(extra_query, NULL, 0u, &extra_terminal, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      } else {
        CHECK(fixture_query_rows(extra_query, orders, 1u, 0u, 2u, &extra_terminal, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      }
      CHECK(fixture_database_query_execute_rows(database, extra_terminal, NULL, NULL, &extra_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(check_rows_identifiers(extra_result, index == 0u ? expected_ada : index < 3u ? expected_rows : expected_dana, index > 0u && index < 3u ? 2u : 1u, out_diagnostics) == 0);
      CHECK(observe_person_rows(extra_result, &direct_extra, out_diagnostics) == 0);
      CHECK(fixture_query_rows_result_close(&extra_result) == TYPE_BRIDGE_STATUS_OK);
      witness_mark(names[index]);
      RUN_REMOTE_QUERY(rows, extra_terminal, extra_result);
      CHECK(check_rows_identifiers(extra_result, index == 0u ? expected_ada : index < 3u ? expected_rows : expected_dana, index > 0u && index < 3u ? 2u : 1u, out_diagnostics) == 0);
      CHECK(observe_person_rows(extra_result, &remote_extra, out_diagnostics) == 0);
      CHECK(direct_extra.count == remote_extra.count);
      {
        size_t row;
        for (row = 0u; row < direct_extra.count; ++row)
          CHECK(strcmp(direct_extra.keys[row], remote_extra.keys[row]) == 0);
      }
      CHECK(fixture_query_rows_result_close(&extra_result) == TYPE_BRIDGE_STATUS_OK);
      if (index == 0u) { direct_model_rows = direct_extra; remote_model_rows = remote_extra; }
      if (index == 1u) { direct_owner_rows = direct_extra; remote_owner_rows = remote_extra; }
      if (index == 3u) { direct_and_rows = direct_extra; remote_and_rows = remote_extra; }
      if (index == 4u) { direct_scalar_rows = direct_extra; remote_scalar_rows = remote_extra; }
      CHECK(fixture_query_rows_terminal_close(&extra_terminal) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_close(&extra_query) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_predicate_close(&extra_predicate) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_predicate_close(&extra_conjunction) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_predicate_close(&boolean_predicate) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_val_bool_close(&true_value) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_person_val_bool_query_field_close(&boolean_field) == TYPE_BRIDGE_STATUS_OK);
    }
  }

  {
    const size_t before = remote_exchange_count;
    RUN_REMOTE_QUERY(rows, one_terminal, one_result);
    CHECK(remote_exchange_count == before + 1u);
    remote_one_exchange_count = remote_exchange_count - before;
    CHECK(check_rows_identifiers(one_result, expected_dana, 1u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(one_result, &remote_one_rows, out_diagnostics) ==
          0);
    CHECK(fixture_query_rows_result_close(&one_result) == TYPE_BRIDGE_STATUS_OK);
    puts("C21 caller-transport remote one terminal uses one exchange: passed");
  }
  RUN_REMOTE_QUERY(first, first_terminal, first_result);
  CHECK(check_rows_identifiers(first_result, expected_ada, 1u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(first_result, &remote_first_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&first_result) == TYPE_BRIDGE_STATUS_OK);
  RUN_REMOTE_QUERY(rows, rows_terminal, rows_result);
  CHECK(check_rows_identifiers(rows_result, expected_rows, 2u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(rows_result, &remote_sdk_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&rows_result) == TYPE_BRIDGE_STATUS_OK);
  RUN_REMOTE_QUERY(page, page_terminal, page_result);
  CHECK(fixture_query_page_metadata(page_result, &page_metadata,
                                    out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(page_metadata.offset == 0u && page_metadata.limit == 1u &&
        page_metadata.has_total == 1u && page_metadata.total == 2u);
  remote_page_metadata = page_metadata;
  {
    fixture_person_query_exact_one_result_slot_v1_t page_slot =
        fixture_person_query_exact_one_result_slot_v1_t_page(page_result, 0u);
    fixture_person *page_person = NULL;
    CHECK(fixture_person_query_exact_one_at(page_slot, 0u, &page_person,
                                            out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_query_person_identifier(page_person, "query-ada",
                                        out_diagnostics) == 0);
    CHECK(read_query_person_identifier(page_person, remote_page_rows.keys[0],
                                       sizeof(remote_page_rows.keys[0]),
                                       out_diagnostics) == 0);
    CHECK(read_query_person_score(page_person, &remote_page_rows.scores[0],
                                  out_diagnostics) == 0);
    remote_page_rows.count = 1u;
    CHECK(fixture_person_close(&page_person) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_query_page_result_close(&page_result) == TYPE_BRIDGE_STATUS_OK);
  RUN_REMOTE_QUERY(count, count_terminal, count_result);
  CHECK(fixture_query_count_result_value(count_result, &count_value,
                                         out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count_value == 2u);
  remote_terminal_count = count_value;
  CHECK(fixture_query_count_result_close(&count_result) ==
        TYPE_BRIDGE_STATUS_OK);
  RUN_REMOTE_QUERY(exists, exists_terminal, exists_result);
  CHECK(fixture_query_exists_result_value(exists_result, &exists_value,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(exists_value == 1u);
  remote_terminal_exists = exists_value;
  CHECK(fixture_query_exists_result_close(&exists_result) ==
        TYPE_BRIDGE_STATUS_OK);
  RUN_REMOTE_QUERY(rows, nickname_terminal, nickname_result);
  CHECK(check_rows_identifiers(nickname_result, expected_ada, 1u,
                               out_diagnostics) == 0);
  CHECK(observe_person_rows(nickname_result, &remote_nickname_rows,
                            out_diagnostics) == 0);
  CHECK(fixture_query_rows_result_close(&nickname_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(emit_model_values_observation("direct_runtime",
                                      &direct_model_rows));
  CHECK(emit_model_values_observation("remote_runtime",
                                      &remote_model_rows));
  CHECK(emit_owner_iid_observation("direct_runtime", &direct_owner_rows,
                                   &direct_nickname_rows));
  CHECK(emit_owner_iid_observation("remote_runtime", &remote_owner_rows,
                                   &remote_nickname_rows));
  CHECK(emit_terminals_observation(
      "direct_runtime", direct_terminal_count, direct_terminal_exists,
      direct_first_rows.keys[0],
      direct_one_rows.keys[0], &direct_page_rows, &direct_sdk_rows,
      direct_page_metadata.offset, direct_page_metadata.limit,
      direct_page_metadata.total));
  CHECK(emit_terminals_observation(
      "remote_runtime", remote_terminal_count, remote_terminal_exists,
      remote_first_rows.keys[0],
      remote_one_rows.keys[0], &remote_page_rows, &remote_sdk_rows,
      remote_page_metadata.offset, remote_page_metadata.limit,
      remote_page_metadata.total));
  CHECK(check_proxy_connection_parity(
            package, database, remote_port, rows_terminal, first_terminal,
            nickname_terminal, page_terminal, count_terminal, exists_terminal,
            out_diagnostics) == 0);
  CHECK(emit_observationf(
      "remote_one_exchange", "remote_runtime",
      "{\"exchange_count\":%zu,\"terminal\":\"one\"}",
      remote_one_exchange_count));
  puts("C13 owner/IID-set predicates direct/remote: passed");
  puts("C19 ordered/windowed terminal parity direct/remote: passed");
  puts("C28 scalar-domain comparison direct/remote: passed");

  {
    fixture_qualifying_score_query_arguments_v1_t nested_arguments = {0};
    fixture_qualifying_score_query_call *nested_call = NULL;
    fixture_query_predicate *nested_predicate = NULL;
    fixture_query_predicate *nested_filtered_predicate = NULL;
    fixture_query *nested_query = NULL;
    fixture_query_rows_terminal *nested_terminal = NULL;
    fixture_query_rows_result *nested_result = NULL;

    nested_arguments.header.struct_size = sizeof(nested_arguments);
    nested_arguments.header.version = TYPE_BRIDGE_QUERY_DESCRIPTOR_VERSION;
    nested_arguments.argument_person =
        fixture_person_query_function_argument_v1_t_from_person_exact(
            person_binding);
    nested_arguments.argument_minimum =
        fixture_query_function_integer_argument_from_call(
            fixture_qualifying_score_query_call_ref(call));
    CHECK(fixture_qualifying_score_query_call_open(
              function, &nested_arguments, &nested_call, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_qualifying_score_query_call_ge_field(
              nested_call,
              fixture_person_score_query_field_function_field(score_field),
              &nested_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              people_scope, nested_predicate, &nested_filtered_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(query, nested_filtered_predicate, &nested_query,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(nested_query, orders, 1u, 0u, 2u,
                             &nested_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, nested_terminal, NULL, NULL, &nested_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_rows_result(nested_result, 2u, minimum_number,
                            out_diagnostics) == 0);
    CHECK(observe_person_rows(nested_result, &direct_nested_function_rows,
                              out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&nested_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, nested_terminal, nested_result);
    CHECK(check_rows_result(nested_result, 2u, minimum_number,
                            out_diagnostics) == 0);
    CHECK(observe_person_rows(nested_result, &remote_nested_function_rows,
                              out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&nested_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_schema_function_observation(
        "direct_runtime", minimum_number, &direct_function_rows,
        &direct_nested_function_rows));
    CHECK(emit_schema_function_observation(
        "remote_runtime", minimum_number, &remote_function_rows,
        &remote_nested_function_rows));
    puts("G02 nested schema-function call direct/remote: passed");

    CHECK(fixture_query_rows_terminal_close(&nested_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&nested_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&nested_filtered_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&nested_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_qualifying_score_query_call_close(&nested_call) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_query_count_remote_pending *count_pending = NULL;
    fixture_query_count_remote_claim *count_claim = NULL;
    fixture_query_rows_result *wrong_rows_result = NULL;
    fixture_query_count_result *reused_count_result = NULL;

    CHECK(fixture_query_remote_prepare_count(
              remote_context, count_terminal, NULL, &count_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_request_bytes(
              count_pending, &request) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_response_snapshot_limit(
              count_pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
    CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged",
                               request.data, request.length, response_limit,
                               &response));
    ++remote_exchange_count;
    CHECK(fixture_query_count_remote_pending_claim(
              count_pending, NULL, &count_claim, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_close(&count_pending) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_claim_decode(
              (const fixture_query_rows_remote_claim *)count_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &wrong_rows_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(wrong_rows_result == NULL);
    CHECK(execution_code_is(*out_diagnostics,
                            "c_query_nominal_contract_mismatch"));
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_decode(
              count_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &reused_count_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_result_value(reused_count_result, &count_value,
                                           out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count_value == 2u);
    free(response.data);
    response.data = NULL;
    response.length = 0u;
    CHECK(fixture_query_count_result_close(&reused_count_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_close(&count_claim) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("C23 remote wrong-family cast rejected and claim reusable: passed");
  }

  {
    fixture_query_rows_terminal *not_unique_terminal = NULL;
    fixture_query_rows_result *not_unique_result = NULL;
    fixture_query_rows_remote_pending *failure_pending = NULL;
    fixture_query_rows_remote_claim *failure_claim = NULL;
    sdk_not_unique_observation_t direct_not_unique = {0};
    sdk_not_unique_observation_t remote_not_unique = {0};

    CHECK(fixture_query_one(sdk_query, NULL, 0u,
                            &not_unique_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, not_unique_terminal, NULL, NULL,
              &not_unique_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(not_unique_result == NULL);
    CHECK(check_not_unique_diagnostic(*out_diagnostics,
                                      &direct_not_unique) == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    witness_mark("structured_query_diagnostic.one");
    CHECK(fixture_query_remote_prepare_rows(
              remote_context, not_unique_terminal, NULL, &failure_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_pending_request_bytes(
              failure_pending, &request) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_pending_response_snapshot_limit(
              failure_pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
    CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged", request.data,
                               request.length, response_limit, &response));
    ++remote_exchange_count;
    witness_stop();
    CHECK(fixture_query_rows_remote_pending_claim(
              failure_pending, NULL, &failure_claim, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_pending_close(&failure_pending) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_claim_decode(
              failure_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &not_unique_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(not_unique_result == NULL);
    CHECK(check_not_unique_diagnostic(*out_diagnostics,
                                      &remote_not_unique) == 0);
    CHECK(memcmp(&direct_not_unique, &remote_not_unique,
                 sizeof(direct_not_unique)) == 0);
    CHECK(emit_structured_query_diagnostic_observation(&direct_not_unique));
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_remote_claim_decode(
              failure_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &not_unique_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
    CHECK(not_unique_result == NULL);
    CHECK(execution_code_is(*out_diagnostics,
                            "c_query_remote_claim_consumed"));
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    free(response.data);
    response.data = NULL;
    response.length = 0u;
    CHECK(fixture_query_rows_remote_claim_close(&failure_claim) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&not_unique_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("C23 structured cardinality failure direct/remote and one-shot claim: passed");
  }

  {
    type_bridge_cancellation_t *cancellation = NULL;
    fixture_query_rows_result *rejected_result = NULL;
    fixture_query_page_result *rejected_page_result = NULL;
    fixture_query_rows_remote_pending *rejected_pending = NULL;
    fixture_query_remote_context *zero_context = NULL;
    fixture_query_remote_context *clamped_context = NULL;
    fixture_query_count_result *clamped_direct = NULL;
    fixture_query_count_result *clamped_remote = NULL;
    fixture_query_count_remote_pending *clamped_pending = NULL;
    fixture_query_count_remote_claim *clamped_claim = NULL;
    type_bridge_query_execution_limits_v1_t zero_limits[6];
    type_bridge_query_execution_limits_v1_t zero_remote_limits =
        TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
    type_bridge_query_execution_limits_v1_t plus_one_limits[8];
    type_bridge_query_execution_limits_v1_t clamped_limits =
        TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
    size_t limit_index;

    CHECK(limits.timeout_milliseconds == 30000u &&
          limits.items == TYPE_BRIDGE_QUERY_DEFAULT_ITEMS &&
          limits.bytes == TYPE_BRIDGE_QUERY_DEFAULT_BYTES &&
          limits.graph_nodes == TYPE_BRIDGE_QUERY_DEFAULT_GRAPH_NODES &&
          limits.attribute_values ==
              TYPE_BRIDGE_QUERY_DEFAULT_ATTRIBUTE_VALUES &&
          limits.collection_members ==
              TYPE_BRIDGE_QUERY_DEFAULT_COLLECTION_MEMBERS &&
          limits.role_players == TYPE_BRIDGE_QUERY_DEFAULT_ROLE_PLAYERS &&
          limits.statements == TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS);
    for (limit_index = 0u; limit_index < 6u; ++limit_index) {
      zero_limits[limit_index] = limits;
    }
    zero_limits[0].timeout_milliseconds = 0u;
    zero_limits[1].items = 0u;
    zero_limits[2].bytes = 0u;
    zero_limits[3].graph_nodes = 0u;
    zero_limits[4].attribute_values = 0u;
    zero_limits[5].statements = 0u;
    /* Zero timeout is unbounded; zero resource counters still refuse. */
    CHECK(fixture_database_query_execute_rows(
              database, rows_terminal, &zero_limits[0], NULL,
              &rejected_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(rejected_result != NULL && *out_diagnostics == NULL);
    CHECK(check_rows_identifiers(rejected_result, expected_rows, 2u,
                                 out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&rejected_result) == TYPE_BRIDGE_STATUS_OK);
    ++zero_limit_dimension_count;
    for (limit_index = 1u; limit_index < 6u; ++limit_index) {
      CHECK(fixture_database_query_execute_rows(
                database, rows_terminal, &zero_limits[limit_index], NULL,
                &rejected_result, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
      CHECK(rejected_result == NULL);
      CHECK(check_structured_execution_diagnostic(
                *out_diagnostics,
                TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT,
                NULL) ==
            0);
      CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      ++zero_limit_dimension_count;
    }
    {
      type_bridge_query_execution_limits_v1_t collection_limits = limits;
      collection_limits.collection_members = 0u;
      CHECK(fixture_database_query_execute_page(
                database, page_terminal, &collection_limits, NULL,
                &rejected_page_result, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
      CHECK(rejected_page_result == NULL);
      CHECK(check_structured_execution_diagnostic(
                *out_diagnostics,
                TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT, NULL) == 0);
      CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      ++zero_limit_dimension_count;
    }

    CHECK(type_bridge_cancellation_open(&cancellation) == TYPE_BRIDGE_STATUS_OK);
    CHECK(type_bridge_cancellation_request(cancellation) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, rows_terminal, NULL, cancellation,
              &rejected_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_CANCELLED);
    CHECK(rejected_result == NULL);
    CHECK(check_structured_execution_diagnostic(
              *out_diagnostics, TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CANCELLED,
              "provider_cancelled") == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_remote_prepare_rows(
              remote_context, rows_terminal, cancellation, &rejected_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_CANCELLED);
    CHECK(rejected_pending == NULL);
    CHECK(check_structured_execution_diagnostic(
              *out_diagnostics, TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CANCELLED,
              "provider_cancelled") == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(type_bridge_cancellation_close(&cancellation) ==
          TYPE_BRIDGE_STATUS_OK);

    zero_remote_limits.timeout_milliseconds = 0;
    zero_remote_limits.items = 0u;
    CHECK(caller_http_exchange(remote_port, "GET", "/v3/capabilities", NULL,
                               0u, 1024u * 1024u, &advertisement));
    CHECK(fixture_query_remote_context_open(
              package,
              (type_bridge_byte_view_t){advertisement.data,
                                        advertisement.length},
              &zero_remote_limits, &zero_context, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    free(advertisement.data);
    advertisement.data = NULL;
    advertisement.length = 0u;
    CHECK(fixture_query_remote_prepare_rows(
              zero_context, rows_terminal, NULL, &rejected_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
    CHECK(rejected_pending == NULL);
    /* The staged envelope requires a positive item budget. This is a
     * whole-request admission refusal, so it has no model/field path. */
    {
      type_bridge_execution_diagnostic_view_v1_t zero_diagnostic = {0};
      size_t zero_diagnostic_count = 0u;
      CHECK(type_bridge_execution_diagnostics_count(
                *out_diagnostics, &zero_diagnostic_count) == TYPE_BRIDGE_STATUS_OK);
      CHECK(zero_diagnostic_count == 1u);
      CHECK(type_bridge_execution_diagnostics_get_v1(
                *out_diagnostics, 0u, &zero_diagnostic) == TYPE_BRIDGE_STATUS_OK);
      CHECK(zero_diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT);
      CHECK(zero_diagnostic.path_count == 0u);
      CHECK(execution_code_is(*out_diagnostics, "query_remote_limits"));
    }
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_remote_context_close(&zero_context) ==
          TYPE_BRIDGE_STATUS_OK);
    remote_representative_zero_limit = 1;

    for (limit_index = 0u; limit_index < 8u; ++limit_index) {
      plus_one_limits[limit_index] = limits;
    }
    plus_one_limits[0].timeout_milliseconds += 1u;
    plus_one_limits[1].items += 1u;
    plus_one_limits[2].bytes += 1u;
    plus_one_limits[3].graph_nodes += 1u;
    plus_one_limits[4].attribute_values += 1u;
    plus_one_limits[5].collection_members += 1u;
    plus_one_limits[6].role_players += 1u;
    plus_one_limits[7].statements = 4097u;
    /* Every dimension but the statement count may be raised past its
     * default and is kept as given. */
    for (limit_index = 0u; limit_index < 7u; ++limit_index) {
      CHECK(fixture_database_query_execute_count(
                database, count_terminal, &plus_one_limits[limit_index], NULL,
                &clamped_direct, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_count_result_value(clamped_direct, &count_value,
                                             out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(count_value == 2u);
      CHECK(fixture_query_count_result_close(&clamped_direct) ==
            TYPE_BRIDGE_STATUS_OK);
      ++plus_one_limit_dimension_count;
    }
    /* Durations beyond a day are valid; only statement count has this ceiling. */
    plus_one_limits[0].timeout_milliseconds = INT64_C(86400001);
    CHECK(fixture_database_query_execute_count(
              database, count_terminal, &plus_one_limits[0], NULL,
              &clamped_direct, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_result_value(clamped_direct, &count_value,
                                           out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(count_value == 2u);
    CHECK(fixture_query_count_result_close(&clamped_direct) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_count(
              database, count_terminal, &plus_one_limits[7], NULL,
              &clamped_direct, out_diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(clamped_direct == NULL);
    CHECK(execution_code_is(*out_diagnostics, "c_query_execution_limits_invalid"));
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    ++past_maximum_refusal_count;
    clamped_limits.timeout_milliseconds += 1u;
    clamped_limits.items += 1u;
    clamped_limits.bytes += 1u;
    clamped_limits.graph_nodes += 1u;
    clamped_limits.attribute_values += 1u;
    clamped_limits.collection_members += 1u;
    clamped_limits.role_players += 1u;
    CHECK(fixture_database_query_execute_count(
              database, count_terminal, &clamped_limits, NULL,
              &clamped_direct, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_result_value(clamped_direct, &count_value,
                                           out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count_value == 2u);
    CHECK(fixture_query_count_result_close(&clamped_direct) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(caller_http_exchange(remote_port, "GET", "/v3/capabilities", NULL,
                               0u, 1024u * 1024u, &advertisement));
    CHECK(fixture_query_remote_context_open(
              package,
              (type_bridge_byte_view_t){advertisement.data,
                                        advertisement.length},
              &clamped_limits, &clamped_context, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    free(advertisement.data);
    advertisement.data = NULL;
    advertisement.length = 0u;
    CHECK(fixture_query_remote_prepare_count(
              clamped_context, count_terminal, NULL, &clamped_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_request_bytes(
              clamped_pending, &request) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_response_snapshot_limit(
              clamped_pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
    CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged",
                               request.data, request.length, response_limit,
                               &response));
    ++remote_exchange_count;
    CHECK(fixture_query_count_remote_pending_claim(
              clamped_pending, NULL, &clamped_claim, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_close(&clamped_pending) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_decode(
              clamped_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &clamped_remote, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    free(response.data);
    response.data = NULL;
    response.length = 0u;
    CHECK(fixture_query_count_result_value(clamped_remote, &count_value,
                                           out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count_value == 2u);
    CHECK(fixture_query_count_result_close(&clamped_remote) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_close(&clamped_claim) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_remote_context_close(&clamped_context) ==
          TYPE_BRIDGE_STATUS_OK);
    remote_plus_one_kept_all = 1;
    CHECK(plus_one_limit_dimension_count == 7u);
    CHECK(past_maximum_refusal_count == 1u);
    puts("G05 pre-dispatch cancellation direct/remote: passed");
    puts("G06 raised limits kept, unsupported ones refused, remote limit: passed");
    puts("G08 live structured cancellation/resource diagnostics: passed");
  }

  {
    fixture_query *lineage = NULL;
    fixture_query *derived = NULL;
    fixture_query *sibling = NULL;
    fixture_query *session_probe = NULL;
    fixture_query *closed_query_attempt = NULL;
    fixture_query_rows_terminal *ancestor_terminal = NULL;
    fixture_query_rows_terminal *lifecycle_terminal = NULL;
    fixture_query_rows_result *ancestor_result = NULL;
    fixture_query_rows_result *lifecycle_result = NULL;
    fixture_query_count_remote_pending *closed_pending = NULL;
    fixture_query_count_remote_claim *closed_pending_claim = NULL;
    fixture_query_count_remote_pending *replay_pending = NULL;
    fixture_query_count_remote_claim *replay_claim = NULL;
    fixture_query_count_result *replay_result = NULL;
    fixture_query_count_result *replayed_result = NULL;
    const size_t exchanges_before_closed_pending = remote_exchange_count;
    size_t exchanges_before_closed_query = 0u;
    size_t post_close_query_io_count = 0u;
  sdk_query_lifecycle_observation_t lifecycle_observation = {0};

    CHECK(fixture_query_where(query, iid_predicate, &lineage,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(lineage, threshold_predicate, &derived,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(lineage, threshold_predicate, &sibling,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&derived) == TYPE_BRIDGE_STATUS_OK);
    CHECK(derived == NULL);
    CHECK(fixture_query_close(&derived) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(lineage, orders, 1u, 0u, 2u,
                             &ancestor_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, ancestor_terminal, NULL, NULL, &ancestor_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    lifecycle_observation.ancestor_usable_after_descendant_close = 1;
    CHECK(fixture_query_rows_terminal_close(&ancestor_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&lineage) == TYPE_BRIDGE_STATUS_OK);
    CHECK(lineage == NULL);
    lifecycle_observation.handle_invalidated = lineage == NULL;
    CHECK(fixture_query_close(&lineage) == TYPE_BRIDGE_STATUS_OK);
    lifecycle_observation.close_idempotent = 1;
    exchanges_before_closed_query = remote_exchange_count;
    CHECK(fixture_query_where(lineage, threshold_predicate,
                              &closed_query_attempt, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(closed_query_attempt == NULL && *out_diagnostics == NULL);
    post_close_query_io_count =
        remote_exchange_count - exchanges_before_closed_query;
    CHECK(post_close_query_io_count == 0u);
    lifecycle_observation.post_close_io_count = post_close_query_io_count;
    lifecycle_observation.post_close_rejected = closed_query_attempt == NULL;
    CHECK(check_rows_identifiers(ancestor_result, expected_rows, 2u,
                                 out_diagnostics) == 0);
    lifecycle_observation.result_usable_after_query_close = 1;
    CHECK(fixture_query_rows_result_close(&ancestor_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_result_close(&ancestor_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_1(
              session,
              fixture_person_query_exact_one_selection_ref(selection),
              &session_probe, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&session_probe) == TYPE_BRIDGE_STATUS_OK);
    lifecycle_observation.session_usable_after_query_close = 1;
    CHECK(fixture_query_rows(sibling, orders, 1u, 0u, 2u,
                             &lifecycle_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, lifecycle_terminal, NULL, NULL, &lifecycle_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_rows_identifiers(lifecycle_result, expected_dana, 1u,
                                 out_diagnostics) == 0);
    lifecycle_observation.descendant_usable_after_ancestor_close = 1;
    lifecycle_observation.sibling_usable = 1;
    CHECK(fixture_query_rows_result_close(&lifecycle_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_result_close(&lifecycle_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&lifecycle_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, lifecycle_terminal, NULL, NULL, &lifecycle_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(lifecycle_result == NULL && *out_diagnostics == NULL);
    CHECK(fixture_query_rows_terminal_close(&lifecycle_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&sibling) == TYPE_BRIDGE_STATUS_OK);
    CHECK(sibling == NULL);
    CHECK(fixture_query_close(&sibling) == TYPE_BRIDGE_STATUS_OK);
    lifecycle_observation.direct_lane_observed = 1;

    CHECK(fixture_query_remote_prepare_count(
              remote_context, count_terminal, NULL, &closed_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_close(&closed_pending) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_claim(
              closed_pending, NULL, &closed_pending_claim,
              out_diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    CHECK(closed_pending_claim == NULL && *out_diagnostics == NULL);
    CHECK(remote_exchange_count == exchanges_before_closed_pending);
    CHECK(fixture_query_count_remote_pending_close(&closed_pending) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(fixture_query_remote_prepare_count(
              remote_context, count_terminal, NULL, &replay_pending,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_request_bytes(
              replay_pending, &request) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_response_snapshot_limit(
              replay_pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
    CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged",
                               request.data, request.length, response_limit,
                               &response));
    ++remote_exchange_count;
    CHECK(fixture_query_count_remote_pending_claim(
              replay_pending, NULL, &replay_claim, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_pending_close(&replay_pending) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_decode(
              replay_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &replay_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_result_value(replay_result, &count_value,
                                           out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count_value == 2u);
    CHECK(fixture_query_count_result_close(&replay_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_decode(
              replay_claim, NULL,
              (type_bridge_byte_view_t){response.data, response.length},
              &replayed_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
    CHECK(replayed_result == NULL);
    CHECK(execution_code_is(*out_diagnostics,
                            "c_query_remote_claim_consumed"));
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    free(response.data);
    response.data = NULL;
    response.length = 0u;
    CHECK(fixture_query_count_remote_claim_close(&replay_claim) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_count_remote_claim_close(&replay_claim) ==
          TYPE_BRIDGE_STATUS_OK);
    lifecycle_observation.remote_lane_observed = 1;
    CHECK(emit_query_lifecycle_observation(&lifecycle_observation));
    puts("G13 query/result/pending/claim lifecycle directions: passed");
  }

  {
    fixture_employee_query_exact_binding *exact = NULL;
    fixture_employee_query_subtypes_binding *subtypes = NULL;
    fixture_employee_query_exact_one_selection *exact_selection = NULL;
    fixture_employee_query_subtypes_one_selection *subtype_selection = NULL;
    fixture_employee_identifier_query_field *subtype_identifier = NULL;
    fixture_employee_identifier_query_field *exact_identifier = NULL;
    fixture_query_order *exact_order = NULL;
    const fixture_query_order *exact_orders[1];
    fixture_query *exact_shape = NULL;
    fixture_query *subtype_shape = NULL;
    fixture_query_predicate *employee_scope[2] = {NULL, NULL};
    fixture_query_order *subtype_order = NULL;
    const fixture_query_order *subtype_orders[1];
    fixture_query *exact_query = NULL;
    fixture_query *subtype_query = NULL;
    fixture_query_rows_terminal *exact_terminal = NULL;
    fixture_query_rows_terminal *subtype_terminal = NULL;
    fixture_query_rows_result *exact_result = NULL;
    fixture_query_rows_result *subtype_result = NULL;
    size_t row_count = 0u;
    char direct_exact_key[64] = {0};
    char direct_subtype_employee_key[64] = {0};
    char direct_subtype_manager_key[64] = {0};
    char remote_exact_key[64] = {0};
    char remote_subtype_employee_key[64] = {0};
    char remote_subtype_manager_key[64] = {0};

    CHECK(fixture_employee_query_exact_binding_open(
              session, &exact, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_subtypes_binding_open(
              session, &subtypes, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_exact_one_selection_open(
              exact, &exact_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_subtypes_one_selection_open(
              subtypes, &subtype_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_from_subtypes(
              subtypes, &subtype_identifier, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_order(
              subtype_identifier, TYPE_BRIDGE_QUERY_SORT_ASCENDING,
              &subtype_order,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    subtype_orders[0] = subtype_order;
    CHECK(fixture_query_positional_1(
              session,
              fixture_employee_query_exact_one_selection_ref(exact_selection),
              &exact_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_1(
              session,
              fixture_employee_query_subtypes_one_selection_ref(
                  subtype_selection),
              &subtype_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_from_exact(exact, &exact_identifier, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_order(exact_identifier, TYPE_BRIDGE_QUERY_SORT_ASCENDING, &exact_order, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    exact_orders[0] = exact_order;
    {
      size_t index;
      fixture_employee_identifier_query_field *fields[2] = {exact_identifier, subtype_identifier};
      for (index = 0u; index < 2u; ++index) {
        fixture_identifier *employee_key = NULL;
        fixture_identifier *manager_key = NULL;
        fixture_query_predicate *employee_eq = NULL;
        fixture_query_predicate *manager_eq = NULL;
        CHECK(fixture_identifier_open(package, view_of("query-employee"), &employee_key, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_identifier_open(package, view_of("query-manager"), &manager_key, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_employee_identifier_query_field_compare_value(fields[index], TYPE_BRIDGE_QUERY_COMPARE_EQUAL, employee_key, &employee_eq, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_employee_identifier_query_field_compare_value(fields[index], TYPE_BRIDGE_QUERY_COMPARE_EQUAL, manager_key, &manager_eq, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_query_predicate_or(employee_eq, manager_eq, &employee_scope[index], out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_query_predicate_close(&manager_eq) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_query_predicate_close(&employee_eq) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_identifier_close(&manager_key) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_identifier_close(&employee_key) == TYPE_BRIDGE_STATUS_OK);
      }
    }
    CHECK(fixture_query_where(exact_shape, employee_scope[0], &exact_query, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(subtype_shape, employee_scope[1], &subtype_query, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(exact_query, exact_orders, 1u, 0u, 2u,
                             &exact_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(subtype_query, subtype_orders, 1u, 0u, 2u,
                             &subtype_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, exact_terminal, NULL, NULL, &exact_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(exact_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(check_employee_exact_result(exact_result, direct_exact_key,
                                      sizeof(direct_exact_key),
                                      out_diagnostics) == 0);
    {
      fixture_employee *value = NULL;
      fixture_identifier *identifier = NULL;
      type_bridge_byte_view_t text = {NULL, 0u};
      CHECK(fixture_employee_query_exact_one_at(
                fixture_employee_query_exact_one_result_slot_v1_t_rows(
                    exact_result, 0u),
                0u, &value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_identifier(value, &identifier,
                                        out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_identifier_value(identifier, &text, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(same_text(text, "query-employee"));
      CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_close(&value) == TYPE_BRIDGE_STATUS_OK);
    }
    CHECK(fixture_query_rows_result_close(&exact_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, subtype_terminal, NULL, NULL, &subtype_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(subtype_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 2u);
    CHECK(check_employee_subtype_result(
              subtype_result, direct_subtype_employee_key,
              sizeof(direct_subtype_employee_key), direct_subtype_manager_key,
              sizeof(direct_subtype_manager_key), out_diagnostics) == 0);
    {
      fixture_employee_query_subtypes_result *first = NULL;
      fixture_employee_query_subtypes_result *second = NULL;
      fixture_employee_query_subtypes_result_kind_t first_kind =
          fixture_employee_query_subtypes_result_kind_unknown;
      fixture_employee_query_subtypes_result_kind_t second_kind =
          fixture_employee_query_subtypes_result_kind_unknown;
      fixture_employee *employee_value = NULL;
      fixture_manager *manager_value = NULL;
      CHECK(fixture_employee_query_subtypes_one_at(
                fixture_employee_query_subtypes_one_result_slot_v1_t_rows(
                    subtype_result, 0u),
                0u, &first, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_one_at(
                fixture_employee_query_subtypes_one_result_slot_v1_t_rows(
                    subtype_result, 0u),
                1u, &second, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_result_kind(
                first, &first_kind, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_result_kind(
                second, &second_kind, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(first_kind == fixture_employee_query_subtypes_result_kind_employee);
      CHECK(second_kind == fixture_employee_query_subtypes_result_kind_manager);
      CHECK(fixture_employee_query_subtypes_result_as_employee(
                first, &employee_value, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_result_as_manager(
                second, &manager_value, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_close(&employee_value) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_manager_close(&manager_value) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_result_close(&second) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_employee_query_subtypes_result_close(&first) ==
            TYPE_BRIDGE_STATUS_OK);
    }
    CHECK(fixture_query_rows_result_close(&subtype_result) ==
          TYPE_BRIDGE_STATUS_OK);

    RUN_REMOTE_QUERY(rows, exact_terminal, exact_result);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(exact_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(check_employee_exact_result(exact_result, remote_exact_key,
                                      sizeof(remote_exact_key),
                                      out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&exact_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, subtype_terminal, subtype_result);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(subtype_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 2u);
    CHECK(check_employee_subtype_result(
              subtype_result, remote_subtype_employee_key,
              sizeof(remote_subtype_employee_key), remote_subtype_manager_key,
              sizeof(remote_subtype_manager_key), out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&subtype_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_exact_subtypes_observation(
        "direct_runtime", direct_exact_key, direct_subtype_employee_key,
        direct_subtype_manager_key));
    CHECK(emit_exact_subtypes_observation(
        "remote_runtime", remote_exact_key, remote_subtype_employee_key,
        remote_subtype_manager_key));
    puts("C14 exact/subtype closed-union direct and remote: passed");

    CHECK(fixture_query_rows_terminal_close(&subtype_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&exact_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&subtype_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&exact_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&employee_scope[0]) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&employee_scope[1]) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&exact_order) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_close(&exact_identifier) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&subtype_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&exact_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&subtype_order) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_identifier_query_field_close(
              &subtype_identifier) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_subtypes_one_selection_close(
              &subtype_selection) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_exact_one_selection_close(&exact_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_subtypes_binding_close(&subtypes) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_query_exact_binding_close(&exact) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_person_query_exact_binding *group_binding = NULL;
    fixture_person_identifier_query_field *group_identifier_field = NULL;
    fixture_query_predicate *group_equal_predicate = NULL;
    fixture_query *group_hidden = NULL;
    fixture_query *grouped_query = NULL;
    fixture_person_score_zugte_query_field *score_gte_field = NULL;
    fixture_query_reducer_ref_v1_t reducers[7];
    fixture_query_reducer_ref_v1_t count_reducer[1];
    fixture_query_field_group_ref_v1_t tuple_groups[2];
    fixture_query_reduction_terminal *global_terminal = NULL;
    fixture_query_reduction_terminal *binding_terminal = NULL;
    fixture_query_field_reduction_terminal *field_terminal = NULL;
    fixture_query_field_tuple_reduction_terminal *tuple_terminal = NULL;
    fixture_query_reduction_result *global_result = NULL;
    fixture_query_reduction_result *binding_result = NULL;
    fixture_query_field_reduction_result *field_result = NULL;
    fixture_query_field_tuple_reduction_result *tuple_result = NULL;
    fixture_query_root_v1_t root =
        fixture_person_query_exact_binding_root(sdk_query,
                                                person_binding);
    fixture_query_root_v1_t grouped_root;

    CHECK(fixture_person_query_exact_binding_open(
              session, &group_binding, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_from_exact(
              group_binding, &group_identifier_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_string_field_compare_field(
              fixture_person_identifier_query_field_string_field_ref(
                  identifier_field),
              TYPE_BRIDGE_QUERY_COMPARE_EQUAL,
              fixture_person_identifier_query_field_string_field_ref(
                  group_identifier_field),
              &group_equal_predicate, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(
              sdk_query,
              fixture_person_query_exact_binding_ref(group_binding),
              &group_hidden, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(group_hidden, group_equal_predicate,
                              &grouped_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    grouped_root = fixture_person_query_exact_binding_root(grouped_query,
                                                            person_binding);
    CHECK(fixture_person_score_zugte_query_field_from_exact(
              person_binding, &score_gte_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    reducers[0] = fixture_query_reducer_count();
    reducers[1] = fixture_person_score_query_field_reduce_sum_integer_64(score_field);
    reducers[2] = fixture_person_score_query_field_reduce_min_integer_64(score_field);
    reducers[3] = fixture_person_score_query_field_reduce_max_integer_64(score_field);
    reducers[4] =
        fixture_person_score_query_field_reduce_mean_double_64(score_field);
    reducers[5] =
        fixture_person_score_query_field_reduce_median_double_64(score_field);
    reducers[6] =
        fixture_person_score_query_field_reduce_std_double_64(score_field);
    count_reducer[0] = fixture_query_reducer_count();
    tuple_groups[0] =
        fixture_person_score_query_field_reduction_group_slot_v1_t_from(
            score_field);
    tuple_groups[1] =
        fixture_person_score_zugte_query_field_reduction_group_slot_v1_t_from(
            score_gte_field);

    CHECK(fixture_query_reduce(root, reducers, 7u, &global_terminal,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_reduction(
              database, global_terminal, NULL, NULL, &global_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_sdk_reducers(
              fixture_query_reduction_result_ref(global_result),
              &direct_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_reduction_result_close(&global_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(reduction, global_terminal, global_result);
    CHECK(check_sdk_reducers(
              fixture_query_reduction_result_ref(global_result),
              &remote_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_reduction_result_close(&global_result) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(fixture_query_reduce_grouped(
              grouped_root,
              fixture_person_query_exact_reduction_group_slot_v1_t_from(
                  group_binding),
              count_reducer, 1u, &binding_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_reduction(
              database, binding_terminal, NULL, NULL, &binding_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_sdk_binding_groups(
              fixture_query_reduction_result_ref(binding_result),
              &direct_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_reduction_result_close(&binding_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(reduction, binding_terminal, binding_result);
    CHECK(check_sdk_binding_groups(
              fixture_query_reduction_result_ref(binding_result),
              &remote_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_reduction_result_close(&binding_result) ==
          TYPE_BRIDGE_STATUS_OK);

    {
      static const char *const names[] = {"grouped_reduce", "reduce"};
      static sdk_explanation_t explained[2];
      type_bridge_canonical_bytes_t *bytes = NULL;
      CHECK(read_explanation(fixture_database_query_explain_reduction(
                                 database, binding_terminal, NULL, NULL,
                                 &bytes, out_diagnostics),
                             &bytes, explained[0]));
      CHECK(read_explanation(fixture_database_query_explain_reduction(
                                 database, global_terminal, NULL, NULL,
                                 &bytes, out_diagnostics),
                             &bytes, explained[1]));
      CHECK(emit_explanations("reducer_explanations", 2u, names, explained));
    }

    CHECK(fixture_query_reduce_field(
              root,
              fixture_person_score_query_field_reduction_group_slot_v1_t_from(
                  score_field),
              count_reducer, 1u, &field_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_field_reduction(
              database, field_terminal, NULL, NULL, &field_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_sdk_field_groups(
              fixture_query_field_reduction_result_ref(field_result),
              &direct_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_field_reduction_result_close(&field_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(field_reduction, field_terminal, field_result);
    CHECK(check_sdk_field_groups(
              fixture_query_field_reduction_result_ref(field_result),
              &remote_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_field_reduction_result_close(&field_result) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(fixture_query_reduce_fields(
              root, tuple_groups, 2u, count_reducer, 1u, &tuple_terminal,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_field_tuple_reduction(
              database, tuple_terminal, NULL, NULL, &tuple_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_sdk_field_tuple_groups(
              fixture_query_field_tuple_reduction_result_ref(tuple_result),
              &direct_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_field_tuple_reduction_result_close(&tuple_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(field_tuple_reduction, tuple_terminal, tuple_result);
    CHECK(check_sdk_field_tuple_groups(
              fixture_query_field_tuple_reduction_result_ref(tuple_result),
              &remote_reducers, out_diagnostics) == 0);
    CHECK(fixture_query_field_tuple_reduction_result_close(&tuple_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_grouped_reducer_observation("direct_runtime",
                                           &direct_reducers));
    CHECK(emit_grouped_reducer_observation("remote_runtime",
                                           &remote_reducers));
    puts("C20/C31 all reducers and binding/field/tuple groups direct/remote: passed");

    CHECK(fixture_query_field_tuple_reduction_terminal_close(&tuple_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_field_reduction_terminal_close(&field_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_reduction_terminal_close(&binding_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_reduction_terminal_close(&global_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_zugte_query_field_close(&score_gte_field) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&grouped_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&group_hidden) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&group_equal_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_close(
              &group_identifier_field) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&group_binding) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_membership_query_exact_binding *relation = NULL;
    fixture_person_query_exact_binding *member = NULL;
    fixture_membership_member_query_role *member_role = NULL;
    fixture_membership_query_exact_one_selection *relation_selection = NULL;
    fixture_person_query_exact_one_selection *member_selection = NULL;
    fixture_query_predicate *role_predicate = NULL;
    fixture_query_predicate *relation_iid_predicate = NULL;
    fixture_query_predicate *member_iid_predicate = NULL;
    fixture_query_predicate *relation_and_role = NULL;
    fixture_query_predicate *all_predicates = NULL;
    fixture_query *role_query = NULL;
    fixture_query *role_hidden = NULL;
    fixture_query *filtered_role_query = NULL;
    fixture_query_rows_terminal *role_terminal = NULL;
    fixture_query_rows_result *role_result = NULL;
    fixture_query_rows_result *role_limit_result = NULL;
    fixture_person_score_query_field *member_score_field = NULL;
    fixture_query_reducer_ref_v1_t reducers[2];
    fixture_query_reduction_terminal *reduction_terminal = NULL;
    fixture_query_reduction_result *reduction_result = NULL;
    size_t row_count = 0u;

    CHECK(fixture_membership_query_exact_binding_open(
              session, &relation, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &member, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_member_query_role_from_exact(
              relation, &member_role, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_member_query_role_links(
              member_role,
              fixture_membership_member_query_role_player_person_exact(member),
              &role_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_query_exact_binding_iid(
              relation, checked_iid(membership_iid, &iid_argument), &relation_iid_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(person_identifier_predicate(package, member, "query-ada", &member_iid_predicate, out_diagnostics) == 0);
    CHECK(fixture_query_predicate_and(
              relation_iid_predicate, role_predicate, &relation_and_role,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              relation_and_role, member_iid_predicate, &all_predicates,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_query_exact_one_selection_open(
              relation, &relation_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_open(
              member, &member_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_1(session, fixture_membership_query_exact_one_selection_ref(relation_selection), &role_query, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(role_query, fixture_person_query_exact_binding_ref(member), &role_hidden, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(role_hidden, all_predicates,
                              &filtered_role_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_one(filtered_role_query, NULL, 0u, &role_terminal,
                            out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    {
      type_bridge_query_execution_limits_v1_t role_limits = limits;
      role_limits.role_players = 0u;
      CHECK(fixture_database_query_execute_rows(
                database, role_terminal, &role_limits, NULL,
                &role_limit_result, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
      CHECK(role_limit_result == NULL);
      CHECK(check_structured_execution_diagnostic(
                *out_diagnostics,
                TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT,
                "hydrated_role_player_limit") == 0);
      CHECK(observe_resource_limit_diagnostic(
                *out_diagnostics, "role_players",
                &resource_limit_observation) == 0);
      CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      ++zero_limit_dimension_count;
      CHECK(zero_limit_dimension_count == 8u);
      resource_limit_observation.zero_dimensions =
          zero_limit_dimension_count;
      resource_limit_observation.plus_one_dimensions =
          plus_one_limit_dimension_count;
      resource_limit_observation.past_maximum_refusals =
          past_maximum_refusal_count;
      resource_limit_observation.no_partial_result =
          role_limit_result == NULL;
      CHECK(emit_resource_limits_observation(
          "direct_runtime", &limits, &resource_limit_observation));
      resource_limit_observation.no_partial_result =
          role_limit_result == NULL && remote_representative_zero_limit &&
          remote_plus_one_kept_all;
      CHECK(emit_resource_limits_observation(
          "remote_runtime", &limits, &resource_limit_observation));
      puts("G06 unbounded zero timeout and seven independent zero resource ceilings: passed");
    }
    CHECK(fixture_database_query_execute_rows(
              database, role_terminal, NULL, NULL, &role_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(role_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(check_membership_query_result(
              role_result, ada_iid, direct_membership_member_key,
              sizeof(direct_membership_member_key), out_diagnostics) == 0);
    {
      fixture_membership *value = NULL;
      fixture_membership_member_player *member_player = NULL;
      fixture_person_ref *member_value = NULL;
      char member_key[64] = {0};
      CHECK(fixture_membership_query_exact_one_at(
                fixture_membership_query_exact_one_result_slot_v1_t_rows(
                    role_result, 0u),
                0u, &value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(check_membership(value, ada_iid, out_diagnostics) == 0);
      CHECK(fixture_membership_member(value, &member_player, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_membership_member_player_as_person(member_player, &member_value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(read_person_reference_key(member_value, "query-ada", member_key, sizeof(member_key), out_diagnostics) == 0);
      CHECK(fixture_person_ref_close(&member_value) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_membership_member_player_close(&member_player) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_membership_close(&value) == TYPE_BRIDGE_STATUS_OK);
    }
    CHECK(fixture_query_rows_result_close(&role_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, role_terminal, role_result);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(role_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(check_membership_query_result(
              role_result, ada_iid, remote_membership_member_key,
              sizeof(remote_membership_member_key), out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&role_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_hydrated_result_observation("direct_runtime",
                                           direct_membership_member_key));
    CHECK(emit_hydrated_result_observation("remote_runtime",
                                           remote_membership_member_key));
    puts("C16/C22 role traversal and hydrated relation direct/remote: passed");

    CHECK(fixture_person_score_query_field_from_exact(
              member, &member_score_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    reducers[0] = fixture_query_reducer_count();
    reducers[1] =
        fixture_person_score_query_field_reduce_sum_integer_64(member_score_field);
    CHECK(fixture_query_reduce_grouped(
              fixture_membership_query_exact_binding_root(
                  filtered_role_query, relation),
              fixture_person_query_exact_reduction_group_slot_v1_t_from(
                  member),
              reducers, 2u, &reduction_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_reduction(
              database, reduction_terminal, NULL, NULL, &reduction_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    {
      fixture_query_reduction_result_ref_v1_t reduction_ref =
          fixture_query_reduction_result_ref(reduction_result);
      fixture_person *group_person = NULL;
      type_bridge_query_reduced_value_metadata_v1_t sum_metadata = {0};
      uint64_t reduced_count = 0u;
      int64_t reduced_sum = 0;
      CHECK(fixture_query_reduction_result_row_count(
                reduction_ref, &row_count, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(row_count == 1u);
      CHECK(fixture_person_query_exact_reduction_group_slot_v1_t_thing_at(
                fixture_person_query_exact_reduction_group_slot_v1_t_thing(
                    reduction_ref),
                0u, &group_person, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(check_query_person_identifier(group_person, "query-ada",
                                          out_diagnostics) == 0);
      CHECK(fixture_person_close(&group_person) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_reduced_count_value(
                fixture_query_reduced_count_slot(reduction_ref, 0u), 0u,
                &reduced_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(reduced_count == 1u);
      CHECK(fixture_query_reduced_integer_64_metadata(
                fixture_query_reduced_integer_64_slot(reduction_ref, 1u), 0u,
                &sum_metadata, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(sum_metadata.kind == TYPE_BRIDGE_QUERY_REDUCED_INTEGER &&
            sum_metadata.present == 1u);
      CHECK(fixture_query_reduced_integer_64_value(
                fixture_query_reduced_integer_64_slot(reduction_ref, 1u), 0u,
                &reduced_sum, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(reduced_sum == 38);
    }
    CHECK(fixture_query_reduction_result_close(&reduction_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(reduction, reduction_terminal, reduction_result);
    {
      fixture_query_reduction_result_ref_v1_t reduction_ref =
          fixture_query_reduction_result_ref(reduction_result);
      uint64_t reduced_count = 0u;
      int64_t reduced_sum = 0;
      CHECK(fixture_query_reduction_result_row_count(
                reduction_ref, &row_count, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(row_count == 1u);
      CHECK(fixture_query_reduced_count_value(
                fixture_query_reduced_count_slot(reduction_ref, 0u), 0u,
                &reduced_count, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_query_reduced_integer_64_value(
                fixture_query_reduced_integer_64_slot(reduction_ref, 1u), 0u,
                &reduced_sum, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(reduced_count == 1u && reduced_sum == 38);
    }
    CHECK(fixture_query_reduction_result_close(&reduction_result) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("C20/C31 hydrated relation-member group direct/remote: passed");

    CHECK(fixture_query_reduction_terminal_close(&reduction_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_query_field_close(&member_score_field) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&role_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&filtered_role_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&role_hidden) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&role_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&all_predicates) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&relation_and_role) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&member_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&relation_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&role_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&member_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_query_exact_one_selection_close(
              &relation_selection) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_member_query_role_close(&member_role) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&member) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_query_exact_binding_close(&relation) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_network_link_query_exact_binding *relation = NULL;
    fixture_person_query_exact_binding *source = NULL;
    fixture_person_query_exact_binding *target = NULL;
    fixture_network_link_origin_query_role *origin_role = NULL;
    fixture_network_link_destination_query_role *destination_role = NULL;
    fixture_network_link_query_exact_one_selection *relation_selection = NULL;
    fixture_person_query_exact_one_selection *source_selection = NULL;
    fixture_person_query_exact_one_selection *target_selection = NULL;
    fixture_query_predicate *relation_iid_predicate = NULL;
    fixture_query_predicate *source_iid_predicate = NULL;
    fixture_query_predicate *target_iid_predicate = NULL;
    fixture_query_predicate *origin_predicate = NULL;
    fixture_query_predicate *destination_predicate = NULL;
    fixture_query_predicate *topology_predicate_1 = NULL;
    fixture_query_predicate *topology_predicate_2 = NULL;
    fixture_query_predicate *topology_predicate_3 = NULL;
    fixture_query_predicate *topology_predicate = NULL;
    fixture_query_predicate *reachable_predicate = NULL;
    fixture_query_predicate *reachable_endpoints = NULL;
    fixture_query_predicate *reachable_all = NULL;
    fixture_query *topology_shape = NULL;
    fixture_query *topology_hidden_1 = NULL;
    fixture_query *topology_hidden_2 = NULL;
    fixture_query *topology_query = NULL;
    fixture_query *reachable_shape = NULL;
    fixture_query *reachable_query = NULL;
    fixture_query_rows_terminal *topology_terminal = NULL;
    fixture_query_rows_terminal *reachable_terminal = NULL;
    fixture_query_rows_result *topology_result = NULL;
    fixture_query_rows_result *reachable_result = NULL;
    fixture_network_link_origin_query_role_player_binding_v1_t source_origin;
    fixture_network_link_destination_query_role_player_binding_v1_t
        target_destination;
    const size_t reachable_max_hops = 1u;
    size_t row_count = 0u;

    CHECK(fixture_network_link_query_exact_binding_open(
              session, &relation, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &source, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &target, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_origin_query_role_from_exact(
              relation, &origin_role, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_destination_query_role_from_exact(
              relation, &destination_role, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    source_origin =
        fixture_network_link_origin_query_role_player_person_exact(source);
    target_destination =
        fixture_network_link_destination_query_role_player_person_exact(
            target);
    CHECK(fixture_network_link_origin_query_role_links(
              origin_role, source_origin, &origin_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_destination_query_role_links(
              destination_role, target_destination, &destination_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_binding_iid(
              relation, checked_iid(network_link_iid, &iid_argument), &relation_iid_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(person_identifier_predicate(package, source, "query-ada", &source_iid_predicate, out_diagnostics) == 0);
    CHECK(person_identifier_predicate(package, target, "query-dana", &target_iid_predicate, out_diagnostics) == 0);
    CHECK(fixture_query_predicate_and(
              relation_iid_predicate, origin_predicate,
              &topology_predicate_1, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              topology_predicate_1, destination_predicate,
              &topology_predicate_2, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              topology_predicate_2, source_iid_predicate,
              &topology_predicate_3, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              topology_predicate_3, target_iid_predicate,
              &topology_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_one_selection_open(
              relation, &relation_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_open(
              source, &source_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_open(
              target, &target_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_1(session, fixture_network_link_query_exact_one_selection_ref(relation_selection), &topology_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(topology_shape, fixture_person_query_exact_binding_ref(source), &topology_hidden_1, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(topology_hidden_1, fixture_person_query_exact_binding_ref(target), &topology_hidden_2, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(topology_hidden_2, topology_predicate,
                              &topology_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_one(topology_query, NULL, 0u,
                             &topology_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, topology_terminal, NULL, NULL, &topology_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_network_topology_result(
              topology_result, direct_topology_source_key,
              sizeof(direct_topology_source_key), direct_topology_target_key,
              sizeof(direct_topology_target_key), out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(topology_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(check_network_topology_result(topology_result, direct_topology_source_key, sizeof(direct_topology_source_key), direct_topology_target_key, sizeof(direct_topology_target_key), out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&topology_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, topology_terminal, topology_result);
    CHECK(check_network_topology_result(
              topology_result, remote_topology_source_key,
              sizeof(remote_topology_source_key), remote_topology_target_key,
              sizeof(remote_topology_target_key), out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(topology_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_rows_result_close(&topology_result) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(fixture_network_link_query_reachable(
              session,
              fixture_network_link_query_reachable_endpoint_v1_t_from_origin(
                  source_origin),
              fixture_network_link_query_reachable_endpoint_v1_t_from_destination(
                  target_destination),
              1u, reachable_max_hops, &reachable_predicate,
              out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              source_iid_predicate, target_iid_predicate,
              &reachable_endpoints, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(
              reachable_predicate, reachable_endpoints, &reachable_all,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_2(
              session,
              fixture_person_query_exact_one_selection_ref(source_selection),
              fixture_person_query_exact_one_selection_ref(target_selection),
              &reachable_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(reachable_shape, reachable_all,
                              &reachable_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_one(reachable_query, NULL, 0u,
                             &reachable_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, reachable_terminal, NULL, NULL, &reachable_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_reachable_result(reachable_result, &direct_topology,
                                 reachable_max_hops, out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(reachable_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_rows_result_close(&reachable_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, reachable_terminal, reachable_result);
    CHECK(check_reachable_result(reachable_result, &remote_topology,
                                 reachable_max_hops, out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(reachable_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_rows_result_close(&reachable_result) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("C16/C17 role-pair topology and reachability direct/remote: passed");

    CHECK(fixture_query_rows_terminal_close(&reachable_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&reachable_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&reachable_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&reachable_all) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&reachable_endpoints) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&reachable_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&topology_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&topology_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&topology_hidden_2) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&topology_hidden_1) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&topology_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&topology_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&topology_predicate_3) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&topology_predicate_2) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&topology_predicate_1) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&destination_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&origin_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&target_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&source_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&relation_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&target_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&source_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_one_selection_close(
              &relation_selection) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_destination_query_role_close(
              &destination_role) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_origin_query_role_close(&origin_role) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&target) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&source) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_binding_close(&relation) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_person_query_exact_binding *left = NULL;
    fixture_person_query_exact_binding *right = NULL;
    fixture_person_identifier_query_field *left_identifier_field = NULL;
    fixture_person_score_query_field *left_score_field = NULL;
    fixture_person_val_bool_query_field *left_boolean_field = NULL;
    fixture_val_bool *true_value = NULL;
    fixture_person_score_zugte_query_field *left_score_gte_field = NULL;
    fixture_query_order *left_identifier_order = NULL;
    fixture_person_identifier_query_field *right_identifier_field = NULL;
    fixture_query_order *right_identifier_order = NULL;
    const fixture_query_order *cross_orders[2];
    const fixture_query_order *left_orders[1];
    fixture_person_query_exact_one_selection *left_selection = NULL;
    fixture_person_query_exact_one_selection *right_selection = NULL;
    fixture_query_predicate *left_ada = NULL;
    fixture_query_predicate *left_dana = NULL;
    fixture_query_predicate *left_or = NULL;
    fixture_query_predicate *left_not = NULL;
    fixture_query_predicate *left_double_not = NULL;
    fixture_query_predicate *left_high = NULL;
    fixture_query_predicate *left_not_high = NULL;
    fixture_query_predicate *left_not_high_scoped = NULL;
    fixture_query_predicate *field_comparison_predicate = NULL;
    fixture_query_predicate *field_comparison_scoped = NULL;
    fixture_query_predicate *right_in = NULL;
    fixture_query_predicate *cross_predicate = NULL;
    fixture_query *boolean_shape = NULL;
    fixture_query *or_query = NULL;
    fixture_query *not_query = NULL;
    fixture_query *field_comparison_query = NULL;
    fixture_query *cross_shape = NULL;
    fixture_query *cross_filtered = NULL;
    fixture_query *cross_query = NULL;
    fixture_query_rows_terminal *or_terminal = NULL;
    fixture_query_rows_terminal *not_terminal = NULL;
    fixture_query_rows_terminal *field_comparison_terminal = NULL;
    fixture_query_rows_terminal *cross_terminal = NULL;
    fixture_query_rows_result *or_result = NULL;
    fixture_query_rows_result *not_result = NULL;
    fixture_query_rows_result *field_comparison_result = NULL;
    fixture_query_rows_result *cross_result = NULL;
    size_t row_count = 0u;
    sdk_person_rows_observation_t direct_or_rows = {0};
    sdk_person_rows_observation_t remote_or_rows = {0};
    sdk_person_rows_observation_t direct_not_rows = {0};
    sdk_person_rows_observation_t remote_not_rows = {0};
    sdk_person_rows_observation_t direct_field_comparison_rows = {0};
    sdk_person_rows_observation_t remote_field_comparison_rows = {0};

    CHECK(fixture_person_query_exact_binding_open(
              session, &left, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &right, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(person_identifier_predicate(package, left, "query-ada", &left_ada, out_diagnostics) == 0);
    CHECK(person_identifier_predicate(package, left, "query-dana", &left_dana, out_diagnostics) == 0);
    CHECK(fixture_query_predicate_or(left_ada, left_dana, &left_or,
                                     out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_not(left_or, &left_not, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_not(left_not, &left_double_not,
                                      out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_query_field_from_exact(
              left, &left_score_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_zugte_query_field_from_exact(
              left, &left_score_gte_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_integer_field_compare_field(
              fixture_person_score_query_field_integer_field_ref(
                  left_score_field),
              TYPE_BRIDGE_QUERY_COMPARE_GE,
              fixture_person_score_zugte_query_field_integer_field_ref(
                  left_score_gte_field),
              &field_comparison_predicate, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_val_bool_query_field_from_exact(left, &left_boolean_field, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_val_bool_open(package, 1u, &true_value, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_val_bool_query_field_compare_value(left_boolean_field, TYPE_BRIDGE_QUERY_COMPARE_EQUAL, true_value, &left_high, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_not(left_high, &left_not_high,
                                      out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(left_or, left_not_high,
                                      &left_not_high_scoped,
                                      out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(left_or, field_comparison_predicate,
                                      &field_comparison_scoped,
                                      out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_from_exact(
              left, &left_identifier_field, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_order(
              left_identifier_field, TYPE_BRIDGE_QUERY_SORT_ASCENDING,
              &left_identifier_order,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    left_orders[0] = left_identifier_order;
    CHECK(person_identifier_scope(package, right, &right_in, out_diagnostics) == 0);
    CHECK(fixture_query_predicate_and(
              left_or, right_in, &cross_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_open(
              left, &left_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_open(
              right, &right_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_1(
              session,
              fixture_person_query_exact_one_selection_ref(left_selection),
              &boolean_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(boolean_shape, left_or, &or_query,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(boolean_shape, left_not_high_scoped, &not_query,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(boolean_shape, field_comparison_scoped,
                              &field_comparison_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(or_query, left_orders, 1u, 0u, 2u,
                             &or_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(not_query, left_orders, 1u, 0u, 2u,
                             &not_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows(field_comparison_query, left_orders, 1u, 0u, 2u,
                             &field_comparison_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, or_terminal, NULL, NULL, &or_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_rows_identifiers(or_result, expected_rows, 2u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(or_result, &direct_or_rows, out_diagnostics) ==
          0);
    CHECK(fixture_query_rows_result_close(&or_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, or_terminal, or_result);
    CHECK(check_rows_identifiers(or_result, expected_rows, 2u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(or_result, &remote_or_rows, out_diagnostics) ==
          0);
    CHECK(fixture_query_rows_result_close(&or_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, not_terminal, NULL, NULL, &not_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_rows_identifiers(not_result, expected_ada, 1u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(not_result, &direct_not_rows, out_diagnostics) ==
          0);
    CHECK(fixture_query_rows_result_close(&not_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, field_comparison_terminal, NULL, NULL,
              &field_comparison_result, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_rows_identifiers(field_comparison_result, expected_dana, 1u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(field_comparison_result,
                              &direct_field_comparison_rows,
                              out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&field_comparison_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, field_comparison_terminal, field_comparison_result);
    CHECK(check_rows_identifiers(field_comparison_result, expected_dana, 1u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(field_comparison_result,
                              &remote_field_comparison_rows,
                              out_diagnostics) == 0);
    CHECK(fixture_query_rows_result_close(&field_comparison_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, not_terminal, not_result);
    CHECK(check_rows_identifiers(not_result, expected_ada, 1u,
                                 out_diagnostics) == 0);
    CHECK(observe_person_rows(not_result, &remote_not_rows, out_diagnostics) ==
          0);
    CHECK(fixture_query_rows_result_close(&not_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_positional_2(
              session,
              fixture_person_query_exact_one_selection_ref(left_selection),
              fixture_person_query_exact_one_selection_ref(right_selection),
              &cross_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(cross_shape, cross_predicate, &cross_filtered,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_allow_cross_join(
              cross_filtered, fixture_person_query_exact_binding_ref(left),
              fixture_person_query_exact_binding_ref(right), &cross_query,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_from_exact(right, &right_identifier_field, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_order(right_identifier_field, TYPE_BRIDGE_QUERY_SORT_ASCENDING, &right_identifier_order, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    cross_orders[0] = left_identifier_order;
    cross_orders[1] = right_identifier_order;
    CHECK(fixture_query_rows(cross_query, cross_orders, 2u, 0u, 4u,
                             &cross_terminal, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_database_query_execute_rows(
              database, cross_terminal, NULL, NULL, &cross_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_cross_join_result(cross_result, &direct_topology,
                                  out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(cross_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 4u);
    CHECK(fixture_query_rows_result_close(&cross_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(rows, cross_terminal, cross_result);
    CHECK(check_cross_join_result(cross_result, &remote_topology,
                                  out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_rows_result_ref(cross_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 4u);
    CHECK(fixture_query_rows_result_close(&cross_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_scalar_boolean_observation(
        "direct_runtime", &direct_and_rows, &direct_field_comparison_rows,
        &direct_not_rows, &direct_or_rows));
    CHECK(emit_scalar_boolean_observation(
        "remote_runtime", &remote_and_rows, &remote_field_comparison_rows,
        &remote_not_rows, &remote_or_rows));
    CHECK(emit_topology_observation("direct_runtime", &direct_topology));
    CHECK(emit_topology_observation("remote_runtime", &remote_topology));
    puts("C15/C17 boolean topology and explicit cross join: passed");

    CHECK(fixture_query_rows_terminal_close(&cross_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&cross_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&cross_filtered) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&cross_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&not_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&field_comparison_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_rows_terminal_close(&or_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&not_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&field_comparison_query) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&or_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&boolean_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&right_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&left_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&cross_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&right_in) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&field_comparison_scoped) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_not_high_scoped) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_not_high) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&field_comparison_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_high) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_double_not) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_not) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_or) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_dana) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&left_ada) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&right_identifier_order) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_close(&right_identifier_field) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&left_identifier_order) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_close(
              &left_identifier_field) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_val_bool_close(&true_value) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_val_bool_query_field_close(&left_boolean_field) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_query_field_close(&left_score_field) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_score_zugte_query_field_close(
              &left_score_gte_field) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&right) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&left) ==
          TYPE_BRIDGE_STATUS_OK);
  }

  {
    fixture_network_link_query_exact_binding *relation = NULL;
    fixture_person_query_exact_binding *origin = NULL;
    fixture_person_query_exact_binding *participant = NULL;
    fixture_network_link_origin_query_role *origin_role = NULL;
    fixture_network_link_participant_query_role *participant_role = NULL;
    fixture_person_identifier_query_field *origin_identifier = NULL;
    fixture_person_identifier_query_field *participant_identifier = NULL;
    fixture_query_order *origin_order = NULL;
    fixture_query_order *participant_order = NULL;
    const fixture_query_order *origin_orders[1];
    const fixture_query_order *participant_orders[1];
    fixture_person_query_exact_one_selection *origin_selection = NULL;
    fixture_person_query_exact_collect_selection *participant_selection = NULL;
    fixture_query_predicate *relation_iid_predicate = NULL;
    fixture_query_predicate *origin_iid_predicate = NULL;
    fixture_query_predicate *participant_iid_predicate = NULL;
    fixture_query_predicate *origin_role_predicate = NULL;
    fixture_query_predicate *participant_role_predicate = NULL;
    fixture_query_predicate *shape_predicate_1 = NULL;
    fixture_query_predicate *shape_predicate_2 = NULL;
    fixture_query_predicate *shape_predicate_3 = NULL;
    fixture_query_predicate *shape_predicate = NULL;
    fixture_query *named_shape = NULL;
    fixture_query *named_hidden = NULL;
    fixture_query *named_query = NULL;
    fixture_query *positional_shape = NULL;
    fixture_query *positional_hidden = NULL;
    fixture_query *positional_query = NULL;
    fixture_query_page_terminal *named_terminal = NULL;
    fixture_query_page_terminal *positional_terminal = NULL;
    fixture_query_page_result *named_result = NULL;
    fixture_query_page_result *positional_result = NULL;
    const type_bridge_iid_t *participant_iids[2] = {iid_ada, iid_dana};
    const int collected_distinct = 1;
    const type_bridge_query_sort_direction_t collection_order =
        TYPE_BRIDGE_QUERY_SORT_ASCENDING;
    size_t row_count = 0u;
    sdk_selection_shape_observation_t direct_selection_shape = {0};
    sdk_selection_shape_observation_t remote_selection_shape = {0};

    direct_selection_shape.collected_distinct = collected_distinct;
    direct_selection_shape.collection_order = collection_order;
    remote_selection_shape.collected_distinct = collected_distinct;
    remote_selection_shape.collection_order = collection_order;

    CHECK(fixture_network_link_query_exact_binding_open(
              session, &relation, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &origin, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_open(
              session, &participant, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_origin_query_role_from_exact(
              relation, &origin_role, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_participant_query_role_from_exact(
              relation, &participant_role, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_origin_query_role_links(
              origin_role,
              fixture_network_link_origin_query_role_player_person_exact(
                  origin),
              &origin_role_predicate, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_participant_query_role_links(
              participant_role,
              fixture_network_link_participant_query_role_player_person_exact(
                  participant),
              &participant_role_predicate, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_binding_iid(
              relation, checked_iid(network_link_iid, &iid_argument), &relation_iid_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_iid(
              origin, checked_iid(ada_iid, &iid_argument), &origin_iid_predicate, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_iid_in(
              participant, participant_iids, 2u, &participant_iid_predicate,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(relation_iid_predicate, origin_role_predicate, &shape_predicate_1, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_and(shape_predicate_1, participant_role_predicate, &shape_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_from_exact(
              participant, &participant_identifier, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_from_exact(
              origin, &origin_identifier, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_order(
              origin_identifier, TYPE_BRIDGE_QUERY_SORT_ASCENDING,
              &origin_order,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    origin_orders[0] = origin_order;
    CHECK(fixture_person_identifier_query_field_order(
              participant_identifier, collection_order,
              &participant_order,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    participant_orders[0] = participant_order;
    CHECK(fixture_person_query_exact_one_selection_open(
              origin, &origin_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_collect_selection_open(
              participant, (uint8_t)collected_distinct, participant_orders, 1u,
              &participant_selection, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_named_2(
              session, view_of("origin"),
              fixture_person_query_exact_one_selection_ref(origin_selection),
              view_of("participants"),
              fixture_person_query_exact_collect_selection_ref(
                  participant_selection),
              &named_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(
              named_shape,
              fixture_network_link_query_exact_binding_ref(relation),
              &named_hidden, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(named_hidden, shape_predicate, &named_query,
                              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    {
      fixture_query_root_v1_t named_root =
          fixture_person_query_exact_binding_root(named_query, origin);
      CHECK(fixture_query_page_by(named_root, origin_orders, 1u, 0u, 1u, 1u,
                               &named_terminal, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
    }
    CHECK(fixture_database_query_execute_page(
              database, named_terminal, NULL, NULL, &named_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_selection_shape_result(
              named_result, direct_selection_shape.named_origin,
              sizeof(direct_selection_shape.named_origin),
              direct_selection_shape.named_participants,
              &direct_selection_shape.named_participant_count,
              out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_page_result_ref(named_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_page_result_close(&named_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(page, named_terminal, named_result);
    CHECK(check_selection_shape_result(
              named_result, remote_selection_shape.named_origin,
              sizeof(remote_selection_shape.named_origin),
              remote_selection_shape.named_participants,
              &remote_selection_shape.named_participant_count,
              out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_page_result_ref(named_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_page_result_close(&named_result) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(fixture_query_positional_2(
              session,
              fixture_person_query_exact_one_selection_ref(origin_selection),
              fixture_person_query_exact_collect_selection_ref(
                  participant_selection),
              &positional_shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_match(
              positional_shape,
              fixture_network_link_query_exact_binding_ref(relation),
              &positional_hidden, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_where(positional_hidden, shape_predicate,
                              &positional_query, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    {
      fixture_query_root_v1_t positional_root =
          fixture_person_query_exact_binding_root(positional_query, origin);
      CHECK(fixture_query_page_by(positional_root, origin_orders, 1u, 0u, 1u, 1u,
                               &positional_terminal, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
    }
    CHECK(fixture_database_query_execute_page(
              database, positional_terminal, NULL, NULL,
              &positional_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_selection_shape_result(
              positional_result, direct_selection_shape.positional_origin,
              sizeof(direct_selection_shape.positional_origin),
              direct_selection_shape.positional_participants,
              &direct_selection_shape.positional_participant_count,
              out_diagnostics) == 0);
    CHECK(fixture_query_result_row_count(
              fixture_query_page_result_ref(positional_result), &row_count,
              out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(row_count == 1u);
    CHECK(fixture_query_page_result_close(&positional_result) ==
          TYPE_BRIDGE_STATUS_OK);
    RUN_REMOTE_QUERY(page, positional_terminal, positional_result);
    CHECK(check_selection_shape_result(
              positional_result, remote_selection_shape.positional_origin,
              sizeof(remote_selection_shape.positional_origin),
              remote_selection_shape.positional_participants,
              &remote_selection_shape.positional_participant_count,
              out_diagnostics) == 0);
    CHECK(fixture_query_page_result_close(&positional_result) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(emit_selection_shapes_observation("direct_runtime",
                                            &direct_selection_shape));
    CHECK(emit_selection_shapes_observation("remote_runtime",
                                            &remote_selection_shape));
    CHECK(emit_roles_observation(
        "direct_runtime", direct_membership_member_key,
        direct_topology_source_key, direct_topology_target_key,
        direct_selection_shape.named_participants[0],
        direct_selection_shape.named_participants[1]));
    CHECK(emit_roles_observation(
        "remote_runtime", remote_membership_member_key,
        remote_topology_source_key, remote_topology_target_key,
        remote_selection_shape.named_participants[0],
        remote_selection_shape.named_participants[1]));
    puts("C18 positional/named one+collect shapes direct/remote: passed");

    CHECK(fixture_query_page_terminal_close(&positional_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&positional_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&positional_hidden) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&positional_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_page_terminal_close(&named_terminal) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&named_query) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&named_hidden) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_close(&named_shape) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_collect_selection_close(
              &participant_selection) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_one_selection_close(&origin_selection) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&participant_order) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_order_close(&origin_order) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_close(
              &participant_identifier) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_identifier_query_field_close(&origin_identifier) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&shape_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&shape_predicate_3) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&shape_predicate_2) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&shape_predicate_1) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&participant_role_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&origin_role_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&participant_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&origin_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_query_predicate_close(&relation_iid_predicate) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_participant_query_role_close(
              &participant_role) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_origin_query_role_close(&origin_role) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&participant) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_query_exact_binding_close(&origin) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_query_exact_binding_close(&relation) ==
          TYPE_BRIDGE_STATUS_OK);
  }

#undef RUN_REMOTE_QUERY
  if (plan_witness != NULL) {
    witness_stop();
    fputs("}}", plan_witness);
    CHECK(fclose(plan_witness) == 0);
    plan_witness = NULL;
    free(plan_advertisement);
    plan_advertisement = NULL;
  }

  CHECK(fixture_query_remote_context_close(&remote_context) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&direct_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_exists_terminal_close(&exists_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_count_terminal_close(&count_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_page_terminal_close(&page_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_terminal_close(&rows_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_terminal_close(&nickname_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_first_terminal_close(&first_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_terminal_close(&one_terminal) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_terminal_close(&terminal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&dana_query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&sdk_query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&nickname_query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&filtered) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&dana_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&owner_iid_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&score_present) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&nickname_scoped_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&nickname_present) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&threshold_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&filtered_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&people_scope) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&iid_predicate) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&predicate) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_qualifying_score_query_call_close(&call) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_qualifying_score_query_close(&function) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_function_integer_input_close(&minimum_input) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_close(&threshold) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_close(&minimum) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_selection_close(&selection) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_score_query_field_close(&score_field) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_nickname_query_field_close(&nickname_field) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_close(&identifier_field) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_order_close(&identifier_order) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_binding_close(&person_binding) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_session_close(&session) == TYPE_BRIDGE_STATUS_OK);
  CHECK(emit_scalar_domain_observation("direct_runtime", &direct_scalar_rows,
                                       threshold_comparison,
                                       threshold_number));
  CHECK(emit_scalar_domain_observation("remote_runtime", &remote_scalar_rows,
                                       threshold_comparison,
                                       threshold_number));
  CHECK(*out_diagnostics == NULL);
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_iid_close(&iid_ada) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_iid_close(&iid_dana) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

#ifdef TYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC
static int write_canonical_view(const char *directory, const char *name,
                                type_bridge_byte_view_t value) {
  char path[4096];
  FILE *stream;
  if (snprintf(path, sizeof(path), "%s/%s", directory, name) <= 0) return 0;
  stream = fopen(path, "wbx");
  if (stream == NULL) return 0;
  if (fwrite(value.data, 1u, value.length, stream) != value.length ||
      fflush(stream) != 0 || fclose(stream) != 0) {
    return 0;
  }
  return 1;
}


static int run_sdk_serialization_live_codec(
    const type_bridge_schema_package_t *package,
    const type_bridge_database_t *database,
    type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_status_t write_status;
  fixture_employment_insert_batch_result *fixture_employment_insert_result = NULL;
  fixture_employment_update_batch_result *fixture_employment_update_result = NULL;
  fixture_person_insert_batch_result *fixture_person_insert_result = NULL;
  type_bridge_iid_t *iid_argument = NULL;
  const char *directory = getenv("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE_DIR");
  const uint16_t remote_port = required_remote_port();
  fixture_person_create *person_create = NULL;
  fixture_person *inserted_person = NULL;
  fixture_person_ref *inserted_person_ref = NULL;
  fixture_employment_employee_player *employee_player = NULL;
  fixture_employment_create_args_v1_t employment_args = {0};
  fixture_employment_create *employment_create = NULL;
  fixture_employment *inserted_employment = NULL;
  fixture_query_session *session = NULL;
  fixture_employment_query_exact_binding *employment_binding = NULL;
  fixture_person_query_exact_binding *person_binding = NULL;
  fixture_employment_employee_query_role *employee_role = NULL;
  fixture_person_identifier_query_field *identifier_field = NULL;
  fixture_identifier *identifier = NULL;
  fixture_query_predicate *role_predicate = NULL;
  fixture_query_predicate *identifier_predicate = NULL;
  fixture_query_predicate *predicate = NULL;
  fixture_employment_query_exact_one_selection *employment_selection = NULL;
  fixture_person_query_exact_one_selection *person_selection = NULL;
  fixture_query *shape = NULL;
  fixture_query *query = NULL;
  fixture_query_rows_terminal *terminal = NULL;
  fixture_query_rows_result *direct_result = NULL;
  fixture_query_rows_result *remote_result = NULL;
  fixture_employment *direct_employment = NULL;
  fixture_person *direct_person = NULL;
  fixture_employment *remote_employment = NULL;
  fixture_person *remote_person = NULL;
  type_bridge_canonical_bytes_t *direct_entity_bytes = NULL;
  type_bridge_canonical_bytes_t *direct_relation_bytes = NULL;
  type_bridge_canonical_bytes_t *remote_entity_bytes = NULL;
  type_bridge_canonical_bytes_t *remote_relation_bytes = NULL;
  type_bridge_byte_view_t direct_entity_view = {0};
  type_bridge_byte_view_t direct_relation_view = {0};
  type_bridge_byte_view_t remote_entity_view = {0};
  type_bridge_byte_view_t remote_relation_view = {0};
  fixture_person *detached_person = NULL;
  fixture_person_ref *detached_person_ref = NULL;
  fixture_employment_employee_player *rebound_player = NULL;
  fixture_person_ref *rebound_person_ref = NULL;
  fixture_employment_create *rebound_create = NULL;
  fixture_employment *updated_employment = NULL;
  type_bridge_byte_view_t employment_iid = {0};
  uint8_t employment_iid_storage[256];
  uint64_t count_before = 0u;
  uint64_t count_after = 0u;
  caller_http_body_t advertisement = {0};
  caller_http_body_t response = {0};
  fixture_query_remote_context *remote_context = NULL;
  fixture_query_rows_remote_pending *pending = NULL;
  fixture_query_rows_remote_claim *claim = NULL;
  type_bridge_byte_view_t request = {0};
  size_t response_limit = 0u;
  size_t row_count = 0u;

  if (directory == NULL) return 0;
  CHECK(remote_port != 0u);
  CHECK(open_person_create(package, "v5-live-person", 70, &person_create,
                           out_diagnostics) == 0);
  CHECK(TEST_SINGLE_WRITE(fixture_person, insert, fixture_person_database_insert(database, person_create, NULL,  NULL,&fixture_person_insert_result, out_diagnostics), &inserted_person, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_reference(inserted_person, &inserted_person_ref,
                                 out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_player_from_person(
            inserted_person_ref, &employee_player, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  employment_args.struct_size = sizeof(employment_args);
  employment_args.version = FIXTURE_CREATE_ARGS_VERSION;
  employment_args.role_employee = employee_player;
  CHECK(fixture_employment_create_open(package, &employment_args,
                                       &employment_create, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(TEST_SINGLE_WRITE(fixture_employment, insert, fixture_employment_database_insert(
            database, employment_create, NULL,  NULL,&fixture_employment_insert_result,
            out_diagnostics), &inserted_employment, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_iid(inserted_employment, &employment_iid,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(employment_iid.length != 0u &&
        employment_iid.length <= sizeof(employment_iid_storage));
  memcpy(employment_iid_storage, employment_iid.data, employment_iid.length);
  employment_iid.data = employment_iid_storage;

  CHECK(fixture_query_session_open(package, &session, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_query_exact_binding_open(
            session, &employment_binding, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_binding_open(
            session, &person_binding, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_query_role_from_exact(
            employment_binding, &employee_role, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_query_role_links(
            employee_role,
            fixture_employment_employee_query_role_player_person_exact(
                person_binding),
            &role_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_from_exact(
            person_binding, &identifier_field, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_open(package, view_of("v5-live-person"), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_compare_value(
            identifier_field, TYPE_BRIDGE_QUERY_COMPARE_EQUAL, identifier,
            &identifier_predicate, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_and(role_predicate, identifier_predicate,
                                    &predicate, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_query_exact_one_selection_open(
            employment_binding, &employment_selection, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_selection_open(
            person_binding, &person_selection, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_positional_2(
            session,
            fixture_employment_query_exact_one_selection_ref(
                employment_selection),
            fixture_person_query_exact_one_selection_ref(person_selection),
            &shape, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_where(shape, predicate, &query, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_one(query, NULL, 0u, &terminal, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_database_query_execute_rows(
            database, terminal, NULL, NULL, &direct_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_result_row_count(
            fixture_query_rows_result_ref(direct_result), &row_count,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK &&
        row_count == 1u);
  CHECK(fixture_employment_query_exact_one_at(
            fixture_employment_query_exact_one_result_slot_v1_t_rows(
                direct_result, 0u),
            0u, &direct_employment, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_rows(direct_result,
                                                                  1u),
            0u, &direct_person, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_canonical_encode(direct_person, &direct_entity_bytes,
                                        out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_canonical_encode(
            direct_employment, &direct_relation_bytes, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_view(direct_entity_bytes,
                                         &direct_entity_view) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_view(direct_relation_bytes,
                                         &direct_relation_view) ==
        TYPE_BRIDGE_STATUS_OK);

  CHECK(caller_http_exchange(remote_port, "GET", "/v3/capabilities", NULL, 0u,
                             1024u * 1024u, &advertisement));
  CHECK(fixture_query_remote_context_open(
            package,
            (type_bridge_byte_view_t){advertisement.data,
                                      advertisement.length},
            NULL, &remote_context, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  free(advertisement.data);
  CHECK(fixture_query_remote_prepare_rows(remote_context, terminal, NULL,
                                          &pending, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_pending_request_bytes(pending, &request) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_pending_response_snapshot_limit(
            pending, &response_limit) == TYPE_BRIDGE_STATUS_OK);
  CHECK(caller_http_exchange(remote_port, "POST", "/v3/staged", request.data,
                             request.length, response_limit, &response));
  CHECK(fixture_query_rows_remote_pending_claim(
            pending, NULL, &claim, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_pending_close(&pending) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_remote_claim_decode(
            claim, NULL,
            (type_bridge_byte_view_t){response.data, response.length},
            &remote_result, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  free(response.data);
  CHECK(fixture_query_rows_remote_claim_close(&claim) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_query_exact_one_at(
            fixture_employment_query_exact_one_result_slot_v1_t_rows(
                remote_result, 0u),
            0u, &remote_employment, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_at(
            fixture_person_query_exact_one_result_slot_v1_t_rows(remote_result,
                                                                  1u),
            0u, &remote_person, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_canonical_encode(remote_person, &remote_entity_bytes,
                                        out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_canonical_encode(
            remote_employment, &remote_relation_bytes, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_view(remote_entity_bytes,
                                         &remote_entity_view) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_view(remote_relation_bytes,
                                         &remote_relation_view) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(direct_entity_view.length == remote_entity_view.length &&
        memcmp(direct_entity_view.data, remote_entity_view.data,
               direct_entity_view.length) == 0);
  CHECK(direct_relation_view.length == remote_relation_view.length &&
        memcmp(direct_relation_view.data, remote_relation_view.data,
               direct_relation_view.length) == 0);

  CHECK(fixture_person_canonical_decode(package, direct_entity_view,
                                        &detached_person, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_database_count(database, NULL,  NULL, &count_before,
                                          out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_reference(detached_person, &detached_person_ref,
                                 out_diagnostics) ==
        TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  CHECK(detached_person_ref == NULL &&
        execution_code_is(*out_diagnostics, "projected_snapshot_detached"));
  CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_database_count(database, NULL,  NULL, &count_after,
                                          out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count_after == count_before);

  CHECK(fixture_person_reference(direct_person, &rebound_person_ref,
                                 out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_player_from_person(
            rebound_person_ref, &rebound_player, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  employment_args.role_employee = rebound_player;
  CHECK(fixture_employment_create_open(package, &employment_args,
                                       &rebound_create, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(TEST_SINGLE_WRITE(fixture_employment, update, fixture_employment_database_update(
            database, checked_iid(employment_iid, &iid_argument), rebound_create, NULL,  NULL,&fixture_employment_update_result, out_diagnostics), &updated_employment, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(write_canonical_view(directory, "entity.bin", direct_entity_view));
  CHECK(write_canonical_view(directory, "relation.bin", direct_relation_view));

  CHECK(fixture_employment_database_delete_by_iid(
            database, checked_iid(employment_iid, &iid_argument), NULL,  NULL, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  {
    type_bridge_byte_view_t person_iid = {0};
    CHECK(fixture_person_iid(inserted_person, &person_iid, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_database_delete_by_iid(database, checked_iid(person_iid, &iid_argument), NULL,  NULL,
                                                out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_employment_close(&updated_employment) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_create_close(&rebound_create) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_player_close(&rebound_player) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&rebound_person_ref) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&detached_person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_close(&remote_relation_bytes) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_close(&remote_entity_bytes) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_close(&direct_relation_bytes) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_canonical_bytes_close(&direct_entity_bytes) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&remote_person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_close(&remote_employment) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&remote_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_remote_context_close(&remote_context) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&direct_person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_close(&direct_employment) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_result_close(&direct_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_rows_terminal_close(&terminal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&query) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_close(&shape) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_one_selection_close(&person_selection) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_query_exact_one_selection_close(
            &employment_selection) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&predicate) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&identifier_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_predicate_close(&role_predicate) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_identifier_query_field_close(&identifier_field) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_query_role_close(&employee_role) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_query_exact_binding_close(&person_binding) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_query_exact_binding_close(&employment_binding) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_query_session_close(&session) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_close(&inserted_employment) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_create_close(&employment_create) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_employment_employee_player_close(&employee_player) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&inserted_person_ref) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&inserted_person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_create_close(&person_create) == TYPE_BRIDGE_STATUS_OK);
  puts("Serialization C live codec direct/remote parity: passed");
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}
#endif

static int temporal_person_fields_match(
    const fixture_person *person,
    type_bridge_execution_diagnostics_t **diagnostics) {
  fixture_val_date *date = NULL;
  fixture_val_datetime *datetime = NULL;
  fixture_val_datetime_tz *timezone = NULL;
  fixture_val_duration *duration = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  CHECK(fixture_person_val_date(person, &date, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_value(date, &text, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "-0001-01-01"));
  CHECK(fixture_person_val_datetime(person, &datetime, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_value(datetime, &text, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "2024-01-01T00:00:00.123456789"));
  CHECK(fixture_person_val_datetime_tz(person, &timezone, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_value(timezone, &text, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "2024-01-01T00:00:00.123456789[Asia/Seoul]"));
  CHECK(fixture_person_val_duration(person, &duration, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_value(duration, &text, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(text, "P1M"));
  CHECK(fixture_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_close(&timezone) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int check_temporal_replacement_live(
    const type_bridge_schema_package_t *package, type_bridge_database_t *database,
    type_bridge_execution_diagnostics_t **diagnostics) {
  type_bridge_status_t write_status;
  fixture_person_insert_batch_result *fixture_person_insert_result = NULL;
  fixture_person_update_batch_result *fixture_person_update_result = NULL;
  fixture_person_create *input = NULL;
  fixture_person *person = NULL;
  type_bridge_iid_t *iid = NULL;
  uint8_t iid_storage[256];
  size_t iid_length = 0u;
  fixture_person_create_args_v1_t args = {0};
  fixture_score *score = NULL;
  fixture_score *observed_score = NULL;
  int64_t observed_score_value = 0;
  CHECK(open_person_create(package, "temporal-fidelity", 1, &input, diagnostics) == 0);
  CHECK(TEST_SINGLE_WRITE(fixture_person, insert,
      fixture_person_database_insert(database, input, NULL, NULL, &fixture_person_insert_result, diagnostics),
      &person, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_person_iid(person, iid_storage, sizeof(iid_storage), &iid_length, diagnostics) == 0);
  CHECK(type_bridge_iid_open((type_bridge_byte_view_t){iid_storage, iid_length}, &iid) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_create_close(&input) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_get_by_iid(database, iid, NULL, NULL, &person, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(temporal_person_fields_match(person, diagnostics) == 0);
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
#define RETAIN_TEMPORAL_FIELD(member, kind) \
  kind *member = NULL; \
  CHECK(fixture_person_##member(person, &member, diagnostics) == TYPE_BRIDGE_STATUS_OK); \
  args.field_##member = member
  RETAIN_TEMPORAL_FIELD(identifier, fixture_identifier);
  RETAIN_TEMPORAL_FIELD(val_bool, fixture_val_bool);
  RETAIN_TEMPORAL_FIELD(val_constrained, fixture_val_constrained);
  RETAIN_TEMPORAL_FIELD(val_date, fixture_val_date);
  RETAIN_TEMPORAL_FIELD(val_datetime, fixture_val_datetime);
  RETAIN_TEMPORAL_FIELD(val_datetime_tz, fixture_val_datetime_tz);
  RETAIN_TEMPORAL_FIELD(val_decimal, fixture_val_decimal);
  RETAIN_TEMPORAL_FIELD(val_double, fixture_val_double);
  RETAIN_TEMPORAL_FIELD(val_duration, fixture_val_duration);
#undef RETAIN_TEMPORAL_FIELD
  CHECK(fixture_score_open(package, 2, &score, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  args.field_score = score;
  CHECK(fixture_person_create_open(package, &args, &input, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(TEST_SINGLE_WRITE(fixture_person, update,
      fixture_person_database_update(database, iid, input, NULL, NULL, &fixture_person_update_result, diagnostics),
      &person, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(temporal_person_fields_match(person, diagnostics) == 0);
  CHECK(fixture_person_score(person, &observed_score, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_value(observed_score, &observed_score_value, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(observed_score_value == 2);
  CHECK(fixture_score_close(&observed_score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_create_close(&input) == TYPE_BRIDGE_STATUS_OK);
#define RELEASE_TEMPORAL_FIELD(member, kind) CHECK(kind##_close(&member) == TYPE_BRIDGE_STATUS_OK)
  RELEASE_TEMPORAL_FIELD(identifier, fixture_identifier);
  RELEASE_TEMPORAL_FIELD(val_bool, fixture_val_bool);
  RELEASE_TEMPORAL_FIELD(val_constrained, fixture_val_constrained);
  RELEASE_TEMPORAL_FIELD(val_date, fixture_val_date);
  RELEASE_TEMPORAL_FIELD(val_datetime, fixture_val_datetime);
  RELEASE_TEMPORAL_FIELD(val_datetime_tz, fixture_val_datetime_tz);
  RELEASE_TEMPORAL_FIELD(val_decimal, fixture_val_decimal);
  RELEASE_TEMPORAL_FIELD(val_double, fixture_val_double);
  RELEASE_TEMPORAL_FIELD(val_duration, fixture_val_duration);
#undef RELEASE_TEMPORAL_FIELD
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_delete_by_iid(database, iid, NULL, NULL, diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_iid_close(&iid) == TYPE_BRIDGE_STATUS_OK);
  puts("P4 temporal replacement fidelity: passed");
  return 0;
}

int main(void) {
  type_bridge_status_t write_status;
  fixture_employee_insert_batch_result *fixture_employee_insert_result = NULL;
  fixture_manager_insert_batch_result *fixture_manager_insert_result = NULL;
  fixture_membership_insert_batch_result *fixture_membership_insert_result = NULL;
  fixture_membership_put_batch_result *fixture_membership_put_result = NULL;
  fixture_membership_update_batch_result *fixture_membership_update_result = NULL;
  fixture_network_link_insert_batch_result *fixture_network_link_insert_result = NULL;
  fixture_person_insert_batch_result *fixture_person_insert_result = NULL;
  fixture_person_put_batch_result *fixture_person_put_result = NULL;
  fixture_person_update_batch_result *fixture_person_update_result = NULL;
  type_bridge_iid_t *iid_argument = NULL;
  const char *address = getenv("TYPEDB_ADDRESS");
  const char *database_name = getenv("TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE");
  const char *username = getenv("TYPEDB_USERNAME");
  const char *password = getenv("TYPEDB_PASSWORD");
  /* The harness selects the server from the SDK profile matrix. */
  const char *expected_server_version =
      getenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION");
  const uint32_t http_port = required_http_port();
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *package_diagnostics = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_read_transaction_t *read_tx = NULL;
  type_bridge_write_transaction_t *write_tx = NULL;
  fixture_person_create *ada_create = NULL;
  fixture_person_create *ada_update = NULL;
  fixture_person_create *ada_tx_update = NULL;
  fixture_person_create *bob_create = NULL;
  fixture_person_create *cara_create = NULL;
  fixture_person_create *dana_create = NULL;
  fixture_employee_create *query_employee_create = NULL;
  fixture_manager_create *query_manager_create = NULL;
  fixture_membership_create *query_membership_create = NULL;
  fixture_network_link_create *query_network_link_create = NULL;
  fixture_membership_create *ada_membership_create = NULL;
  fixture_membership_create *cara_membership_create = NULL;
  fixture_robot_create *robot_create = NULL;
  fixture_robot_create_args_v1_t robot_args = {0};
  fixture_robot_id *robot_id = NULL;
  fixture_val_constrained *robot_constrained = NULL;
  fixture_person *person = NULL;
  fixture_employee *query_employee = NULL;
  fixture_manager *query_manager = NULL;
  fixture_membership *membership = NULL;
  fixture_network_link *query_network_link = NULL;
  uint8_t ada_iid_storage[256];
  uint8_t bob_iid_storage[256];
  uint8_t cara_iid_storage[256];
  uint8_t dana_iid_storage[256];
  uint8_t query_employee_iid_storage[256];
  uint8_t query_manager_iid_storage[256];
  uint8_t query_membership_iid_storage[256];
  uint8_t query_network_link_iid_storage[256];
  uint8_t membership_one_iid_storage[256];
  uint8_t membership_two_iid_storage[256];
  uint8_t membership_three_iid_storage[256];
  uint8_t membership_four_iid_storage[256];
  size_t ada_iid_length = 0u;
  size_t bob_iid_length = 0u;
  size_t cara_iid_length = 0u;
  size_t dana_iid_length = 0u;
  size_t query_employee_iid_length = 0u;
  size_t query_manager_iid_length = 0u;
  size_t query_membership_iid_length = 0u;
  size_t query_network_link_iid_length = 0u;
  size_t membership_one_iid_length = 0u;
  size_t membership_two_iid_length = 0u;
  size_t membership_three_iid_length = 0u;
  size_t membership_four_iid_length = 0u;
  char entity_lifecycle_key[64] = {0};
  char relation_lifecycle_player_key[64] = {0};
  int entity_created = 0;
  int entity_read_after_create = 0;
  int entity_deleted = 0;
  int relation_created = 0;
  int relation_deleted = 0;
  uint64_t count = 0u;
  type_bridge_byte_view_t version = {NULL, 0u};
  type_bridge_runtime_config_v1_t runtime_config = {
      sizeof(type_bridge_runtime_config_v1_t),
      TYPE_BRIDGE_RUNTIME_CONFIG_VERSION,
      TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN,
      0u,
      {0u, 0u, 0u, 0u}};
  type_bridge_database_config_t database_config;

  CHECK(address != NULL && address[0] != '\0');
  CHECK(expected_server_version != NULL &&
        expected_server_version[0] != '\0');
  CHECK(database_name != NULL && database_name[0] != '\0');
  CHECK(username != NULL && username[0] != '\0');
  CHECK(password != NULL);
  CHECK(http_port != 0u);
  memset(&database_config, 0, sizeof(database_config));
  database_config.struct_size = sizeof(database_config);
  database_config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  database_config.address = view_of(address);
  database_config.database = view_of(database_name);
  database_config.username = view_of(username);
  database_config.password = view_of(password);
  database_config.http_port = http_port;
  database_config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;

  CHECK(fixture_schema_package_open(&package, &package_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(package != NULL && package_diagnostics == NULL);
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_open(runtime, package, &database_config, NULL,
                                     &database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_server_version(database, &version) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(version, expected_server_version));
#ifdef TYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC
  CHECK(run_sdk_serialization_live_codec(package, database, &diagnostics) == 0);
  CHECK(type_bridge_database_close(&database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_runtime_close(&runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  CHECK(database == NULL && runtime == NULL && package == NULL &&
        diagnostics == NULL);
  return 0;
#endif
  CHECK(check_temporal_replacement_live(package, database, &diagnostics) == 0);


  CHECK(fixture_robot_id_open(package, 7, &robot_id, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_open(package, 10, &robot_constrained,
                                      &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  robot_args.struct_size = sizeof(robot_args);
  robot_args.version = FIXTURE_CREATE_ARGS_VERSION;
  robot_args.field_robot_id = robot_id;
  robot_args.field_val_constrained = robot_constrained;
  CHECK(fixture_robot_create_open(package, &robot_args, &robot_create,
                                  &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_id_close(&robot_id) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_close(&robot_constrained) ==
        TYPE_BRIDGE_STATUS_OK);
  fixture_person_insert_result = (fixture_person_insert_batch_result *)(uintptr_t)1u;
  CHECK(fixture_person_database_insert(
            database, (const fixture_person_create *)robot_create, NULL, NULL,
            &fixture_person_insert_result, &diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  CHECK(fixture_person_insert_result == NULL && diagnostics != NULL);
  CHECK(execution_code_is(diagnostics, "c_entity_create_model_mismatch"));
  CHECK(type_bridge_execution_diagnostics_close(&diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_count(database, NULL,  NULL, &count, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 0u);
  CHECK(fixture_robot_database_count(database, NULL,  NULL, &count, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 0u);
  CHECK(fixture_robot_create_close(&robot_create) == TYPE_BRIDGE_STATUS_OK);
  puts("P4 explicit create cast rejected pre-I/O: passed");

  CHECK(open_person_create(package, "query-ada", 36, &ada_create, &diagnostics) ==
        0);
  CHECK(TEST_SINGLE_WRITE(fixture_person, insert, fixture_person_database_insert(database, ada_create, NULL,  NULL,&fixture_person_insert_result,
                                       &diagnostics), &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  entity_created = 1;
  CHECK(check_person(person, "query-ada", 36, &diagnostics) == 0);
  CHECK(read_query_person_identifier(person, entity_lifecycle_key,
                                     sizeof(entity_lifecycle_key),
                                     &diagnostics) == 0);
  CHECK(copy_person_iid(person, ada_iid_storage, sizeof(ada_iid_storage),
                        &ada_iid_length, &diagnostics) == 0);
  CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_create_close(&ada_create) == TYPE_BRIDGE_STATUS_OK);
  puts("P4 database insert: passed");

  {
    const type_bridge_byte_view_t ada_iid = {ada_iid_storage, ada_iid_length};
    CHECK(check_reference_constructors(package, ada_iid, &diagnostics) == 0);
    puts("P4 nominal references: passed");
    CHECK(fixture_person_database_get_by_iid(database, checked_iid(ada_iid, &iid_argument), NULL,  NULL, &person,
                                             &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_person(person, "query-ada", 36, &diagnostics) == 0);
    entity_read_after_create = 1;
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 database get: passed");
    CHECK(fixture_person_database_count(database, NULL,  NULL, &count, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 1u);
    puts("P4 database count: passed");

    CHECK(open_person_create(package, "query-ada", 37, &ada_update, &diagnostics) ==
          0);
    CHECK(TEST_SINGLE_WRITE(fixture_person, update, fixture_person_database_update(database, checked_iid(ada_iid, &iid_argument), ada_update, NULL,  NULL,&fixture_person_update_result, &diagnostics), &person, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_person(person, "query-ada", 37, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_create_close(&ada_update) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 database update: passed");

    CHECK(open_person_create(package, "query-ada", 38, &ada_tx_update,
                             &diagnostics) == 0);
    CHECK(open_person_create(package, "bob", 20, &bob_create, &diagnostics) ==
          0);
    CHECK(open_person_create(package, "cara", 25, &cara_create,
                             &diagnostics) == 0);
    CHECK(type_bridge_write_transaction_open(database, NULL,  NULL, &write_tx,
                                             &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(TEST_SINGLE_WRITE(fixture_person, insert, fixture_person_write_transaction_insert(
              write_tx, bob_create, NULL,  NULL,&fixture_person_insert_result, &diagnostics), &person, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(copy_person_iid(person, bob_iid_storage, sizeof(bob_iid_storage),
                          &bob_iid_length, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_create_close(&bob_create) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 write transaction insert: passed");

    CHECK(TEST_SINGLE_WRITE(fixture_person, put, fixture_person_write_transaction_put(
              write_tx, cara_create, NULL,  NULL,&fixture_person_put_result, &diagnostics), &person, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(copy_person_iid(person, cara_iid_storage, sizeof(cara_iid_storage),
                          &cara_iid_length, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_create_close(&cara_create) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 write transaction put: passed");

    CHECK(fixture_person_write_transaction_get_by_iid(
              write_tx, checked_iid(ada_iid, &iid_argument), NULL,  NULL, &person, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_person(person, "query-ada", 37, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 write transaction get: passed");

    CHECK(TEST_SINGLE_WRITE(fixture_person, update, fixture_person_write_transaction_update(
              write_tx, checked_iid(ada_iid, &iid_argument), ada_tx_update, NULL,  NULL,&fixture_person_update_result,
              &diagnostics), &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(check_person(person, "query-ada", 38, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_create_close(&ada_tx_update) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("P4 write transaction update: passed");

    {
      const type_bridge_byte_view_t bob_iid = {bob_iid_storage,
                                               bob_iid_length};
      CHECK(fixture_person_write_transaction_delete_by_iid(
                write_tx, checked_iid(bob_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
    }
    puts("P4 write transaction delete: passed");
    CHECK(fixture_person_write_transaction_count(write_tx, NULL,  NULL, &count,
                                                  &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 2u);
    puts("P4 write transaction count: passed");
    CHECK(type_bridge_write_transaction_commit(&write_tx, NULL,  NULL,
                                               &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(write_tx == NULL && diagnostics == NULL);

    CHECK(type_bridge_read_transaction_open(database, NULL,  NULL, &read_tx,
                                            &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_read_transaction_get_by_iid(
              read_tx, checked_iid(ada_iid, &iid_argument), NULL,  NULL, &person, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(check_person(person, "query-ada", 38, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 read transaction get: passed");
    CHECK(fixture_person_read_transaction_count(read_tx, NULL,  NULL, &count,
                                                 &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(count == 2u);
    puts("P4 read transaction count: passed");
    CHECK(type_bridge_read_transaction_close(&read_tx, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(read_tx == NULL && diagnostics == NULL);

    CHECK(open_person_create(package, "query-dana", 45, &dana_create,
                             &diagnostics) == 0);
    CHECK(TEST_SINGLE_WRITE(fixture_person, put, fixture_person_database_put(database, dana_create, NULL,  NULL,&fixture_person_put_result,
                                      &diagnostics), &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(copy_person_iid(person, dana_iid_storage, sizeof(dana_iid_storage),
                          &dana_iid_length, &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_person_create_close(&dana_create) == TYPE_BRIDGE_STATUS_OK);
    puts("P4 database put: passed");

    CHECK(open_employee_create(package, "query-employee", 3,
                               &query_employee_create, &diagnostics) == 0);
    CHECK(TEST_SINGLE_WRITE(fixture_employee, insert, fixture_employee_database_insert(
              database, query_employee_create, NULL,  NULL,&fixture_employee_insert_result,
              &diagnostics), &query_employee, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    {
      type_bridge_byte_view_t iid = {NULL, 0u};
      CHECK(fixture_employee_iid(query_employee, &iid, &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(iid.data != NULL && iid.length != 0u &&
            iid.length <= sizeof(query_employee_iid_storage));
      memcpy(query_employee_iid_storage, iid.data, iid.length);
      query_employee_iid_length = iid.length;
    }
    CHECK(fixture_employee_close(&query_employee) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_create_close(&query_employee_create) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(open_manager_create(package, "query-manager", 5,
                              &query_manager_create, &diagnostics) == 0);
    CHECK(TEST_SINGLE_WRITE(fixture_manager, insert, fixture_manager_database_insert(
              database, query_manager_create, NULL,  NULL,&fixture_manager_insert_result,
              &diagnostics), &query_manager, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    {
      type_bridge_byte_view_t iid = {NULL, 0u};
      CHECK(fixture_manager_iid(query_manager, &iid, &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(iid.data != NULL && iid.length != 0u &&
            iid.length <= sizeof(query_manager_iid_storage));
      memcpy(query_manager_iid_storage, iid.data, iid.length);
      query_manager_iid_length = iid.length;
    }
    CHECK(fixture_manager_close(&query_manager) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_manager_create_close(&query_manager_create) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(open_membership_create(package, ada_iid, &query_membership_create,
                                 &diagnostics) == 0);
    CHECK(TEST_SINGLE_WRITE(fixture_membership, insert, fixture_membership_database_insert(
              database, query_membership_create, NULL,  NULL,&fixture_membership_insert_result,
              &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    relation_created = 1;
    CHECK(fixture_person_database_get_by_iid(database, checked_iid(ada_iid, &iid_argument), NULL,  NULL, &person,
                                             &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(read_query_person_identifier(person, relation_lifecycle_player_key,
                                       sizeof(relation_lifecycle_player_key),
                                       &diagnostics) == 0);
    CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);
    CHECK(copy_membership_iid(membership, query_membership_iid_storage,
                              sizeof(query_membership_iid_storage),
                              &query_membership_iid_length, &diagnostics) == 0);
    CHECK(fixture_membership_close(&membership) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_create_close(&query_membership_create) ==
          TYPE_BRIDGE_STATUS_OK);

    CHECK(open_network_link_create(package, ada_iid,
                                   (type_bridge_byte_view_t){dana_iid_storage,
                                                             dana_iid_length},
                                   &query_network_link_create,
                                   &diagnostics) == 0);
    CHECK(TEST_SINGLE_WRITE(fixture_network_link, insert, fixture_network_link_database_insert(
              database, query_network_link_create, NULL,  NULL,&fixture_network_link_insert_result,
              &diagnostics), &query_network_link, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    {
      type_bridge_byte_view_t iid = {NULL, 0u};
      CHECK(fixture_network_link_iid(query_network_link, &iid,
                                      &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(iid.data != NULL && iid.length != 0u &&
            iid.length <= sizeof(query_network_link_iid_storage));
      memcpy(query_network_link_iid_storage, iid.data, iid.length);
      query_network_link_iid_length = iid.length;
    }
    CHECK(fixture_network_link_close(&query_network_link) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_network_link_create_close(&query_network_link_create) ==
          TYPE_BRIDGE_STATUS_OK);
    puts("C14/C16/C17 query fixture subtype and relation data: passed");

    CHECK(run_typed_query_function_and_remote(
              package, database, ada_iid,
              (type_bridge_byte_view_t){dana_iid_storage, dana_iid_length},
              (type_bridge_byte_view_t){query_membership_iid_storage,
                                        query_membership_iid_length},
              (type_bridge_byte_view_t){query_network_link_iid_storage,
                                        query_network_link_iid_length},
                                              &diagnostics) == 0);

    CHECK(fixture_network_link_database_delete_by_iid(
              database, checked_iid((type_bridge_byte_view_t){query_network_link_iid_storage,
                                        query_network_link_iid_length}, &iid_argument), NULL,
              NULL, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_membership_database_delete_by_iid(
              database, checked_iid((type_bridge_byte_view_t){query_membership_iid_storage,
                                        query_membership_iid_length}, &iid_argument), NULL,
              NULL, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    relation_deleted = 1;
    CHECK(emit_observationf(
        "relation_lifecycle", "direct_runtime",
        "{\"created\":%s,\"deleted\":%s,\"model\":\"membership\","
        "\"player_key\":\"%s\",\"role\":\"member\"}",
        relation_created ? "true" : "false",
        relation_deleted ? "true" : "false", relation_lifecycle_player_key));
    CHECK(fixture_manager_database_delete_by_iid(
              database, checked_iid((type_bridge_byte_view_t){query_manager_iid_storage,
                                        query_manager_iid_length}, &iid_argument), NULL,
              NULL, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_employee_database_delete_by_iid(
              database, checked_iid((type_bridge_byte_view_t){query_employee_iid_storage,
                                        query_employee_iid_length}, &iid_argument), NULL,
              NULL, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    puts("C14/C16/C17 query fixture cleanup: passed");

    {
      const type_bridge_byte_view_t cara_iid = {cara_iid_storage,
                                                cara_iid_length};
      type_bridge_byte_view_t actual_iid = {NULL, 0u};
      fixture_membership_ref *membership_reference = NULL;

      CHECK(open_membership_create(package, ada_iid,
                                   &ada_membership_create, &diagnostics) == 0);
      CHECK(open_membership_create(package, cara_iid,
                                   &cara_membership_create, &diagnostics) == 0);
      puts("P5 generated Person role-player unions: passed");

      CHECK(TEST_SINGLE_WRITE(fixture_membership, insert, fixture_membership_database_insert(
                database, ada_membership_create, NULL,  NULL,&fixture_membership_insert_result,
                &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
      CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
      CHECK(copy_membership_iid(
                membership, membership_one_iid_storage,
                sizeof(membership_one_iid_storage),
                &membership_one_iid_length, &diagnostics) == 0);
      CHECK(fixture_membership_close(&membership) == TYPE_BRIDGE_STATUS_OK);
      puts("P5 database relation insert: passed");

      {
        const type_bridge_byte_view_t membership_one_iid = {
            membership_one_iid_storage, membership_one_iid_length};
        CHECK(fixture_membership_ref_from_iid(
                  package, membership_one_iid, &membership_reference,
                  &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_membership_ref_iid(membership_reference, &actual_iid,
                                         &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(actual_iid.length == membership_one_iid.length &&
              memcmp(actual_iid.data, membership_one_iid.data,
                     membership_one_iid.length) == 0);
        CHECK(fixture_membership_ref_close(&membership_reference) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 nominal relation reference: passed");

        CHECK(fixture_membership_database_get_by_iid(
                  database, checked_iid(membership_one_iid, &iid_argument), NULL,  NULL, &membership,
                  &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 database relation get: passed");
        CHECK(fixture_membership_database_count(database, NULL,  NULL, &count,
                                                &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(count == 1u);
        puts("P5 database relation count: passed");

        CHECK(TEST_SINGLE_WRITE(fixture_membership, update, fixture_membership_database_update(
                  database, checked_iid(membership_one_iid, &iid_argument), cara_membership_create, NULL,  NULL,&fixture_membership_update_result, &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, cara_iid, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 database relation update: passed");

        CHECK(TEST_SINGLE_WRITE(fixture_membership, put, fixture_membership_database_put(
                  database, ada_membership_create, NULL,  NULL,&fixture_membership_put_result,
                  &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
        CHECK(copy_membership_iid(
                  membership, membership_two_iid_storage,
                  sizeof(membership_two_iid_storage),
                  &membership_two_iid_length, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 database relation put: passed");

        CHECK(type_bridge_write_transaction_open(database, NULL,  NULL, &write_tx,
                                                 &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(TEST_SINGLE_WRITE(fixture_membership, insert, fixture_membership_write_transaction_insert(
                  write_tx, ada_membership_create, NULL,  NULL,&fixture_membership_insert_result,
                  &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
        CHECK(copy_membership_iid(
                  membership, membership_three_iid_storage,
                  sizeof(membership_three_iid_storage),
                  &membership_three_iid_length, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 write transaction relation insert: passed");

        CHECK(TEST_SINGLE_WRITE(fixture_membership, put, fixture_membership_write_transaction_put(
                  write_tx, cara_membership_create, NULL,  NULL,&fixture_membership_put_result,
                  &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, cara_iid, &diagnostics) == 0);
        CHECK(copy_membership_iid(
                  membership, membership_four_iid_storage,
                  sizeof(membership_four_iid_storage),
                  &membership_four_iid_length, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 write transaction relation put: passed");

        CHECK(fixture_membership_write_transaction_get_by_iid(
                  write_tx, checked_iid(membership_one_iid, &iid_argument), NULL,  NULL, &membership,
                  &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, cara_iid, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 write transaction relation get: passed");

        CHECK(TEST_SINGLE_WRITE(fixture_membership, update, fixture_membership_write_transaction_update(
                  write_tx, checked_iid(membership_one_iid, &iid_argument), ada_membership_create, NULL,  NULL,&fixture_membership_update_result, &diagnostics), &membership, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 write transaction relation update: passed");

        {
          const type_bridge_byte_view_t membership_three_iid = {
              membership_three_iid_storage, membership_three_iid_length};
          CHECK(fixture_membership_write_transaction_delete_by_iid(
                    write_tx, checked_iid(membership_three_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
        }
        puts("P5 write transaction relation delete: passed");
        CHECK(fixture_membership_write_transaction_count(
                  write_tx, NULL,  NULL, &count, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        /* The keyless cara put matched the first membership instead of
         * inserting a fourth, so two remain after the delete. */
        CHECK(count == 2u);
        puts("P5 write transaction relation count: passed");
        CHECK(type_bridge_write_transaction_commit(&write_tx, NULL,  NULL,
                                                   &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(write_tx == NULL && diagnostics == NULL);

        CHECK(type_bridge_read_transaction_open(database, NULL,  NULL, &read_tx,
                                                &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(fixture_membership_read_transaction_get_by_iid(
                  read_tx, checked_iid(membership_one_iid, &iid_argument), NULL,  NULL, &membership,
                  &diagnostics) == TYPE_BRIDGE_STATUS_OK);
        CHECK(check_membership(membership, ada_iid, &diagnostics) == 0);
        CHECK(fixture_membership_close(&membership) ==
              TYPE_BRIDGE_STATUS_OK);
        puts("P5 read transaction relation get: passed");
        CHECK(fixture_membership_read_transaction_count(
                  read_tx, NULL,  NULL, &count, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(count == 2u);
        puts("P5 read transaction relation count: passed");
        CHECK(type_bridge_read_transaction_close(&read_tx, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        CHECK(read_tx == NULL && diagnostics == NULL);

        CHECK(fixture_membership_database_delete_by_iid(
                  database, checked_iid(membership_one_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
        {
          const type_bridge_byte_view_t membership_two_iid = {
              membership_two_iid_storage, membership_two_iid_length};
          const type_bridge_byte_view_t membership_four_iid = {
              membership_four_iid_storage, membership_four_iid_length};
          CHECK(fixture_membership_database_delete_by_iid(
                    database, checked_iid(membership_two_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
          CHECK(fixture_membership_database_delete_by_iid(
                    database, checked_iid(membership_four_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
          CHECK(fixture_membership_database_delete_by_iid(
                    database, checked_iid(membership_four_iid, &iid_argument), NULL,  NULL, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
        }
        puts("P5 database relation delete and repeated delete: passed");
      }

      CHECK(fixture_membership_database_count(database, NULL,  NULL, &count,
                                              &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(count == 0u);
      puts("P5 final relation count zero: passed");
      CHECK(fixture_membership_create_close(&cara_membership_create) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_membership_create_close(&ada_membership_create) ==
            TYPE_BRIDGE_STATUS_OK);
      puts("P5 generated C relation CRUD journey: passed");
    }

    CHECK(fixture_person_database_delete_by_iid(database, checked_iid(ada_iid, &iid_argument), NULL,  NULL,
                                                &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    entity_deleted = 1;
    {
      const type_bridge_byte_view_t cara_iid = {cara_iid_storage,
                                                cara_iid_length};
      const type_bridge_byte_view_t dana_iid = {dana_iid_storage,
                                                dana_iid_length};
      CHECK(fixture_person_database_delete_by_iid(database, checked_iid(cara_iid, &iid_argument), NULL,  NULL,
                                                  &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_person_database_delete_by_iid(database, checked_iid(dana_iid, &iid_argument), NULL,  NULL,
                                                  &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
      CHECK(fixture_person_database_delete_by_iid(database, checked_iid(dana_iid, &iid_argument), NULL,  NULL,
                                                  &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
    }
    puts("P4 database delete and repeated delete: passed");
  }

  CHECK(fixture_person_database_count(database, NULL,  NULL, &count, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(count == 0u);
  CHECK(emit_observationf(
      "entity_lifecycle", "direct_runtime",
      "{\"created\":%s,\"deleted\":%s,\"key\":\"%s\","
      "\"model\":\"person\",\"read_after_create\":%s}",
      entity_created ? "true" : "false", entity_deleted ? "true" : "false",
      entity_lifecycle_key, entity_read_after_create ? "true" : "false"));
  puts("P4 final database count zero: passed");
  CHECK(type_bridge_database_close(&database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_runtime_close(&runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  CHECK(database == NULL && runtime == NULL && package == NULL &&
        diagnostics == NULL);
  puts("P4 generated C entity CRUD journey: passed");
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}
