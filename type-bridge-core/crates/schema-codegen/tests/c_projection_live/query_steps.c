/* The Models journey's runtime lanes on step statements. This unit includes
 * the generated step layer, which the legacy layers of query_consumer.c
 * replace; both are static inline, so the two units link into one program.
 * Each lane prints its observation as one TYPE_BRIDGE_C_FACT line, measured
 * from what TypeDB answered; the harness compares it with the journey. */
#include <inttypes.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

int sdk_models_step_lanes(const type_bridge_database_t *database);

static type_bridge_execution_diagnostics_t *diagnostics = NULL;

static int failed(int line) {
  type_bridge_execution_diagnostic_view_v1_t view;
  memset(&view, 0, sizeof(view));
  fprintf(stderr, "Models step lane check failed at line %d\n", line);
  if (diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &view) ==
          TYPE_BRIDGE_STATUS_OK) {
    fprintf(stderr, "  %.*s: %.*s\n", (int)view.code.length,
            (const char *)view.code.data, (int)view.message.length,
            (const char *)view.message.data);
  }
  return line;
}

#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) return failed(__LINE__);                                 \
  } while (0)
#define OK(call) CHECK((call) == TYPE_BRIDGE_STATUS_OK)
#define LANE(call)                                                             \
  do {                                                                         \
    const int lane_line = (call);                                              \
    if (lane_line != 0) {                                                      \
      fprintf(stderr, "  from line %d\n", __LINE__);                          \
      return lane_line;                                                        \
    }                                                                          \
  } while (0)

static type_bridge_byte_view_t view_of(const char *text) {
  type_bridge_byte_view_t view;
  view.data = (const uint8_t *)text;
  view.length = strlen(text);
  return view;
}

/* The plan twins' labels and records. Only the C17 program writes them: the
 * C++17 program runs the same lanes after it, and a call has one plan. */
static void plan_mark(const char *name) {
#ifndef __cplusplus
  const char *path = getenv("TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL");
  if (path != NULL) {
    FILE *file = fopen(path, "w");
    if (file == NULL) abort();
    if (*name != '\0' && strchr(name, '.') == NULL)
      fputs("unkeyed_entity_iid_lifecycle.", file);
    if (fputs(name, file) < 0 || fclose(file) != 0) abort();
  }
#else
  (void)name;
#endif
}

static void plan_identity(const char *name, const char *iid) {
#ifndef __cplusplus
  const char *path = getenv("TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS");
  if (path != NULL) {
    FILE *file = fopen(path, "a");
    if (file == NULL || fprintf(file, "[\"%s\",\"%s\"]\n", name, iid) < 0 ||
        fclose(file) != 0)
      abort();
  }
#else
  (void)name;
  (void)iid;
#endif
}

/* An observation as compact JSON text. */
typedef struct json_text {
  char text[2048];
  size_t length;
  int overflow;
} json_text_t;

static void put(json_text_t *json, const char *format, ...) {
  va_list arguments;
  int written;
  const size_t room = sizeof(json->text) - json->length;
  va_start(arguments, format);
  written = vsnprintf(json->text + json->length, room, format, arguments);
  va_end(arguments);
  if (written < 0 || (size_t)written >= room) {
    json->overflow = 1;
  } else {
    json->length += (size_t)written;
  }
}

static void put_keys(json_text_t *json, const char *const *keys, size_t count) {
  size_t index;
  put(json, "[");
  for (index = 0u; index < count; ++index)
    put(json, "%s\"%s\"", index == 0u ? "" : ",", keys[index]);
  put(json, "]");
}

static int fact(const char *observation_ref, const char *proof_kind,
                const json_text_t *json) {
  CHECK(!json->overflow);
  CHECK(printf("TYPE_BRIDGE_C_FACT\t%s\t%s\t%.*s\n", observation_ref,
               proof_kind, (int)json->length, json->text) > 0);
  return 0;
}

static const char *category_name(uint32_t category) {
  switch (category) {
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT: return "invalid_input";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_UNSUPPORTED_CAPABILITY: return "unsupported_capability";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT: return "resource_limit";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INTEGRITY: return "integrity";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PROVIDER: return "provider";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_TRANSACTION: return "transaction";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CANCELLED: return "cancelled";
  case TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CARDINALITY: return "cardinality";
  default: return "other";
  }
}

/* The refusal the last call left, as `"category":..,"code":..`, then the
 * diagnostics are released. */
static int put_cause(json_text_t *json) {
  type_bridge_execution_diagnostic_view_v1_t view;
  memset(&view, 0, sizeof(view));
  CHECK(diagnostics != NULL);
  OK(type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &view));
  put(json, "\"category\":\"%s\",\"code\":\"%.*s\"", category_name(view.category),
      (int)view.code.length, (const char *)view.code.data);
  OK(type_bridge_execution_diagnostics_close(&diagnostics));
  return 0;
}

/* Provider exchanges, counted from the database's debug records. */
static void TYPE_BRIDGE_CALL count_provider(type_bridge_byte_view_t event,
                                            void *context) {
  static const char name[] = "\"name\":\"type_bridge.io.provider\"";
  const size_t length = sizeof(name) - 1u;
  size_t index;
  for (index = 0u; index + length <= event.length; ++index) {
    if (memcmp(event.data + index, name, length) == 0) {
      ++*(size_t *)context;
      return;
    }
  }
}

typedef struct iid_text {
  char text[96];
} iid_text_t;

static int copy_iid(const char *iid, iid_text_t *out) {
  const size_t length = iid == NULL ? 0u : strlen(iid);
  CHECK(length > 0u && length < sizeof(out->text));
  memcpy(out->text, iid, length + 1u);
  return 0;
}

/* The condition that `binding` is one of `iids`. */
static tb_cond_t iid_in(type_bridge_plan_builder_t *p, uint32_t binding,
                        const iid_text_t *iids, size_t count) {
  type_bridge_iid_t *owned[2] = {NULL, NULL};
  const type_bridge_iid_t *borrowed[2] = {NULL, NULL};
  tb_cond_t condition;
  size_t index;
  if (count > 2u) abort();
  for (index = 0u; index < count; ++index) {
    if (type_bridge_iid_open(view_of(iids[index].text), &owned[index]) !=
        TYPE_BRIDGE_STATUS_OK)
      abort();
    borrowed[index] = owned[index];
  }
  condition = type_bridge_plan_step_iid_in(p, binding, borrowed, count);
  for (index = 0u; index < count; ++index) type_bridge_iid_close(&owned[index]);
  return condition;
}

/* Fire `count` steps and keep the rows. */
static int fire(const type_bridge_database_t *database, int write,
                type_bridge_plan_builder_t *p, const tb_step_t *steps,
                size_t count, uint32_t result, type_bridge_rows_result_t **rows) {
  OK(write ? type_bridge_database_write(database, p, steps, count, result, rows,
                                        &diagnostics)
           : type_bridge_database_read(database, p, steps, count, result, rows,
                                       &diagnostics));
  return 0;
}

static int read_count(type_bridge_rows_result_t **rows, int64_t *out) {
  OK(type_bridge_rows_result_integer_64(*rows, 0u, 0u, out, &diagnostics));
  type_bridge_rows_result_free(rows);
  return 0;
}

static int read_flag(type_bridge_rows_result_t **rows, bool *out) {
  OK(type_bridge_rows_result_bool(*rows, 0u, 0u, out, &diagnostics));
  type_bridge_rows_result_free(rows);
  return 0;
}

/* Person owns an ordered list, so the generated wrappers spell no insert or
 * put for it; the generic insert step does, with the list left empty unless
 * `aliased`, which steps refuse. The models lanes' person: the same fields
 * in every SDK, so the plan twins agree. Field indexes follow
 * fixture_person_plan_<field>. */
static int person_write(type_bridge_plan_builder_t *p, const char *key,
                        uint8_t put_row, int aliased, tb_step_t *step) {
  uint32_t type = 0u, thing = 0u, fields[11], values[11], roles[1], players[1];
  size_t count = 0u;
  const uint32_t model = fixture_person_model.ordinal;
#define PERSON_FIELD(INDEX, DOMAIN, VALUE)                                     \
  do {                                                                         \
    fields[count] = type_bridge_plan_builder_model_field(p, model, INDEX);     \
    OK(type_bridge_plan_##DOMAIN##_step_value(p, VALUE, &values[count]));      \
    ++count;                                                                   \
  } while (0)
  OK(type_bridge_plan_builder_type_token(p, &fixture_person_model,
                                         view_of("fixture_plan_open"), &type));
  if (aliased) PERSON_FIELD(0u, string, tb_string(view_of("unsupported")));
  PERSON_FIELD(2u, string, tb_string(view_of(key)));
  PERSON_FIELD(4u, integer_64, tb_integer_64(30));
  PERSON_FIELD(6u, bool, tb_bool(1u));
  PERSON_FIELD(7u, integer_64, tb_integer_64(20));
  PERSON_FIELD(8u, date, tb_date(view_of("2026-08-14")));
  PERSON_FIELD(9u, datetime, tb_datetime(view_of("2026-08-14T12:34:56")));
  PERSON_FIELD(10u, datetime_tz, tb_datetime_tz(view_of("2026-08-14T12:34:56Z")));
  PERSON_FIELD(11u, decimal, tb_decimal(view_of("3.5")));
  PERSON_FIELD(12u, double_64, tb_double_64(3.5));
  PERSON_FIELD(13u, duration, tb_duration(view_of("PT3S")));
#undef PERSON_FIELD
  OK(type_bridge_plan_step_insert(p, type, put_row, fields, values, count, roles,
                                  players, 0u, step, &thing));
  return 0;
}

/* NetworkLink plays an ordered role, so the generic steps spell its writes
 * too: `count` links in one statement (insert_rows, as insert_many and
 * put_many lower), each from origins[i] to destinations[i]. */
static int link_rows(type_bridge_plan_builder_t *p, uint8_t put_rows,
                     const char *const *keys,
                     const fixture_person_handle_t *origins,
                     const fixture_person_handle_t *destinations, size_t count,
                     tb_step_t *step) {
  uint32_t type = 0u, fields[1], values[2], roles[2], players[4];
  const uint32_t model = fixture_network_link_model.ordinal;
  size_t index;
  CHECK(count <= 2u);
  OK(type_bridge_plan_builder_type_token(p, &fixture_network_link_model,
                                         view_of("fixture_plan_open"), &type));
  fields[0] = type_bridge_plan_builder_model_field(p, model, 0u);
  roles[0] = type_bridge_plan_builder_model_role(p, model, 0u); /* destination */
  roles[1] = type_bridge_plan_builder_model_role(p, model, 1u); /* origin */
  for (index = 0u; index < count; ++index) {
    OK(type_bridge_plan_string_step_value(p, tb_string(view_of(keys[index])),
                                          &values[index]));
    players[index * 2u] = destinations[index].binding;
    players[index * 2u + 1u] = origins[index].binding;
  }
  OK(type_bridge_plan_step_insert_rows(p, type, put_rows, fields, 1u, values,
                                       roles, 2u, players, count, step));
  return 0;
}

/* One link from `holder` to itself, as the ordered twins write it; with
 * `participant`, the holder also plays the ordered role, which steps refuse. */
static int link_write(type_bridge_plan_builder_t *p, const char *key,
                      uint8_t put_row, fixture_person_handle_t holder,
                      int participant, tb_step_t *step) {
  uint32_t type = 0u, thing = 0u, fields[1], values[1], roles[3], players[3];
  const uint32_t model = fixture_network_link_model.ordinal;
  size_t index;
  OK(type_bridge_plan_builder_type_token(p, &fixture_network_link_model,
                                         view_of("fixture_plan_open"), &type));
  fields[0] = type_bridge_plan_builder_model_field(p, model, 0u);
  OK(type_bridge_plan_string_step_value(p, tb_string(view_of(key)), &values[0]));
  for (index = 0u; index < 3u; ++index) {
    roles[index] = type_bridge_plan_builder_model_role(p, model, (uint32_t)index);
    players[index] = holder.binding;
  }
  OK(type_bridge_plan_step_insert(p, type, put_row, fields, values, 1u, roles,
                                  players, participant ? 3u : 2u, step, &thing));
  return 0;
}

/* Whether the person or link keyed `key` is stored. */
static int stored(const type_bridge_database_t *database, int link,
                  const char *key, bool *out) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_person_handle_t person;
  fixture_network_link_handle_t linked;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  if (link) {
    OK(fixture_network_link_get(p, key, &linked));
    OK(fixture_network_link_rows(p, linked, &step));
  } else {
    OK(fixture_person_get(p, key, &person));
    OK(fixture_person_rows(p, person, &step));
  }
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_EXISTS, &rows));
  LANE(read_flag(&rows, out));
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* The keys of `keys` that are stored, as a JSON array. */
static int put_stored(json_text_t *json, const type_bridge_database_t *database,
                      int link, const char *const *keys, size_t count) {
  const char *present[2];
  size_t index, found = 0u;
  bool exists = false;
  CHECK(count <= 2u);
  for (index = 0u; index < count; ++index) {
    LANE(stored(database, link, keys[index], &exists));
    if (exists) present[found++] = keys[index];
  }
  put_keys(json, present, found);
  return 0;
}

/* Persons written in one write, one statement each. Answers the commit's
 * status and, on success, each row's key and IID in statement order. */
static int person_rows(const type_bridge_database_t *database, uint8_t put_rows,
                       const char *const *keys, size_t count,
                       type_bridge_status_t *status, iid_text_t *iids,
                       const char **identifiers, type_bridge_rows_result_t **kept) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged[2] = {NULL, NULL};
  tb_step_t step;
  size_t index, rows = 0u;
  CHECK(count <= 2u);
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE,
                                      &transaction, &diagnostics));
  for (index = 0u; index < count; ++index) {
    LANE(person_write(p, keys[index], put_rows, 0, &step));
    OK(type_bridge_staged_transaction_stage_step(transaction, p, &step, 1u,
                                                 TYPE_BRIDGE_PLAN_STEP_ROWS,
                                                 &staged[index], &diagnostics));
  }
  *status = type_bridge_staged_transaction_commit(transaction, &diagnostics);
  for (index = 0u; index < count && *status == TYPE_BRIDGE_STATUS_OK; ++index) {
    const fixture_person_plan_view_t *person = NULL;
    OK(type_bridge_staged_step_rows(staged[index], &kept[index], &diagnostics));
    OK(type_bridge_rows_result_count(kept[index], &rows, &diagnostics));
    CHECK(rows == 1u);
    OK(fixture_person_at(kept[index], 0u, 0u, &person, &diagnostics));
    CHECK(person != NULL);
    LANE(copy_iid(person->iid, &iids[index]));
    identifiers[index] = person->identifier;
  }
  for (index = 0u; index < count; ++index) type_bridge_staged_step_free(&staged[index]);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);
  return 0;
}

static void free_rows(type_bridge_rows_result_t **rows, size_t count) {
  size_t index;
  for (index = 0u; index < count; ++index) type_bridge_rows_result_free(&rows[index]);
}

/* Ada and Dana written in one write, one statement each. */
static int entity_batch(const type_bridge_database_t *database) {
  static const char *const refs[2] = {"data-ada", "data-dana"};
  static const char *const duplicate_keys[2] = {"data-ada", "data-ada"};
  static const char *const late_keys[2] = {"data-prefix", "data-ada"};
  static const char *const prefix[1] = {"data-prefix"};
  type_bridge_rows_result_t *inserted[2] = {NULL, NULL}, *put_rows[2] = {NULL, NULL},
                            *unused[2] = {NULL, NULL}, *rows = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  iid_text_t inserted_iids[2], put_iids[2], unused_iids[2];
  const char *inserted_keys[2] = {NULL, NULL}, *put_keys_seen[2] = {NULL, NULL},
             *unused_keys[2] = {NULL, NULL};
  fixture_person_handle_t dana;
  tb_step_t step;
  size_t empty_calls = 0u, insert_calls = 0u;
  json_text_t json;
  memset(&json, 0, sizeof(json));

  OK(type_bridge_debug_listener_set(database, count_provider, &empty_calls));
  LANE(person_rows(database, 0u, refs, 0u, &status, unused_iids, unused_keys, unused));
  OK(type_bridge_debug_listener_set(database, NULL, NULL));
  OK(status);
  put(&json, "{\"empty\":{\"result_count\":0,\"provider_calls\":%zu},", empty_calls);

  /* Two rows with one key: TypeDB refuses the commit and keeps neither. */
  LANE(person_rows(database, 0u, duplicate_keys, 2u, &status, unused_iids, unused_keys,
                   unused));
  CHECK(status != TYPE_BRIDGE_STATUS_OK);
  put(&json, "\"duplicate_key\":{\"key\":\"data-ada\",");
  LANE(put_cause(&json));
  put(&json, ",\"persisted_keys\":");
  LANE(put_stored(&json, database, 0, duplicate_keys, 1u));

  OK(type_bridge_debug_listener_set(database, count_provider, &insert_calls));
  LANE(person_rows(database, 0u, refs, 2u, &status, inserted_iids, inserted_keys, inserted));
  OK(type_bridge_debug_listener_set(database, NULL, NULL));
  OK(status);
  CHECK(insert_calls > 0u); /* the records count a write that sends */
  put(&json, "},\"insert\":{\"input_order\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"result_order\":");
  put_keys(&json, inserted_keys, 2u);
  put(&json, ",\"persisted_keys\":");
  LANE(put_stored(&json, database, 0, refs, 2u));

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_person_all(p, &dana));
  OK(fixture_person_where(p, &dana, iid_in(p, dana.binding, &inserted_iids[1], 1u)));
  OK(fixture_person_delete(p, dana, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);

  /* Put matches Ada as stored and inserts Dana. */
  LANE(person_rows(database, 1u, refs, 2u, &status, put_iids, put_keys_seen, put_rows));
  OK(status);
  put(&json, "},\"put\":{\"input_order\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"result_order\":");
  put_keys(&json, put_keys_seen, 2u);
  put(&json, ",\"stored_keys\":");
  LANE(put_stored(&json, database, 0, refs, 2u));
  put(&json, ",\"existing_iid_kept\":%s},",
      strcmp(put_iids[0].text, inserted_iids[0].text) == 0 ? "true" : "false");

  LANE(person_rows(database, 0u, late_keys, 2u, &status, unused_iids, unused_keys, unused));
  CHECK(status != TYPE_BRIDGE_STATUS_OK);
  OK(type_bridge_execution_diagnostics_close(&diagnostics));
  put(&json, "\"late_failure\":{\"persisted_keys\":");
  LANE(put_stored(&json, database, 0, prefix, 1u));
  put(&json, "}}");
  free_rows(inserted, 2u);
  free_rows(put_rows, 2u);
  return fact("entity_batch_insert_put", "direct_runtime", &json);
}

/* Every link's key with its origin's and destination's keys, read through
 * player columns, sorted by the link's key. */
typedef struct link_players {
  char keys[2][3][32];
  size_t count;
} link_players_t;

static int read_link_players(const type_bridge_database_t *database,
                             link_players_t *out) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_person_handle_t origin, destination;
  fixture_network_link_handle_t link;
  fixture_network_link_plan_origin_match_t from;
  fixture_network_link_plan_destination_match_t to;
  uint32_t kinds[3] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL,
                       TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL};
  uint32_t columns[3];
  tb_step_t step;
  size_t row, count = 0u;
  memset(out, 0, sizeof(*out));
  memset(&from, 0, sizeof(from));
  memset(&to, 0, sizeof(to));
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_person_all(p, &origin));
  OK(fixture_person_all(p, &destination));
  OK(fixture_network_link_all(p, &link));
  from.person = origin;
  to.person = destination;
  OK(fixture_network_link_where(p, &link, fixture_network_link_links_origin(p, link, from)));
  OK(fixture_network_link_where(p, &link,
                                fixture_network_link_links_destination(p, link, to)));
  columns[0] = link.binding;
  columns[1] = origin.binding;
  columns[2] = destination.binding;
  OK(type_bridge_plan_step_select(p, kinds, columns, 3u, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count <= 2u);
  for (row = 0u; row < count; ++row) {
    const fixture_network_link_plan_view_t *linked = NULL;
    const fixture_person_plan_view_t *start = NULL, *end = NULL;
    OK(fixture_network_link_at(rows, row, 0u, &linked, &diagnostics));
    OK(fixture_person_at(rows, row, 1u, &start, &diagnostics));
    OK(fixture_person_at(rows, row, 2u, &end, &diagnostics));
    CHECK(linked != NULL && start != NULL && end != NULL);
    CHECK(strlen(linked->identifier) < 32u && strlen(start->identifier) < 32u &&
          strlen(end->identifier) < 32u);
    strcpy(out->keys[row][0], linked->identifier);
    strcpy(out->keys[row][1], start->identifier);
    strcpy(out->keys[row][2], end->identifier);
  }
  out->count = count;
  if (count == 2u && strcmp(out->keys[0][0], out->keys[1][0]) > 0) {
    char swap[3][32];
    memcpy(swap, out->keys[0], sizeof(swap));
    memcpy(out->keys[0], out->keys[1], sizeof(swap));
    memcpy(out->keys[1], swap, sizeof(swap));
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* The refs of the rows' IIDs among `iids`, sorted: TypeDB orders no match. */
static int put_answered(json_text_t *json, type_bridge_rows_result_t *rows, int link,
                        const char *const *refs, const iid_text_t *iids) {
  const char *answered[2];
  size_t row, count = 0u;
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count <= 2u);
  for (row = 0u; row < count; ++row) {
    const char *iid = NULL;
    if (link) {
      const fixture_network_link_plan_view_t *view = NULL;
      OK(fixture_network_link_at(rows, row, 0u, &view, &diagnostics));
      iid = view->iid;
    } else {
      const fixture_counter_plan_view_t *view = NULL;
      OK(fixture_counter_at(rows, row, 0u, &view, &diagnostics));
      iid = view->iid;
    }
    answered[row] = strcmp(iid, iids[0].text) == 0   ? refs[0]
                    : strcmp(iid, iids[1].text) == 0 ? refs[1]
                                                     : "unrequested";
  }
  if (count == 2u && strcmp(answered[0], answered[1]) > 0) {
    const char *swap = answered[0];
    answered[0] = answered[1];
    answered[1] = swap;
  }
  put_keys(json, answered, count);
  return 0;
}

/* Links between Ada and Dana written by one statement; answers the
 * status and the rows. */
static int links(const type_bridge_database_t *database, uint8_t put_rows,
                 const char *const *keys, const int *forward, size_t count,
                 type_bridge_status_t *status, type_bridge_rows_result_t **rows) {
  type_bridge_plan_builder_t *p = NULL;
  fixture_person_handle_t ada, dana, origins[2], destinations[2];
  tb_step_t step;
  size_t index;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_person_get(p, "data-ada", &ada));
  OK(fixture_person_get(p, "data-dana", &dana));
  for (index = 0u; index < count; ++index) {
    origins[index] = forward[index] ? ada : dana;
    destinations[index] = forward[index] ? dana : ada;
  }
  LANE(link_rows(p, put_rows, keys, origins, destinations, count, &step));
  *status = type_bridge_database_write(database, p, &step, 1u,
                                       TYPE_BRIDGE_PLAN_STEP_ROWS, rows, &diagnostics);
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* The refs of the link rows, by key, in row order; `iids` by ref. */
static int put_link_order(json_text_t *json, type_bridge_rows_result_t *rows,
                          const char *const *refs, const char *const *keys,
                          iid_text_t *iids) {
  const char *order[2];
  size_t row, ref, count = 0u;
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 2u);
  for (row = 0u; row < count; ++row) {
    const fixture_network_link_plan_view_t *view = NULL;
    OK(fixture_network_link_at(rows, row, 0u, &view, &diagnostics));
    CHECK(view != NULL);
    CHECK(strcmp(view->identifier, keys[0]) == 0 || strcmp(view->identifier, keys[1]) == 0);
    ref = strcmp(view->identifier, keys[0]) == 0 ? 0u : 1u;
    order[row] = refs[ref];
    LANE(copy_iid(view->iid, &iids[ref]));
    plan_identity(order[row], view->iid);
  }
  put_keys(json, order, count);
  return 0;
}

/* The links of `iids` as a statement's thing. */
static int link_targets(type_bridge_plan_builder_t *p, const iid_text_t *iids,
                        size_t count, fixture_network_link_handle_t *out) {
  OK(fixture_network_link_all(p, out));
  OK(fixture_network_link_where(p, out, iid_in(p, out->binding, iids, count)));
  return 0;
}

/* Two links between Ada and Dana in one statement, then updated and deleted
 * by IID. */
static int relation_batch(const type_bridge_database_t *database) {
  static const char *const refs[2] = {"link-forward", "link-return"};
  static const char *const keys[2] = {"data-link-forward", "data-link-return"};
  static const char *const duplicate_keys[2] = {"data-link-forward", "data-link-forward"};
  static const char *const late_keys[2] = {"data-link-prefix", "data-link-forward"};
  static const char *const prefix[1] = {"data-link-prefix"};
  /* Each statement's first row runs from Ada to Dana, its second back. */
  static const int directions[2] = {1, 0};
  type_bridge_rows_result_t *rows = NULL, *inserted = NULL, *put_answer = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  fixture_network_link_handle_t targets;
  fixture_network_link_set_t nickname;
  link_players_t players, after;
  iid_text_t inserted_iids[2], put_iids[2];
  tb_step_t step;
  size_t empty_calls = 0u, count = 0u, row;
  int complete = 1;
  json_text_t json, update;
  memset(&json, 0, sizeof(json));
  memset(&update, 0, sizeof(update));

  OK(type_bridge_debug_listener_set(database, count_provider, &empty_calls));
  LANE(links(database, 0u, keys, directions, 0u, &status, &rows));
  OK(type_bridge_debug_listener_set(database, NULL, NULL));
  OK(status);
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  type_bridge_rows_result_free(&rows);
  put(&json, "{\"empty\":{\"result_count\":%zu,\"provider_calls\":%zu},", count, empty_calls);

  LANE(links(database, 0u, duplicate_keys, directions, 2u, &status, &rows));
  CHECK(status != TYPE_BRIDGE_STATUS_OK && rows == NULL);
  put(&json, "\"duplicate_key\":{\"key\":\"data-link-forward\",");
  LANE(put_cause(&json));
  put(&json, ",\"persisted_keys\":");
  LANE(put_stored(&json, database, 1, duplicate_keys, 1u));

  plan_mark("relation_batch_insert_put.insert");
  LANE(links(database, 0u, keys, directions, 2u, &status, &inserted));
  plan_mark("");
  OK(status);
  put(&json, "},\"insert\":{\"input_order\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"result_order\":");
  LANE(put_link_order(&json, inserted, refs, keys, inserted_iids));
  put(&json, ",\"persisted_keys\":");
  LANE(put_stored(&json, database, 1, keys, 2u));

  /* Put matches the forward link as stored and inserts the return link. */
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(link_targets(p, &inserted_iids[1], 1u, &targets));
  OK(fixture_network_link_delete(p, targets, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  plan_mark("relation_batch_insert_put.put");
  LANE(links(database, 1u, keys, directions, 2u, &status, &put_answer));
  plan_mark("");
  OK(status);
  put(&json, "},\"put\":{\"input_order\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"result_order\":");
  LANE(put_link_order(&json, put_answer, refs, keys, put_iids));
  LANE(read_link_players(database, &players));
  LANE(links(database, 0u, late_keys, directions, 2u, &status, &rows));
  CHECK(status != TYPE_BRIDGE_STATUS_OK && rows == NULL);
  OK(type_bridge_execution_diagnostics_close(&diagnostics));
  put(&json, ",\"stored_keys\":");
  LANE(put_stored(&json, database, 1, keys, 2u));
  put(&json, ",\"existing_iid_kept\":%s,\"roles_preserved\":%s},",
      strcmp(put_iids[0].text, inserted_iids[0].text) == 0 ? "true" : "false",
      players.count == 2u && strcmp(players.keys[0][0], "data-link-forward") == 0 &&
              strcmp(players.keys[0][1], "data-ada") == 0 &&
              strcmp(players.keys[0][2], "data-dana") == 0 &&
              strcmp(players.keys[1][0], "data-link-return") == 0 &&
              strcmp(players.keys[1][1], "data-dana") == 0 &&
              strcmp(players.keys[1][2], "data-ada") == 0
          ? "true"
          : "false");
  put(&json, "\"late_failure\":{\"persisted_keys\":");
  LANE(put_stored(&json, database, 1, prefix, 1u));
  put(&json, "}}");
  LANE(fact("relation_batch_insert_put", "direct_runtime", &json));
  type_bridge_rows_result_free(&inserted);
  type_bridge_rows_result_free(&put_answer);

  memset(&nickname, 0, sizeof(nickname));
  nickname.nickname = tb_string(view_of("Ada"));
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(link_targets(p, put_iids, 2u, &targets));
  OK(fixture_network_link_set(p, targets, &nickname, &step));
  plan_mark("relation_batch_update_delete_atomic.update");
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  plan_mark("");
  type_bridge_plan_builder_free(&p);
  put(&update, "{\"update\":{\"identity_kind\":\"iid\",\"requested\":");
  put_keys(&update, refs, 2u);
  put(&update, ",\"answered\":");
  LANE(put_answered(&update, rows, 1, refs, put_iids));
  type_bridge_rows_result_free(&rows);
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(link_targets(p, put_iids, 2u, &targets));
  OK(fixture_network_link_rows(p, targets, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  type_bridge_plan_builder_free(&p);
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  for (row = 0u; row < count; ++row) {
    const fixture_network_link_plan_view_t *view = NULL;
    OK(fixture_network_link_at(rows, row, 0u, &view, &diagnostics));
    complete = complete && view->has_nickname && strcmp(view->nickname, "Ada") == 0;
  }
  type_bridge_rows_result_free(&rows);
  LANE(read_link_players(database, &after));
  put(&update, ",\"replacement_complete\":%s,\"roles_preserved\":%s},",
      count == 2u && complete ? "true" : "false",
      memcmp(&players, &after, sizeof(players)) == 0 ? "true" : "false");

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(link_targets(p, put_iids, 2u, &targets));
  OK(fixture_network_link_delete(p, targets, &step));
  plan_mark("relation_batch_update_delete_atomic.delete");
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  plan_mark("");
  put(&update, "\"delete_success\":{\"requested\":");
  put_keys(&update, refs, 2u);
  put(&update, ",\"answered\":");
  LANE(put_answered(&update, rows, 1, refs, put_iids));
  type_bridge_rows_result_free(&rows);
  OK(fixture_network_link_rows(p, targets, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  type_bridge_rows_result_free(&rows);
  put(&update, ",\"all_targets_absent\":%s,", count == 0u ? "true" : "false");
  OK(fixture_network_link_delete(p, targets, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  put(&update, "\"missing_identity_noop\":%s}}", count == 0u ? "true" : "false");
  return fact("relation_batch_update_delete_atomic", "direct_runtime", &update);
}

/* Two counters, by value, in one statement; answers their IIDs. */
static int insert_counters(const type_bridge_database_t *database, const char *label,
                           iid_text_t *iids) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_counter_values_t values[2];
  tb_step_t step;
  size_t row, count = 0u;
  memset(values, 0, sizeof(values));
  values[0].counter_value = 1;
  values[1].counter_value = 2;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_counter_insert_many(p, values, 2u, &step));
  plan_mark(label);
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  plan_mark("");
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 2u);
  for (row = 0u; row < count; ++row) {
    const fixture_counter_plan_view_t *view = NULL;
    OK(fixture_counter_at(rows, row, 0u, &view, &diagnostics));
    CHECK(view->counter_value == (int64_t)row + 1);
    LANE(copy_iid(view->iid, &iids[row]));
    plan_identity(row == 0u ? "counter-left" : "counter-right", view->iid);
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* The counters of `iids` as a statement's thing. */
static int counter_targets(type_bridge_plan_builder_t *p, const iid_text_t *iids,
                           size_t count, fixture_counter_handle_t *out) {
  OK(fixture_counter_all(p, out));
  OK(fixture_counter_where(p, out, iid_in(p, out->binding, iids, count)));
  return 0;
}

/* Two counters updated and deleted by IID, each in one statement. */
static int counter_batch(const type_bridge_database_t *database) {
  static const char *const refs[2] = {"counter-left", "counter-right"};
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_counter_handle_t targets;
  fixture_counter_set_t value;
  iid_text_t iids[2];
  tb_step_t step;
  size_t row, count = 0u;
  int complete = 1;
  json_text_t json;
  memset(&json, 0, sizeof(json));
  LANE(insert_counters(database, "insert", iids));

  memset(&value, 0, sizeof(value));
  value.counter_value = tb_integer_64(22);
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(counter_targets(p, iids, 2u, &targets));
  OK(fixture_counter_set(p, targets, &value, &step));
  plan_mark("entity_batch_update_delete_atomic.update");
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  plan_mark("");
  put(&json, "{\"update\":{\"identity_kind\":\"iid\",\"requested\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"answered\":");
  LANE(put_answered(&json, rows, 0, refs, iids));
  type_bridge_rows_result_free(&rows);
  OK(fixture_counter_rows(p, targets, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  for (row = 0u; row < count; ++row) {
    const fixture_counter_plan_view_t *view = NULL;
    OK(fixture_counter_at(rows, row, 0u, &view, &diagnostics));
    complete = complete && view->counter_value == 22;
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  put(&json, ",\"replacement_complete\":%s},", count == 2u && complete ? "true" : "false");

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(counter_targets(p, iids, 2u, &targets));
  OK(fixture_counter_delete(p, targets, &step));
  plan_mark("delete");
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  plan_mark("");
  put(&json, "\"delete_success\":{\"requested\":");
  put_keys(&json, refs, 2u);
  put(&json, ",\"answered\":");
  LANE(put_answered(&json, rows, 0, refs, iids));
  type_bridge_rows_result_free(&rows);
  OK(fixture_counter_rows(p, targets, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  type_bridge_rows_result_free(&rows);
  put(&json, ",\"all_targets_absent\":%s,", count == 0u ? "true" : "false");
  OK(fixture_counter_delete(p, targets, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  put(&json, "\"missing_identity_noop\":%s}}", count == 0u ? "true" : "false");
  return fact("entity_batch_update_delete_atomic", "direct_runtime", &json);
}

/* How many things of the model a statement counts. */
static int count_counters(const type_bridge_database_t *database, int64_t *out) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_counter_handle_t all;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_counter_all(p, &all));
  OK(fixture_counter_rows(p, all, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  LANE(read_count(&rows, out));
  type_bridge_plan_builder_free(&p);
  return 0;
}

static int count_memberships(const type_bridge_database_t *database, int64_t *out) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_membership_handle_t all;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_membership_all(p, &all));
  OK(fixture_membership_rows(p, all, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  LANE(read_count(&rows, out));
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* The counter of `iid`: fired as `result` with `write` steps after it.
 * Answers the rows. */
static int counter_by_iid(const type_bridge_database_t *database, const iid_text_t *iid,
                          int operation, const char *label, uint32_t result,
                          type_bridge_rows_result_t **rows) {
  type_bridge_plan_builder_t *p = NULL;
  fixture_counter_handle_t target;
  fixture_counter_set_t value;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(counter_targets(p, iid, 1u, &target));
  if (operation == 0) {
    OK(fixture_counter_rows(p, target, &step));
  } else if (operation == 1) {
    memset(&value, 0, sizeof(value));
    value.counter_value = tb_integer_64(11);
    OK(fixture_counter_set(p, target, &value, &step));
  } else {
    OK(fixture_counter_delete(p, target, &step));
  }
  plan_mark(label);
  LANE(fire(database, operation != 0, p, &step, 1u, result, rows));
  plan_mark("");
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* A counter row's value, or NULL when the rows are empty. */
static int counter_value(type_bridge_rows_result_t *rows, int64_t *value, int *found,
                         iid_text_t *iid) {
  size_t count = 0u;
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  *found = count == 1u;
  if (*found) {
    const fixture_counter_plan_view_t *view = NULL;
    OK(fixture_counter_at(rows, 0u, 0u, &view, &diagnostics));
    *value = view->counter_value;
    if (iid != NULL) LANE(copy_iid(view->iid, iid));
  }
  return 0;
}

/* Two counters, which have no key, by IID: insert, read, update, delete. */
static int unkeyed_counter(const type_bridge_database_t *database) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged = NULL;
  fixture_counter_handle_t all;
  iid_text_t iids[2], seen[2], updated_iid, after_iid;
  tb_step_t step;
  int64_t baseline = 0, after_insert = 0, after_update = 0, after_delete = 0,
          after_cleanup = 0, before = 0, after = 0, unused = 0;
  int found = 0, retained = 0, preserved = 0, deleted = 0, read_after_delete = 0,
      missing = 0;
  size_t count = 0u, row;
  json_text_t json;
  memset(&json, 0, sizeof(json));
  LANE(count_counters(database, &baseline));
  LANE(insert_counters(database, "", iids));
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(counter_targets(p, iids, 2u, &all));
  OK(fixture_counter_rows(p, all, &step));
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  type_bridge_plan_builder_free(&p);
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 2u);
  for (row = 0u; row < count; ++row) {
    const fixture_counter_plan_view_t *view = NULL;
    OK(fixture_counter_at(rows, row, 0u, &view, &diagnostics));
    LANE(copy_iid(view->iid, &seen[row]));
  }
  type_bridge_rows_result_free(&rows);
  retained = (strcmp(seen[0].text, iids[0].text) == 0 && strcmp(seen[1].text, iids[1].text) == 0) ||
             (strcmp(seen[0].text, iids[1].text) == 0 && strcmp(seen[1].text, iids[0].text) == 0);

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_counter_all(p, &all));
  OK(fixture_counter_rows(p, all, &step));
  plan_mark("count");
  LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  plan_mark("");
  LANE(read_count(&rows, &after_insert));
  type_bridge_plan_builder_free(&p);

  LANE(counter_by_iid(database, &iids[0], 0, "", TYPE_BRIDGE_PLAN_STEP_FIRST, &rows));
  LANE(counter_value(rows, &before, &found, NULL));
  CHECK(found);
  type_bridge_rows_result_free(&rows);
  LANE(counter_by_iid(database, &iids[0], 1, "update", TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  LANE(counter_value(rows, &unused, &found, &updated_iid));
  preserved = found && strcmp(updated_iid.text, iids[0].text) == 0;
  type_bridge_rows_result_free(&rows);
  LANE(counter_by_iid(database, &iids[0], 0, "get_by_iid", TYPE_BRIDGE_PLAN_STEP_FIRST, &rows));
  LANE(counter_value(rows, &after, &found, &after_iid));
  CHECK(found);
  preserved = preserved && strcmp(after_iid.text, iids[0].text) == 0;
  type_bridge_rows_result_free(&rows);

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_counter_all(p, &all));
  OK(fixture_counter_rows(p, all, &step));
  plan_mark("borrowed_transaction_lifecycle.staged_count");
  OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_READ, &transaction,
                                      &diagnostics));
  OK(type_bridge_staged_transaction_stage_step(transaction, p, &step, 1u,
                                               TYPE_BRIDGE_PLAN_STEP_COUNT, &staged,
                                               &diagnostics));
  OK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
  plan_mark("");
  OK(type_bridge_staged_step_rows(staged, &rows, &diagnostics));
  LANE(read_count(&rows, &after_update));
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);

  LANE(counter_by_iid(database, &iids[0], 2, "", TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  LANE(counter_value(rows, &unused, &deleted, &updated_iid));
  deleted = deleted && strcmp(updated_iid.text, iids[0].text) == 0;
  type_bridge_rows_result_free(&rows);
  LANE(counter_by_iid(database, &iids[0], 0, "", TYPE_BRIDGE_PLAN_STEP_FIRST, &rows));
  LANE(counter_value(rows, &unused, &read_after_delete, NULL));
  type_bridge_rows_result_free(&rows);
  LANE(count_counters(database, &after_delete));
  LANE(counter_by_iid(database, &iids[0], 2, "", TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  missing = count == 0u;
  type_bridge_rows_result_free(&rows);
  LANE(counter_by_iid(database, &iids[1], 2, "", TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  LANE(count_counters(database, &after_cleanup));

  put(&json, "{\"model\":\"counter\",\"identity_kind\":\"iid\",\"insert\":{\"refs\":"
             "[\"counter-left\",\"counter-right\"],\"count_after\":%" PRId64
             ",\"canonical_identity_retained\":%s},",
      after_insert - baseline, retained ? "true" : "false");
  put(&json, "\"get_by_identity\":{\"ref\":\"counter-left\",\"found\":true,\"value\":\"%" PRId64
             "\"},",
      before);
  put(&json, "\"update_by_identity\":{\"ref\":\"counter-left\",\"value_before\":\"%" PRId64
             "\",\"value_after\":\"%" PRId64 "\",\"identity_preserved\":%s,\"count_after\":%" PRId64
             "},",
      before, after, preserved ? "true" : "false", after_update - baseline);
  put(&json, "\"delete_by_identity\":{\"ref\":\"counter-left\",\"deleted\":%s,"
             "\"read_after_delete\":%s,\"count_after\":%" PRId64 ",\"missing_identity_noop\":%s},",
      deleted ? "true" : "false", read_after_delete ? "true" : "false",
      after_delete - baseline, missing ? "true" : "false");
  put(&json, "\"count_after_cleanup\":%" PRId64 "}", after_cleanup - baseline);
  return fact("unkeyed_entity_iid_lifecycle", "direct_runtime", &json);
}

/* A membership row's member key, and its IID. */
static int membership_member(type_bridge_rows_result_t *rows, size_t row, const char **key,
                             iid_text_t *iid) {
  const fixture_membership_plan_view_t *view = NULL;
  const fixture_membership_plan_member_player_view_t *member;
  OK(fixture_membership_at(rows, row, 0u, &view, &diagnostics));
  CHECK(view != NULL && view->kind == fixture_membership_model.ordinal);
  LANE(copy_iid(view->value.membership.iid, iid));
  CHECK(view->value.membership.member_count == 1u);
  member = &view->value.membership.member[0];
  *key = member->kind == fixture_person_model.ordinal && member->value.person.has_identifier
             ? member->value.person.identifier
             : NULL;
  return 0;
}

/* The membership of `iid`, exactly (TypeDB refuses `links (member: ...)` on
 * a membership that may be an employment, which specialises member as
 * employee). */
static int membership_target(type_bridge_plan_builder_t *p, const iid_text_t *iids,
                             size_t count, fixture_membership_handle_t *out) {
  OK(fixture_membership_exact(p, out));
  OK(fixture_membership_where(p, out, iid_in(p, out->binding, iids, count)));
  return 0;
}

static int membership_by_iid(const type_bridge_database_t *database, const iid_text_t *iid,
                             int erase, uint32_t result, type_bridge_rows_result_t **rows) {
  type_bridge_plan_builder_t *p = NULL;
  fixture_membership_handle_t target;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(membership_target(p, iid, 1u, &target));
  if (erase) {
    OK(fixture_membership_delete(p, target, &step));
  } else {
    OK(fixture_membership_rows(p, target, &step));
  }
  LANE(fire(database, erase, p, &step, 1u, result, rows));
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* Two memberships, which have no key, by IID; the member changes in one
 * write. Ada, Dana and robot -7 are the relation lanes' records. */
static int unkeyed_membership(const type_bridge_database_t *database) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged = NULL;
  fixture_person_handle_t ada, dana;
  fixture_robot_handle_t robot;
  fixture_membership_handle_t target;
  fixture_membership_values_t values[2];
  fixture_membership_plan_member_player_t player;
  iid_text_t iids[2], seen[2], other, relinked;
  const char *key = NULL;
  char before[32] = "", after[32] = "";
  tb_step_t steps[2];
  int64_t baseline = 0, after_insert = 0, after_update = 0, after_delete = 0,
          after_cleanup = 0;
  size_t count = 0u, row, first = 0u;
  int retained = 0, preserved = 0, deleted = 0, read_after_delete = 0, missing = 0;
  json_text_t json;
  memset(&json, 0, sizeof(json));
  LANE(count_memberships(database, &baseline));

  memset(values, 0, sizeof(values));
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_person_get(p, "data-ada", &ada));
  OK(fixture_robot_get(p, -7, &robot));
  values[0].member.person = ada;
  values[1].member.robot = robot;
  OK(fixture_membership_insert_many(p, values, 2u, &steps[0]));
  LANE(fire(database, 1, p, steps, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  type_bridge_plan_builder_free(&p);
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 2u);
  /* The Ada membership is the one whose member is a person. */
  for (row = 0u; row < 2u; ++row) {
    LANE(membership_member(rows, row, &key, &iids[row]));
    if (key != NULL) first = row;
  }
  if (first == 1u) {
    other = iids[0];
    iids[0] = iids[1];
    iids[1] = other;
  }
  type_bridge_rows_result_free(&rows);

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(membership_target(p, iids, 2u, &target));
  OK(fixture_membership_rows(p, target, &steps[0]));
  LANE(fire(database, 0, p, steps, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  type_bridge_plan_builder_free(&p);
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 2u);
  for (row = 0u; row < 2u; ++row) LANE(membership_member(rows, row, &key, &seen[row]));
  type_bridge_rows_result_free(&rows);
  retained = (strcmp(seen[0].text, iids[0].text) == 0 && strcmp(seen[1].text, iids[1].text) == 0) ||
             (strcmp(seen[0].text, iids[1].text) == 0 && strcmp(seen[1].text, iids[0].text) == 0);
  LANE(count_memberships(database, &after_insert));

  LANE(membership_by_iid(database, &iids[0], 0, TYPE_BRIDGE_PLAN_STEP_FIRST, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 1u);
  LANE(membership_member(rows, 0u, &key, &other));
  CHECK(key != NULL && strlen(key) < sizeof(before));
  strcpy(before, key);
  type_bridge_rows_result_free(&rows);

  /* Unlink and link in one write, as TypeDB spells a role change. */
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(membership_target(p, &iids[0], 1u, &target));
  OK(fixture_person_get(p, "data-ada", &ada));
  OK(fixture_person_get(p, "data-dana", &dana));
  memset(&player, 0, sizeof(player));
  player.person = ada;
  OK(fixture_membership_unlink_member(p, target, player, &steps[0]));
  player.person = dana;
  OK(fixture_membership_link_member(p, target, player, &steps[1]));
  OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction,
                                      &diagnostics));
  {
    type_bridge_staged_step_t *unlinked = NULL;
    OK(type_bridge_staged_transaction_stage_step(transaction, p, &steps[0], 1u,
                                                 TYPE_BRIDGE_PLAN_STEP_COUNT, &unlinked,
                                                 &diagnostics));
    OK(type_bridge_staged_transaction_stage_step(transaction, p, &steps[1], 1u,
                                                 TYPE_BRIDGE_PLAN_STEP_ROWS, &staged,
                                                 &diagnostics));
    OK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
    type_bridge_staged_step_free(&unlinked);
  }
  OK(type_bridge_staged_step_rows(staged, &rows, &diagnostics));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 1u);
  LANE(membership_member(rows, 0u, &key, &relinked));
  preserved = strcmp(relinked.text, iids[0].text) == 0;
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);

  LANE(membership_by_iid(database, &iids[0], 0, TYPE_BRIDGE_PLAN_STEP_ONE, &rows));
  LANE(membership_member(rows, 0u, &key, &relinked));
  CHECK(key != NULL && strlen(key) < sizeof(after));
  strcpy(after, key);
  preserved = preserved && strcmp(relinked.text, iids[0].text) == 0;
  type_bridge_rows_result_free(&rows);
  LANE(count_memberships(database, &after_update));

  LANE(membership_by_iid(database, &iids[0], 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  if (count == 1u) {
    LANE(membership_member(rows, 0u, &key, &relinked));
    deleted = strcmp(relinked.text, iids[0].text) == 0;
  }
  type_bridge_rows_result_free(&rows);
  LANE(membership_by_iid(database, &iids[0], 0, TYPE_BRIDGE_PLAN_STEP_FIRST, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  read_after_delete = count != 0u;
  type_bridge_rows_result_free(&rows);
  LANE(count_memberships(database, &after_delete));
  LANE(membership_by_iid(database, &iids[0], 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  missing = count == 0u;
  type_bridge_rows_result_free(&rows);
  LANE(membership_by_iid(database, &iids[1], 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  LANE(count_memberships(database, &after_cleanup));

  put(&json, "{\"model\":\"membership\",\"identity_kind\":\"iid\",\"insert\":{\"refs\":"
             "[\"membership-ada\",\"membership-robot\"],\"count_after\":%" PRId64
             ",\"canonical_identity_retained\":%s},",
      after_insert - baseline, retained ? "true" : "false");
  put(&json, "\"get_by_identity\":{\"ref\":\"membership-ada\",\"found\":true,"
             "\"roles\":{\"member\":[\"%s\"]}},",
      before);
  put(&json, "\"update_by_identity\":{\"ref\":\"membership-ada\",\"roles_before\":{\"member\":"
             "[\"%s\"]},\"roles_after\":{\"member\":[\"%s\"]},\"identity_preserved\":%s,"
             "\"count_after\":%" PRId64 "},",
      before, after, preserved ? "true" : "false", after_update - baseline);
  put(&json, "\"delete_by_identity\":{\"ref\":\"membership-ada\",\"deleted\":%s,"
             "\"read_after_delete\":%s,\"count_after\":%" PRId64 ",\"missing_identity_noop\":%s},",
      deleted ? "true" : "false", read_after_delete ? "true" : "false",
      after_delete - baseline, missing ? "true" : "false");
  put(&json, "\"count_after_cleanup\":%" PRId64 "}", after_cleanup - baseline);
  return fact("unkeyed_relation_iid_lifecycle", "direct_runtime", &json);
}

/* Whether the person keyed `key` is stored, read outside any transaction. */
static int visible(const type_bridge_database_t *database, const char *key, const char **out) {
  bool exists = false;
  LANE(stored(database, 0, key, &exists));
  *out = exists ? "true" : "false";
  return 0;
}

/* The person keyed `key`, deleted. */
static int person_cleanup(const type_bridge_database_t *database, const char *key) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_person_handle_t person;
  tb_step_t step;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_person_get(p, key, &person));
  OK(fixture_person_delete(p, person, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* A write transaction that stages the insert of `key`, then a read of it
 * (or, with `poison`, the insert of a second person answering one row). */
static int stage_pair(const type_bridge_database_t *database, type_bridge_plan_builder_t *p,
                      const char *key, const char *later, uint32_t later_result,
                      type_bridge_staged_transaction_t **transaction,
                      type_bridge_staged_step_t **staged) {
  fixture_person_handle_t person;
  tb_step_t step;
  type_bridge_staged_step_t *first = NULL;
  OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, transaction,
                                      &diagnostics));
  LANE(person_write(p, key, 0u, 0, &step));
  OK(type_bridge_staged_transaction_stage_step(*transaction, p, &step, 1u,
                                               TYPE_BRIDGE_PLAN_STEP_ROWS, &first, &diagnostics));
  type_bridge_staged_step_free(&first);
  if (later == NULL) {
    OK(fixture_person_get(p, key, &person));
    OK(fixture_person_rows(p, person, &step));
  } else {
    LANE(person_write(p, later, 0u, 0, &step));
  }
  OK(type_bridge_staged_transaction_stage_step(*transaction, p, &step, 1u, later_result, staged,
                                               &diagnostics));
  return 0;
}

/* What step transactions show before and after they commit or roll back. */
static int step_transactions(const type_bridge_database_t *database) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged = NULL;
  tb_step_t step;
  const char *outside_before = NULL, *outside_after = NULL;
  bool inside = false;
  json_text_t json;
  memset(&json, 0, sizeof(json));

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(stage_pair(database, p, "data-commit", NULL, TYPE_BRIDGE_PLAN_STEP_EXISTS, &transaction,
                  &staged));
  LANE(visible(database, "data-commit", &outside_before));
  OK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
  OK(type_bridge_staged_step_rows(staged, &rows, &diagnostics));
  LANE(read_flag(&rows, &inside));
  LANE(visible(database, "data-commit", &outside_after));
  put(&json, "{\"commit_visibility\":{\"before_commit\":{\"same_transaction_visible\":%s,"
             "\"outside_transaction_visible\":%s},\"after_commit\":{"
             "\"outside_transaction_visible\":%s}},",
      inside ? "true" : "false", outside_before, outside_after);
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);
  LANE(person_cleanup(database, "data-commit"));

  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(stage_pair(database, p, "data-rollback", NULL, TYPE_BRIDGE_PLAN_STEP_EXISTS,
                  &transaction, &staged));
  LANE(visible(database, "data-rollback", &outside_before));
  OK(type_bridge_staged_transaction_rollback(transaction));
  LANE(visible(database, "data-rollback", &outside_after));
  put(&json, "\"rollback_visibility\":{\"before_rollback\":{\"outside_transaction_visible\":%s},"
             "\"after_rollback\":{\"outside_transaction_visible\":%s},\"staged_result\":{",
      outside_before, outside_after);
  /* The rollback sent nothing; the staged read answers that it rolled back. */
  CHECK(type_bridge_staged_step_rows(staged, &rows, &diagnostics) != TYPE_BRIDGE_STATUS_OK &&
        rows == NULL);
  LANE(put_cause(&json));
  put(&json, "}},");
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);

  /* A duplicate key fails the commit with the provider's failure, and the
   * statement after it is not sent. */
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(person_write(p, "data-poison-conflict", 0u, 0, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  LANE(stage_pair(database, p, "data-poison-conflict", "data-poison", TYPE_BRIDGE_PLAN_STEP_ONE,
                  &transaction, &staged));
  CHECK(type_bridge_staged_transaction_commit(transaction, &diagnostics) != TYPE_BRIDGE_STATUS_OK);
  put(&json, "\"poison\":{\"first_cause\":{");
  LANE(put_cause(&json));
  put(&json, "},\"later_result\":{");
  /* The later statement answers the commit's failure. */
  CHECK(type_bridge_staged_step_rows(staged, &rows, &diagnostics) != TYPE_BRIDGE_STATUS_OK &&
        rows == NULL);
  LANE(put_cause(&json));
  LANE(visible(database, "data-poison", &outside_after));
  put(&json, "},\"later_persisted\":%s}}", outside_after);
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_plan_builder_free(&p);
  LANE(person_cleanup(database, "data-poison-conflict"));
  return fact("borrowed_transaction_lifecycle", "lifecycle", &json);
}

/* The ordered refusal a write left. */
static int check_ordered_refusal(type_bridge_status_t status) {
  type_bridge_execution_diagnostic_view_v1_t view;
  memset(&view, 0, sizeof(view));
  CHECK(status == TYPE_BRIDGE_STATUS_UNSUPPORTED);
  OK(type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &view));
  CHECK(view.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_UNSUPPORTED_CAPABILITY);
  CHECK(view.code.length == strlen("query_plan_ordered_collection_unsupported") &&
        memcmp(view.code.data, "query_plan_ordered_collection_unsupported", view.code.length) ==
            0);
  OK(type_bridge_execution_diagnostics_close(&diagnostics));
  return 0;
}

/* One statement of the ordered twins on a fresh plan, labelled for its twin. */
enum ordered_step {
  ENTITY_INSERT, ENTITY_PUT, ENTITY_COUNT, ENTITY_UPDATE, ENTITY_READ, ENTITY_DELETE,
  ROLE_INSERT, ROLE_PUT, ROLE_COUNT, ROLE_UPDATE, ROLE_READ, ROLE_DELETE,
  ENTITY_ALIASED, ROLE_PARTICIPANT
};

static int ordered_call(const type_bridge_database_t *database, enum ordered_step call,
                        const char *label, const iid_text_t *person_iid,
                        const iid_text_t *link_iid, type_bridge_rows_result_t **rows,
                        type_bridge_status_t *status) {
  type_bridge_plan_builder_t *p = NULL;
  fixture_person_handle_t person;
  fixture_network_link_handle_t link;
  fixture_person_set_t score;
  fixture_network_link_set_t nickname;
  tb_step_t step;
  uint32_t result = TYPE_BRIDGE_PLAN_STEP_ROWS;
  int write = 1;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  switch (call) {
  case ENTITY_INSERT: LANE(person_write(p, "data-ada", 0u, 0, &step)); break;
  case ENTITY_PUT: LANE(person_write(p, "data-ada", 1u, 0, &step)); break;
  case ENTITY_ALIASED: LANE(person_write(p, "data-ordered", 0u, 1, &step)); break;
  case ENTITY_COUNT:
  case ENTITY_UPDATE:
  case ENTITY_READ:
  case ENTITY_DELETE:
    OK(fixture_person_all(p, &person));
    if (call != ENTITY_COUNT)
      OK(fixture_person_where(p, &person, iid_in(p, person.binding, person_iid, 1u)));
    if (call == ENTITY_UPDATE) {
      memset(&score, 0, sizeof(score));
      score.score = tb_integer_64(30);
      OK(fixture_person_set(p, person, &score, &step));
    } else if (call == ENTITY_DELETE) {
      OK(fixture_person_delete(p, person, &step));
    } else {
      OK(fixture_person_rows(p, person, &step));
      write = 0;
      result = call == ENTITY_COUNT ? TYPE_BRIDGE_PLAN_STEP_COUNT : TYPE_BRIDGE_PLAN_STEP_ONE;
    }
    break;
  case ROLE_INSERT:
  case ROLE_PUT:
  case ROLE_PARTICIPANT:
    OK(fixture_person_get(p, "data-ada", &person));
    LANE(link_write(p, call == ROLE_PARTICIPANT ? "data-link-ordered" : "data-link-forward",
                    call == ROLE_PUT ? 1u : 0u, person, call == ROLE_PARTICIPANT, &step));
    break;
  default:
    OK(fixture_network_link_all(p, &link));
    if (call != ROLE_COUNT)
      OK(fixture_network_link_where(p, &link, iid_in(p, link.binding, link_iid, 1u)));
    if (call == ROLE_UPDATE) {
      memset(&nickname, 0, sizeof(nickname));
      nickname.nickname = tb_string(view_of("Ada"));
      OK(fixture_network_link_set(p, link, &nickname, &step));
    } else if (call == ROLE_DELETE) {
      OK(fixture_network_link_delete(p, link, &step));
    } else {
      OK(fixture_network_link_rows(p, link, &step));
      write = 0;
      result = call == ROLE_COUNT ? TYPE_BRIDGE_PLAN_STEP_COUNT : TYPE_BRIDGE_PLAN_STEP_ONE;
    }
    break;
  }
  plan_mark(label);
  *status = write ? type_bridge_database_write(database, p, &step, 1u, result, rows, &diagnostics)
                  : type_bridge_database_read(database, p, &step, 1u, result, rows, &diagnostics);
  plan_mark("");
  type_bridge_plan_builder_free(&p);
  return 0;
}

/* Plan twins of a person and a link whose ordered list and role stay empty;
 * steps refuse a non-empty one. */
static int empty_ordered_plans(const type_bridge_database_t *database) {
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  iid_text_t person_iid, link_iid, again;
  int64_t count = 0;
#define ORDERED(CALL, LABEL)                                                   \
  do {                                                                         \
    LANE(ordered_call(database, CALL, "ordered_distinct_collections." LABEL,   \
                      &person_iid, &link_iid, &rows, &status));                \
    OK(status);                                                                \
  } while (0)
  memset(&person_iid, 0, sizeof(person_iid));
  memset(&link_iid, 0, sizeof(link_iid));
  ORDERED(ENTITY_INSERT, "entity_insert");
  {
    const fixture_person_plan_view_t *person = NULL;
    OK(fixture_person_at(rows, 0u, 0u, &person, &diagnostics));
    LANE(copy_iid(person->iid, &person_iid));
    plan_identity("data-ada", person->iid);
    type_bridge_rows_result_free(&rows);
  }
  ORDERED(ENTITY_PUT, "entity_put");
  {
    const fixture_person_plan_view_t *person = NULL;
    OK(fixture_person_at(rows, 0u, 0u, &person, &diagnostics));
    LANE(copy_iid(person->iid, &again));
    CHECK(strcmp(again.text, person_iid.text) == 0);
    type_bridge_rows_result_free(&rows);
  }
  ORDERED(ENTITY_COUNT, "entity_count");
  LANE(read_count(&rows, &count));
  CHECK(count == 1);
  ORDERED(ENTITY_UPDATE, "entity_update");
  type_bridge_rows_result_free(&rows);
  ORDERED(ENTITY_READ, "entity_read");
  {
    const fixture_person_plan_view_t *person = NULL;
    OK(fixture_person_at(rows, 0u, 0u, &person, &diagnostics));
    CHECK(person->aliases_count == 0u);
    type_bridge_rows_result_free(&rows);
  }
  ORDERED(ROLE_INSERT, "role_insert");
  {
    const fixture_network_link_plan_view_t *link = NULL;
    OK(fixture_network_link_at(rows, 0u, 0u, &link, &diagnostics));
    LANE(copy_iid(link->iid, &link_iid));
    plan_identity("link-forward", link->iid);
    type_bridge_rows_result_free(&rows);
  }
  ORDERED(ROLE_PUT, "role_put");
  {
    const fixture_network_link_plan_view_t *link = NULL;
    OK(fixture_network_link_at(rows, 0u, 0u, &link, &diagnostics));
    LANE(copy_iid(link->iid, &again));
    CHECK(strcmp(again.text, link_iid.text) == 0);
    type_bridge_rows_result_free(&rows);
  }
  ORDERED(ROLE_COUNT, "role_count");
  LANE(read_count(&rows, &count));
  CHECK(count == 1);
  ORDERED(ROLE_UPDATE, "role_update");
  type_bridge_rows_result_free(&rows);
  ORDERED(ROLE_READ, "role_read");
  {
    const fixture_network_link_plan_view_t *link = NULL;
    OK(fixture_network_link_at(rows, 0u, 0u, &link, &diagnostics));
    CHECK(link->participant_count == 0u);
    type_bridge_rows_result_free(&rows);
  }
  LANE(ordered_call(database, ENTITY_ALIASED, "ordered_distinct_collections.refused_nonempty",
                    &person_iid, &link_iid, &rows, &status));
  CHECK(rows == NULL);
  LANE(check_ordered_refusal(status));
  LANE(ordered_call(database, ROLE_PARTICIPANT, "ordered_distinct_collections.refused_nonempty",
                    &person_iid, &link_iid, &rows, &status));
  CHECK(rows == NULL);
  LANE(check_ordered_refusal(status));
  ORDERED(ROLE_DELETE, "role_delete");
  type_bridge_rows_result_free(&rows);
  ORDERED(ENTITY_DELETE, "entity_delete");
  type_bridge_rows_result_free(&rows);
#undef ORDERED
  {
    type_bridge_plan_builder_t *p = NULL;
    fixture_person_handle_t all;
    tb_step_t step;
    OK(fixture_plan_open(NULL, &p, &diagnostics));
    OK(fixture_person_all(p, &all));
    OK(fixture_person_rows(p, all, &step));
    LANE(fire(database, 0, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
    LANE(read_count(&rows, &count));
    type_bridge_plan_builder_free(&p);
    CHECK(count == 0);
  }
  return 0;
}

/* Every Models runtime lane, in the order the other SDKs run them; the
 * database holds no person, link, counter or membership before or after. */
int sdk_models_step_lanes(const type_bridge_database_t *database) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_robot_values_t robot;
  fixture_robot_handle_t stored_robot;
  tb_step_t step;
  LANE(entity_batch(database));
  LANE(relation_batch(database));
  LANE(counter_batch(database));
  LANE(unkeyed_counter(database));
  memset(&robot, 0, sizeof(robot));
  robot.robot_id = -7;
  robot.val_constrained = 20;
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_robot_insert(p, &robot, &step, NULL));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  LANE(unkeyed_membership(database));
  LANE(step_transactions(database));
  OK(fixture_plan_open(NULL, &p, &diagnostics));
  OK(fixture_robot_get(p, -7, &stored_robot));
  OK(fixture_robot_delete(p, stored_robot, &step));
  LANE(fire(database, 1, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  LANE(person_cleanup(database, "data-ada"));
  LANE(person_cleanup(database, "data-dana"));
  LANE(empty_ordered_plans(database));
  CHECK(diagnostics == NULL);
  return 0;
}
