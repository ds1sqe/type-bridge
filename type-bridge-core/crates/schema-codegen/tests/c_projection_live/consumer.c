#define _POSIX_C_SOURCE 200809L

/* The legacy authoring layers until the Serialization lane moves to steps. */
#define TYPE_BRIDGE_C_LEGACY_V2 1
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

/* consumer_steps.c: the step statements, in a unit of their own. */
int sdk_steps_temporal_replacement(const type_bridge_database_t *database);
int sdk_steps_crud_setup(const type_bridge_database_t *database);
int sdk_steps_queries(const type_bridge_schema_package_t *package);
int sdk_steps_crud_finish(void);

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

#ifdef TYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC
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

/* The Serialization codec lane's person; the CRUD lanes write theirs on
 * steps (consumer_steps.c). */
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
  type_bridge_byte_view_t employment_iid = {0};
  uint8_t employment_iid_storage[256];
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

int main(void) {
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
  CHECK(sdk_steps_temporal_replacement(database));
  CHECK(sdk_steps_crud_setup(database));
  CHECK(sdk_steps_queries(package));
  CHECK(sdk_steps_crud_finish());
  CHECK(type_bridge_database_close(&database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_runtime_close(&runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  CHECK(database == NULL && runtime == NULL && package == NULL &&
        diagnostics == NULL);
  return 0;
}
