#define _POSIX_C_SOURCE 200809L

/* The generated C live consumer: every lane is a step statement of the
 * public step API and the generated step layer. */
#include <errno.h>
#include <inttypes.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

static void plan_mark(const char *name) {
  const char *path = getenv("TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL");
  if (path != NULL) {
    FILE *file = fopen(path, "w");
    if (file == NULL || fputs(name, file) < 0 || fclose(file) != 0) abort();
  }
}

static int printable(type_bridge_byte_view_t text) {
  size_t index;
  for (index = 0u; index < text.length; ++index) {
    if (text.data[index] < 0x20u || text.data[index] > 0x7eu ||
        text.data[index] == '"' || text.data[index] == '\\') {
      return 0;
    }
  }
  return text.length > 0u;
}

static int contains(type_bridge_byte_view_t text, const char *secret) {
  const size_t length = strlen(secret);
  size_t index;
  for (index = 0u; index + length <= text.length; ++index) {
    if (memcmp(text.data + index, secret, length) == 0) return 1;
  }
  return 0;
}

/* A step one() over the two people answers two rows. Prints the refusal as
 * the structured_query_diagnostic fact; 1 when it was measured. */
static int sdk_queries_step_cardinality(const type_bridge_database_t *database,
                                        const type_bridge_iid_t *const *people) {
  static const char *const secrets[] = {"query-ada", "query-dana", "localhost", "password"};
  type_bridge_plan_builder_t *plan = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
  fixture_person_handle_t person;
  tb_step_t step;
  type_bridge_status_t status;
  int redacted = 1;
  int measured = 0;
  size_t index;
  if (fixture_plan_open(NULL, &plan, &diagnostics) != TYPE_BRIDGE_STATUS_OK ||
      fixture_person_all(plan, &person) != TYPE_BRIDGE_STATUS_OK ||
      fixture_person_where(plan, &person,
                           type_bridge_plan_step_iid_in(plan, person.binding, people, 2u)) !=
          TYPE_BRIDGE_STATUS_OK ||
      fixture_person_rows(plan, person, &step) != TYPE_BRIDGE_STATUS_OK) {
    goto cleanup;
  }
  plan_mark("structured_query_diagnostic.one");
  status = type_bridge_database_read(database, plan, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ONE,
                                     &rows, &diagnostics);
  plan_mark("");
  if (status == TYPE_BRIDGE_STATUS_OK || rows != NULL ||
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &diagnostic) !=
          TYPE_BRIDGE_STATUS_OK ||
      diagnostic.category != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CARDINALITY ||
      diagnostic.path_count != 0u || diagnostic.detail_count != 1u ||
      type_bridge_execution_diagnostics_detail_get_v1(diagnostics, 0u, 0u, &detail) !=
          TYPE_BRIDGE_STATUS_OK ||
      detail.kind != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COUNT ||
      !printable(diagnostic.code) || !printable(diagnostic.message) || !printable(detail.key)) {
    goto cleanup;
  }
  for (index = 0u; index < sizeof(secrets) / sizeof(secrets[0]); ++index) {
    redacted = redacted && !contains(diagnostic.message, secrets[index]);
  }
  measured =
      printf("TYPE_BRIDGE_C_FACT\tstructured_query_diagnostic\tdiagnostic\t"
             "{\"category\":\"cardinality\",\"code\":\"%.*s\",\"details\":{\"%.*s\":"
             "{\"kind\":\"count\",\"value\":\"%" PRIu64 "\"}},\"message\":\"%.*s\","
             "\"path\":[],\"redacted\":%s}\n",
             (int)diagnostic.code.length, (const char *)diagnostic.code.data,
             (int)detail.key.length, (const char *)detail.key.data, detail.unsigned_value,
             (int)diagnostic.message.length, (const char *)diagnostic.message.data,
             redacted ? "true" : "false") > 0;
cleanup:
  if (!measured && diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &diagnostic) ==
          TYPE_BRIDGE_STATUS_OK) {
    fprintf(stderr, "step one(): %.*s: %.*s\n", (int)diagnostic.code.length,
            (const char *)diagnostic.code.data, (int)diagnostic.message.length,
            (const char *)diagnostic.message.data);
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  type_bridge_plan_builder_free(&plan);
  return measured;
}

/* The CRUD and lifecycle lanes. The setup writes what the typed query lane
 * reads; the finish removes it again, then runs the relation CRUD and the
 * person deletes. Every reported value is read back from the database. */

#define STEP_IID_TEXT 160u
#define STEP_KEY_TEXT 64u
/* A person's aliases and a link's participants go in. The artifact
 * journey's Models package orders both lists, which no step insert writes,
 * so it sets this to 0. */
#define STEP_UNORDERED_LISTS 1

#define REQUIRE(condition)                                                     \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C step lane failure at line %d\n", __LINE__);           \
      step_report(live->diagnostics);                                          \
      return 0;                                                                \
    }                                                                          \
  } while (0)

/* The connection (a database, or a proxy when `proxy` is set), the one
 * plan every statement of a lane is recorded on, the answer of the last
 * fired statement, and the proof kind its facts are printed under. */
typedef struct step_live {
  const type_bridge_database_t *database;
  const type_bridge_proxy_connection_t *proxy;
  const char *proof;
  /* The plan twin call the next fired statement is, on the direct
   * connection: a capture build records its plans under this name. */
  const char *label;
  type_bridge_plan_builder_t *plan;
  type_bridge_rows_result_t *rows;
  type_bridge_execution_diagnostics_t *diagnostics;
} step_live_t;

typedef struct step_iid {
  type_bridge_iid_t *typed;
  char text[STEP_IID_TEXT];
} step_iid_t;

/* A person as the journey writes it; NULL leaves an optional field out. */
typedef struct step_person {
  const char *identifier;
  const char *alias;
  const char *nickname;
  int64_t score;
  int64_t foo_bar;
  int64_t score_gte;
  uint8_t boolean_value;
  int64_t constrained;
  const char *date;
  const char *datetime;
  const char *datetime_tz;
  const char *decimal;
  uint64_t double_bits;
  const char *duration;
} step_person_t;

static const step_person_t query_ada = {
    "query-ada", "analyst", "Ada", 36, 136, 40, 0u, 38, "2026-08-12",
    "2026-08-12T09:30:00", "2026-08-12T09:30:00Z", "38.5",
    UINT64_C(0x4043000000000000), "PT38S"};
static const step_person_t query_dana = {
    "query-dana", "engineer", NULL, 45, 145, 40, 1u, 45, "2026-08-13",
    "2026-08-13T10:45:00", "2026-08-13T10:45:00Z", "45.5",
    UINT64_C(0x4046800000000000), "PT45S"};
static const step_person_t cara = {
    "cara", "cara-alias", NULL, 25, 125, 24, 1u, 40, "2026-08-11",
    "2026-08-11T07:30:00.5", "2026-08-11T07:30:00Z", "12.5",
    UINT64_C(0x3ff8000000000000), "P1D"};
static const step_person_t temporal = {
    "temporal-fidelity", "temporal-fidelity-alias", NULL, 1, 101, 0, 1u, 40,
    "-0001-01-01", "2024-01-01T00:00:00.123456789",
    "2024-01-01T00:00:00.123456789[Asia/Seoul]", "12.5",
    UINT64_C(0x3ff8000000000000), "P1M"};

/* What the setup wrote, for the typed query lane and the finish. */
static struct {
  step_live_t live;
  step_iid_t ada, cara, dana, employee, manager, membership, network_link;
  char entity_key[STEP_KEY_TEXT];
  char relation_player_key[STEP_KEY_TEXT];
  bool entity_created, entity_read_after_create, relation_created;
} crud;

static void step_report(type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t item;
  if (diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &item) ==
          TYPE_BRIDGE_STATUS_OK) {
    fprintf(stderr, "%.*s: %.*s\n", (int)item.code.length, (const char *)item.code.data,
            (int)item.message.length, (const char *)item.message.data);
  }
}

static type_bridge_byte_view_t step_view_of(const char *text) {
  type_bridge_byte_view_t view;
  view.data = (const uint8_t *)text;
  view.length = strlen(text);
  return view;
}

static int same(const char *actual, const char *expected) {
  return actual != NULL && expected != NULL && strcmp(actual, expected) == 0;
}

static int copy_text(const char *text, char *output, size_t capacity) {
  if (text == NULL || !printable(step_view_of(text)) || strlen(text) >= capacity) return 0;
  memcpy(output, text, strlen(text) + 1u);
  return 1;
}

static int copy_view(type_bridge_byte_view_t text, char *output, size_t capacity) {
  if (!printable(text) || text.length >= capacity) return 0;
  memcpy(output, text.data, text.length);
  output[text.length] = '\0';
  return 1;
}

static int copy_step_iid(const char *text, step_iid_t *output) {
  return copy_text(text, output->text, sizeof(output->text)) &&
         type_bridge_iid_open(step_view_of(output->text), &output->typed) ==
             TYPE_BRIDGE_STATUS_OK;
}

static int open_live(const type_bridge_database_t *database, step_live_t *live) {
  memset(live, 0, sizeof(*live));
  live->database = database;
  live->proof = "direct_runtime";
  REQUIRE(fixture_plan_open(NULL, &live->plan, &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

static void close_live(step_live_t *live) {
  type_bridge_rows_result_free(&live->rows);
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  type_bridge_plan_builder_free(&live->plan);
}

/* Fire `count` steps as one read or write, answering as `result`; the
 * previous answer is freed first. */
static int fire_steps(step_live_t *live, bool write, const tb_step_t *steps, size_t count,
                      uint32_t result) {
  const char *label = live->proxy == NULL ? live->label : NULL;
  type_bridge_status_t status;
  live->label = NULL;
  type_bridge_rows_result_free(&live->rows);
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  if (label != NULL) plan_mark(label);
  if (live->proxy != NULL) {
    status = write ? type_bridge_proxy_connection_write(live->proxy, live->plan, steps, count,
                                                        result, &live->rows, &live->diagnostics)
                   : type_bridge_proxy_connection_read(live->proxy, live->plan, steps, count,
                                                       result, &live->rows, &live->diagnostics);
  } else {
    status = write ? type_bridge_database_write(live->database, live->plan, steps, count,
                                                result, &live->rows, &live->diagnostics)
                   : type_bridge_database_read(live->database, live->plan, steps, count,
                                               result, &live->rows, &live->diagnostics);
  }
  if (label != NULL) plan_mark("");
  REQUIRE(status == TYPE_BRIDGE_STATUS_OK && live->rows != NULL);
  return 1;
}

static int fire(step_live_t *live, bool write, tb_step_t step, uint32_t result) {
  return fire_steps(live, write, &step, 1u, result);
}

static int answered_integer(step_live_t *live, int64_t *out) {
  REQUIRE(type_bridge_rows_result_integer_64(live->rows, 0u, 0u, out, &live->diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  return 1;
}

static int answered_rows(step_live_t *live, size_t *out) {
  REQUIRE(type_bridge_rows_result_count(live->rows, out, &live->diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  return 1;
}

static int type_of(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                   uint32_t *out_type) {
  REQUIRE(type_bridge_plan_builder_type_token(live->plan, model,
                                              step_view_of("fixture_plan_open"),
                                              out_type) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* The thing of `model` (subtypes included) whose iid is `iid`. */
static int thing_at(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                    const step_iid_t *iid, uint32_t *out_thing) {
  const type_bridge_iid_t *one[1];
  uint32_t type = 0u;
  uint32_t thing = 0u;
  one[0] = iid->typed;
  REQUIRE(type_of(live, model, &type));
  REQUIRE(type_bridge_plan_step_thing(live->plan, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, type,
                                      &thing) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_thing_and(
              live->plan, thing, type_bridge_plan_step_iid_in(live->plan, thing, one, 1u),
              out_thing) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* Read the `model` row whose iid is `iid`; `*out_found` says whether one
 * is stored, and live->rows holds it. */
static int read_at(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                   const step_iid_t *iid, bool *out_found) {
  uint32_t thing = 0u;
  tb_step_t step;
  size_t count = 0u;
  REQUIRE(thing_at(live, model, iid, &thing));
  REQUIRE(type_bridge_plan_step_of(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_FIRST));
  REQUIRE(answered_rows(live, &count) && count <= 1u);
  *out_found = count == 1u;
  return 1;
}

/* Every stored `model` thing, subtypes included. */
static int count_of(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                    int64_t *out_count) {
  uint32_t type = 0u;
  uint32_t thing = 0u;
  tb_step_t step;
  REQUIRE(type_of(live, model, &type));
  REQUIRE(type_bridge_plan_step_thing(live->plan, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, type,
                                      &thing) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_of(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_COUNT));
  return answered_integer(live, out_count);
}

/* Delete the `model` thing at `iid`: `*out_deleted` is how many the write
 * removed, and a read afterwards must find none. */
static int delete_at(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                     const step_iid_t *iid, int64_t *out_deleted) {
  uint32_t thing = 0u;
  tb_step_t step;
  bool found = true;
  REQUIRE(thing_at(live, model, iid, &thing));
  REQUIRE(type_bridge_plan_step_delete(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_COUNT));
  REQUIRE(answered_integer(live, out_deleted));
  REQUIRE(read_at(live, model, iid, &found) && !found);
  return 1;
}

static int delete_once(step_live_t *live, const type_bridge_projected_token_v1_t *model,
                       const step_iid_t *iid) {
  int64_t deleted = 0;
  REQUIRE(delete_at(live, model, iid, &deleted) && deleted == 1);
  return 1;
}

/* The person row of the last answer matches `fixture` with `score` and
 * `foo_bar` (the fields a set changes). */
static int person_matches(const fixture_person_plan_view_t *person,
                          const step_person_t *fixture, int64_t score, int64_t foo_bar) {
  double double_value;
  memcpy(&double_value, &fixture->double_bits, sizeof(double_value));
  return person != NULL && same(person->identifier, fixture->identifier) &&
         (STEP_UNORDERED_LISTS
              ? person->aliases_count == 1u && same(person->aliases[0], fixture->alias)
              : person->aliases_count == 0u) &&
         (fixture->nickname == NULL
              ? !person->has_nickname
              : person->has_nickname && same(person->nickname, fixture->nickname)) &&
         person->score == score && person->has_foo_zubar && person->foo_zubar == foo_bar &&
         person->has_score_zugte && person->score_zugte == fixture->score_gte &&
         person->val_bool == (fixture->boolean_value != 0u) &&
         person->val_constrained == fixture->constrained &&
         same(person->val_date, fixture->date) &&
         same(person->val_datetime, fixture->datetime) &&
         same(person->val_datetime_tz, fixture->datetime_tz) &&
         same(person->val_decimal, fixture->decimal) &&
         memcmp(&person->val_double, &double_value, sizeof(double_value)) == 0 &&
         same(person->val_duration, fixture->duration);
}

/* Insert (put 0) or put (put 1) a person through the generic insert: the
 * generated one is absent because a person owns several aliases. */
static int write_person(step_live_t *live, const step_person_t *fixture, uint8_t put,
                        step_iid_t *out_iid) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t ordinal = fixture_person_model.ordinal;
  const fixture_person_plan_view_t *person = NULL;
  uint32_t fields[14];
  uint32_t values[14];
  size_t n = 0u;
  uint32_t type = 0u;
  uint32_t created = 0u;
  double double_value;
  tb_step_t step;
  int ok = 1;
  memcpy(&double_value, &fixture->double_bits, sizeof(double_value));
  REQUIRE(type_of(live, &fixture_person_model, &type));
#define FIELD(index, call)                                                     \
  do {                                                                         \
    fields[n] = type_bridge_plan_builder_model_field(p, ordinal, (index));     \
    ok = ok && (call) == TYPE_BRIDGE_STATUS_OK;                                \
    ++n;                                                                       \
  } while (0)
  if (STEP_UNORDERED_LISTS) {
    FIELD(0u, type_bridge_plan_string_step_value(p, tb_string(step_view_of(fixture->alias)),
                                                 &values[n]));
  }
  FIELD(1u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->foo_bar),
                                                   &values[n]));
  FIELD(2u, type_bridge_plan_string_step_value(p, tb_string(step_view_of(fixture->identifier)),
                                               &values[n]));
  if (fixture->nickname != NULL) {
    FIELD(3u, type_bridge_plan_string_step_value(
                  p, tb_string(step_view_of(fixture->nickname)), &values[n]));
  }
  FIELD(4u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->score),
                                                   &values[n]));
  FIELD(5u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->score_gte),
                                                   &values[n]));
  FIELD(6u, type_bridge_plan_bool_step_value(p, tb_bool(fixture->boolean_value), &values[n]));
  FIELD(7u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->constrained),
                                                   &values[n]));
  FIELD(8u, type_bridge_plan_date_step_value(p, tb_date(step_view_of(fixture->date)),
                                             &values[n]));
  FIELD(9u, type_bridge_plan_datetime_step_value(
                p, tb_datetime(step_view_of(fixture->datetime)), &values[n]));
  FIELD(10u, type_bridge_plan_datetime_tz_step_value(
                 p, tb_datetime_tz(step_view_of(fixture->datetime_tz)), &values[n]));
  FIELD(11u, type_bridge_plan_decimal_step_value(
                 p, tb_decimal(step_view_of(fixture->decimal)), &values[n]));
  FIELD(12u, type_bridge_plan_double_64_step_value(p, tb_double_64(double_value), &values[n]));
  FIELD(13u, type_bridge_plan_duration_step_value(
                 p, tb_duration(step_view_of(fixture->duration)), &values[n]));
#undef FIELD
  REQUIRE(ok);
  REQUIRE(type_bridge_plan_step_insert(p, type, put, fields, values, n, NULL, NULL, 0u, &step,
                                       &created) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_person_at(live->rows, 0u, 0u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          person_matches(person, fixture, fixture->score, fixture->foo_bar) &&
          copy_step_iid(person->iid, out_iid));
  return 1;
}

/* The person at `iid` as a handle on the lane's plan. */
static int person_handle(step_live_t *live, const step_iid_t *iid,
                         fixture_person_handle_t *out) {
  const type_bridge_iid_t *one[1];
  one[0] = iid->typed;
  REQUIRE(fixture_person_all(live->plan, out) == TYPE_BRIDGE_STATUS_OK &&
          fixture_person_where(live->plan, out,
                               type_bridge_plan_step_iid_in(live->plan, out->binding, one,
                                                            1u)) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* Exactly the membership at `iid`: TypeDB refuses `links (member: ...)`
 * on a membership that may be an employment, which specialises member. */
static int membership_handle(step_live_t *live, const step_iid_t *iid,
                             fixture_membership_handle_t *out) {
  const type_bridge_iid_t *one[1];
  one[0] = iid->typed;
  REQUIRE(fixture_membership_exact(live->plan, out) == TYPE_BRIDGE_STATUS_OK &&
          fixture_membership_where(
              live->plan, out,
              type_bridge_plan_step_iid_in(live->plan, out->binding, one, 1u)) ==
              TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* The person at `iid`, read back; NULL when none is stored. */
static int read_person(step_live_t *live, const step_iid_t *iid,
                       const fixture_person_plan_view_t **out) {
  bool found = false;
  *out = NULL;
  REQUIRE(read_at(live, &fixture_person_model, iid, &found));
  if (found) {
    REQUIRE(fixture_person_at(live->rows, 0u, 0u, out, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            *out != NULL);
  }
  return 1;
}

/* Set the person's score and foo__bar (0: leave it); the set answers the
 * person it wrote. */
static int set_person(step_live_t *live, const step_iid_t *iid, int64_t score,
                      int64_t foo_bar, const fixture_person_plan_view_t **out) {
  fixture_person_handle_t person;
  fixture_person_set_t values;
  tb_step_t step;
  memset(&values, 0, sizeof(values));
  values.score = tb_integer_64(score);
  if (foo_bar != 0) {
    values.foo_zubar = tb_integer_64(foo_bar);
  }
  REQUIRE(person_handle(live, iid, &person));
  REQUIRE(fixture_person_set(live->plan, person, &values, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_person_at(live->rows, 0u, 0u, out, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          *out != NULL && same((*out)->iid, iid->text));
  return 1;
}

/* The membership row of the last answer has `person` as its only member;
 * the member's key goes to `out_key` when it is not NULL. */
static int member_is(step_live_t *live, const step_iid_t *person, char *out_key,
                     size_t key_size) {
  const fixture_membership_plan_view_t *membership = NULL;
  const fixture_membership_plan_member_player_view_t *member = NULL;
  REQUIRE(fixture_membership_at(live->rows, 0u, 0u, &membership, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          membership != NULL && membership->kind == fixture_membership_model.ordinal &&
          membership->value.membership.member_count == 1u);
  member = &membership->value.membership.member[0];
  REQUIRE(member->kind == fixture_person_model.ordinal &&
          same(member->value.person.iid, person->text));
  if (out_key != NULL) {
    REQUIRE(copy_text(member->value.person.identifier, out_key, key_size));
  }
  return 1;
}

/* Insert (put 0) or put (put 1) a membership whose member is `person`;
 * the caller closes `out_iid->typed`. */
static int write_membership(step_live_t *live, const step_iid_t *person, uint8_t put,
                            step_iid_t *out_iid) {
  fixture_membership_values_t values;
  const fixture_membership_plan_view_t *membership = NULL;
  tb_step_t step;
  memset(&values, 0, sizeof(values));
  REQUIRE(person_handle(live, person, &values.member.person));
  REQUIRE((put ? fixture_membership_put(live->plan, &values, &step, NULL)
               : fixture_membership_insert(live->plan, &values, &step, NULL)) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(member_is(live, person, NULL, 0u));
  REQUIRE(fixture_membership_at(live->rows, 0u, 0u, &membership, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          copy_step_iid(membership->value.membership.iid, out_iid));
  return 1;
}

static int emit_fact(const char *proof, const char *observation_ref, const char *json) {
  return printf("TYPE_BRIDGE_C_FACT\t%s\t%s\t%s\n", observation_ref, proof, json) > 0;
}

/* P4 temporal replacement fidelity: a set of another field keeps the
 * temporal values exactly as written. */
static int sdk_steps_temporal_replacement(const type_bridge_database_t *database) {
  step_live_t storage;
  step_live_t *live = &storage;
  step_iid_t iid = {NULL, {0}};
  const fixture_person_plan_view_t *person = NULL;
  int64_t deleted = 0;
  int measured = 0;
  if (!open_live(database, live)) return 0;
  if (write_person(live, &temporal, 0u, &iid) && read_person(live, &iid, &person) &&
      person_matches(person, &temporal, temporal.score, temporal.foo_bar) &&
      set_person(live, &iid, 2, 0, &person) &&
      person_matches(person, &temporal, 2, temporal.foo_bar) &&
      read_person(live, &iid, &person) &&
      person_matches(person, &temporal, 2, temporal.foo_bar) &&
      delete_at(live, &fixture_person_model, &iid, &deleted) && deleted == 1) {
    puts("P4 temporal replacement fidelity: passed");
    measured = 1;
  }
  type_bridge_iid_close(&iid.typed);
  close_live(live);
  return measured;
}

static int crud_setup(step_live_t *live) {
  const fixture_person_plan_view_t *person = NULL;
  int64_t count = -1;
  /* Ada: insert, read, count, then two sets. */
  REQUIRE(write_person(live, &query_ada, 0u, &crud.ada));
  crud.entity_created = true;
  REQUIRE(fixture_person_at(live->rows, 0u, 0u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          copy_text(person->identifier, crud.entity_key, sizeof(crud.entity_key)));
  puts("P4 database insert: passed");
  REQUIRE(read_person(live, &crud.ada, &person) &&
          person_matches(person, &query_ada, 36, 136));
  crud.entity_read_after_create = true;
  puts("P4 database get: passed");
  REQUIRE(count_of(live, &fixture_person_model, &count) && count == 1);
  puts("P4 database count: passed");
  REQUIRE(set_person(live, &crud.ada, 37, 137, &person) &&
          person_matches(person, &query_ada, 37, 137));
  REQUIRE(set_person(live, &crud.ada, 38, 138, &person) &&
          person_matches(person, &query_ada, 38, 138));
  REQUIRE(read_person(live, &crud.ada, &person) &&
          person_matches(person, &query_ada, 38, 138));
  puts("P4 database update: passed");
  REQUIRE(write_person(live, &cara, 1u, &crud.cara));
  REQUIRE(write_person(live, &query_dana, 1u, &crud.dana));
  REQUIRE(count_of(live, &fixture_person_model, &count) && count == 3);
  puts("P4 database put: passed");

  /* A party subtype pair, a membership and a network link for the query
   * lane. */
  {
    fixture_employee_values_t employee_values;
    fixture_manager_values_t manager_values;
    const fixture_employee_plan_view_t *employee = NULL;
    const fixture_manager_plan_view_t *manager = NULL;
    tb_step_t step;
    memset(&employee_values, 0, sizeof(employee_values));
    employee_values.identifier = "query-employee";
    employee_values.party_name = "Query Employee";
    employee_values.rank = 3;
    REQUIRE(fixture_employee_insert(live->plan, &employee_values, &step, NULL) ==
            TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(fixture_employee_at(live->rows, 0u, 0u, &employee, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            employee->kind == fixture_employee_model.ordinal &&
            employee->value.employee.rank == 3 &&
            copy_step_iid(employee->value.employee.iid, &crud.employee));
    memset(&manager_values, 0, sizeof(manager_values));
    manager_values.identifier = "query-manager";
    manager_values.manager_note = "query lead";
    manager_values.party_name = "Query Manager";
    manager_values.rank = 5;
    REQUIRE(fixture_manager_insert(live->plan, &manager_values, &step, NULL) ==
            TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(fixture_manager_at(live->rows, 0u, 0u, &manager, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            manager->rank == 5 && copy_step_iid(manager->iid, &crud.manager));
  }
  REQUIRE(write_membership(live, &crud.ada, 0u, &crud.membership));
  crud.relation_created = true;
  REQUIRE(member_is(live, &crud.ada, crud.relation_player_key,
                    sizeof(crud.relation_player_key)));
  {
    /* participant takes several players, so the generated insert is
     * absent; the generic insert names each role. */
    type_bridge_plan_builder_t *p = live->plan;
    const uint32_t ordinal = fixture_network_link_model.ordinal;
    const fixture_network_link_plan_view_t *link = NULL;
    fixture_person_handle_t ada;
    fixture_person_handle_t dana;
    uint32_t type = 0u;
    uint32_t created = 0u;
    uint32_t field = 0u;
    uint32_t value = 0u;
    uint32_t roles[4];
    uint32_t players[4];
    tb_step_t step;
    REQUIRE(type_of(live, &fixture_network_link_model, &type));
    REQUIRE(person_handle(live, &crud.ada, &ada) && person_handle(live, &crud.dana, &dana));
    field = type_bridge_plan_builder_model_field(p, ordinal, 0u);
    REQUIRE(type_bridge_plan_string_step_value(p, tb_string(step_view_of("query-link")),
                                               &value) == TYPE_BRIDGE_STATUS_OK);
    roles[0] = type_bridge_plan_builder_model_role(p, ordinal, 1u); /* origin */
    players[0] = ada.binding;
    roles[1] = type_bridge_plan_builder_model_role(p, ordinal, 0u); /* destination */
    players[1] = dana.binding;
    roles[2] = type_bridge_plan_builder_model_role(p, ordinal, 2u); /* participant */
    players[2] = ada.binding;
    roles[3] = roles[2];
    players[3] = dana.binding;
    REQUIRE(type_bridge_plan_step_insert(p, type, 0u, &field, &value, 1u, roles, players,
                                         STEP_UNORDERED_LISTS ? 4u : 2u, &step,
                                         &created) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(fixture_network_link_at(live->rows, 0u, 0u, &link, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            same(link->identifier, "query-link") && link->origin_count == 1u &&
            link->destination_count == 1u &&
            link->participant_count == (STEP_UNORDERED_LISTS ? 2u : 0u) &&
            copy_step_iid(link->iid, &crud.network_link));
  }
  puts("C14/C16/C17 query fixture subtype and relation data: passed");
  return 1;
}

/* A capture build's plans name a journey record's IID as the record. */
static int plan_record(const char *name, const step_iid_t *iid) {
  const char *path = getenv("TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS");
  FILE *file;
  if (path == NULL) return 1;
  file = fopen(path, "a");
  return file != NULL && fprintf(file, "[\"%s\",\"%s\"]\n", name, iid->text) > 0 &&
         fclose(file) == 0;
}

/* Write the people, parties and relations the typed query lanes read; their
 * iids stay valid until sdk_steps_crud_finish. */
static int sdk_steps_crud_setup(const type_bridge_database_t *database) {
  memset(&crud, 0, sizeof(crud));
  return open_live(database, &crud.live) && crud_setup(&crud.live) &&
         plan_record("query-ada", &crud.ada) && plan_record("query-dana", &crud.dana) &&
         plan_record("query-employee", &crud.employee) &&
         plan_record("query-manager", &crud.manager) &&
         plan_record("query-membership", &crud.membership) &&
         plan_record("query-link", &crud.network_link);
}

/* The typed query lanes. Each fact is what step statements answer over
 * the setup's data; the harness compares it with the journey. */

#define PERSON_NICKNAME 3u
#define PERSON_SCORE 4u
/* Ada's score floor: the journey's comparison operand. */
#define SCORE_OPERAND 40

#define STEP_JSON_TEXT 2048u

typedef struct step_json {
  char text[STEP_JSON_TEXT];
  size_t length;
  bool ok;
} step_json_t;

typedef struct step_keys {
  char key[4][STEP_KEY_TEXT];
  size_t count;
} step_keys_t;

static void json_put(step_json_t *json, const char *format, ...) {
  va_list arguments;
  int written;
  if (!json->ok) return;
  va_start(arguments, format);
  written = vsnprintf(json->text + json->length, sizeof(json->text) - json->length, format,
                      arguments);
  va_end(arguments);
  if (written < 0 || (size_t)written >= sizeof(json->text) - json->length) {
    json->ok = false;
    return;
  }
  json->length += (size_t)written;
}

static void json_keys(step_json_t *json, const step_keys_t *keys) {
  size_t index;
  json_put(json, "[");
  for (index = 0u; index < keys->count; ++index) {
    json_put(json, "%s\"%s\"", index ? "," : "", keys->key[index]);
  }
  json_put(json, "]");
}

/* The direct connection's facts, which the proxy's must equal. */
static struct {
  const char *observation_ref;
  char json[STEP_JSON_TEXT];
} direct_facts[16];
static size_t direct_fact_count;

/* Print a lane's fact; on the proxy, only when the direct connection
 * printed the same one. */
static int emit_json(step_live_t *live, const char *observation_ref, const step_json_t *json) {
  size_t index;
  if (!json->ok) return 0;
  if (live->proxy == NULL) {
    REQUIRE(direct_fact_count < sizeof(direct_facts) / sizeof(direct_facts[0]));
    direct_facts[direct_fact_count].observation_ref = observation_ref;
    memcpy(direct_facts[direct_fact_count].json, json->text, json->length + 1u);
    ++direct_fact_count;
  } else {
    for (index = 0u; index < direct_fact_count; ++index) {
      if (strcmp(direct_facts[index].observation_ref, observation_ref) == 0) break;
    }
    if (index == direct_fact_count || strcmp(direct_facts[index].json, json->text) != 0) {
      fprintf(stderr, "%s through the proxy: %s\ndirect: %s\n", observation_ref, json->text,
              index == direct_fact_count ? "(none)" : direct_facts[index].json);
      return 0;
    }
  }
  return emit_fact(live->proof, observation_ref, json->text);
}

/* TypeDB orders no collected list: its members compare as a set. */
static void sort_keys(step_keys_t *keys) {
  size_t index;
  for (index = 1u; index < keys->count; ++index) {
    size_t at = index;
    char held[STEP_KEY_TEXT];
    memcpy(held, keys->key[index], sizeof(held));
    while (at > 0u && strcmp(keys->key[at - 1u], held) > 0) {
      memcpy(keys->key[at], keys->key[at - 1u], sizeof(held));
      --at;
    }
    memcpy(keys->key[at], held, sizeof(held));
  }
}

/* Ada or Dana, by key: the people the journey reads. */
static int people(step_live_t *live, fixture_person_handle_t *out) {
  type_bridge_plan_builder_t *p = live->plan;
  tb_cond_t either[2];
  REQUIRE(fixture_person_all(p, out) == TYPE_BRIDGE_STATUS_OK);
  either[0] = tb_string_eq(fixture_person_plan_identifier(p, *out),
                           tb_string(step_view_of(query_ada.identifier)));
  either[1] = tb_string_eq(fixture_person_plan_identifier(p, *out),
                           tb_string(step_view_of(query_dana.identifier)));
  REQUIRE(fixture_person_where(p, out, type_bridge_plan_step_any(p, either, 2u)) ==
          TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* `h`'s rows sorted by identifier. */
static int by_identifier(step_live_t *live, fixture_person_handle_t h, tb_step_t *out) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t direction = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  uint32_t key = 0u;
  REQUIRE(fixture_person_rows(p, h, out) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_string_step_value(p, fixture_person_plan_identifier(p, h), &key) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_sort(p, *out, &key, &direction, 1u, out) ==
          TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* The identifiers of the people in `column` of the last answer. */
static int person_keys(step_live_t *live, size_t column, step_keys_t *out) {
  const fixture_person_plan_view_t *person = NULL;
  size_t row;
  memset(out, 0, sizeof(*out));
  REQUIRE(answered_rows(live, &out->count) && out->count <= 4u);
  for (row = 0u; row < out->count; ++row) {
    REQUIRE(fixture_person_at(live->rows, row, column, &person, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            person != NULL && copy_text(person->identifier, out->key[row], STEP_KEY_TEXT));
  }
  return 1;
}

static int read_keys(step_live_t *live, tb_step_t step, uint32_t result, step_keys_t *out) {
  REQUIRE(fire(live, false, step, result));
  return person_keys(live, 0u, out);
}

/* `people` refined by `condition`, read in identifier order. */
static int people_where(step_live_t *live, tb_cond_t (*condition)(step_live_t *,
                                                                  fixture_person_handle_t),
                        step_keys_t *out) {
  fixture_person_handle_t h;
  tb_step_t step;
  REQUIRE(people(live, &h));
  if (condition != NULL) {
    REQUIRE(fixture_person_where(live->plan, &h, condition(live, h)) == TYPE_BRIDGE_STATUS_OK);
  }
  REQUIRE(by_identifier(live, h, &step));
  return read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, out);
}

static tb_cond_t owns_score(step_live_t *live, fixture_person_handle_t h) {
  return type_bridge_plan_step_has(
      live->plan, h.binding,
      type_bridge_plan_builder_model_field(live->plan, h.model_ordinal, PERSON_SCORE), 1u);
}

static tb_cond_t owns_nickname(step_live_t *live, fixture_person_handle_t h) {
  return type_bridge_plan_step_has(
      live->plan, h.binding,
      type_bridge_plan_builder_model_field(live->plan, h.model_ordinal, PERSON_NICKNAME), 1u);
}

static tb_cond_t score_at_least_operand(step_live_t *live, fixture_person_handle_t h) {
  return tb_integer_64_ge(fixture_person_plan_score(live->plan, h), tb_integer_64(SCORE_OPERAND));
}

static tb_cond_t is_true(step_live_t *live, fixture_person_handle_t h) {
  return tb_bool_eq(fixture_person_plan_val_bool(live->plan, h), tb_bool(1u));
}

static tb_cond_t high_and_true(step_live_t *live, fixture_person_handle_t h) {
  tb_cond_t both[2];
  both[0] = score_at_least_operand(live, h);
  both[1] = is_true(live, h);
  return type_bridge_plan_step_all(live->plan, both, 2u);
}

static tb_cond_t not_true(step_live_t *live, fixture_person_handle_t h) {
  return type_bridge_plan_step_not(live->plan, is_true(live, h));
}

static tb_cond_t score_at_least_floor(step_live_t *live, fixture_person_handle_t h) {
  return tb_integer_64_ge(fixture_person_plan_score(live->plan, h),
                          fixture_person_plan_score_zugte(live->plan, h));
}

/* `[{"key":...,"model":"person"}]` for a membership's members. */
static int json_members(step_json_t *json, const fixture_membership_plan_exact_view_t *membership) {
  size_t index;
  json_put(json, "[");
  for (index = 0u; index < membership->member_count; ++index) {
    const fixture_membership_plan_member_player_view_t *member = &membership->member[index];
    if (member->kind != fixture_person_model.ordinal || !member->value.person.has_identifier ||
        !printable(step_view_of(member->value.person.identifier))) {
      return 0;
    }
    json_put(json, "%s{\"key\":\"%s\",\"model\":\"person\"}", index ? "," : "",
             member->value.person.identifier);
  }
  json_put(json, "]");
  return 1;
}

/* The query membership, read by IID as `result`: every row with its
 * members. */
static int read_membership(step_live_t *live, uint32_t result, size_t *out_count) {
  fixture_membership_handle_t membership;
  const type_bridge_iid_t *one[1];
  tb_step_t step;
  one[0] = crud.membership.typed;
  REQUIRE(fixture_membership_all(live->plan, &membership) == TYPE_BRIDGE_STATUS_OK &&
          fixture_membership_where(live->plan, &membership,
                                   type_bridge_plan_step_iid_in(live->plan, membership.binding,
                                                                one, 1u)) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_membership_rows(live->plan, membership, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, result));
  return answered_rows(live, out_count);
}

/* Ada read by key, her reference the query membership's member. */
static int lane_model_values(step_live_t *live) {
  const fixture_person_plan_view_t *person = NULL;
  const fixture_membership_plan_view_t *membership = NULL;
  fixture_person_handle_t ada;
  step_json_t json = {{0}, 0u, true};
  step_json_t reference = {{0}, 0u, true};
  tb_step_t step;
  double written_double;
  size_t count = 0u;
  size_t index;
  REQUIRE(read_membership(live, TYPE_BRIDGE_PLAN_STEP_ONE, &count) && count == 1u);
  REQUIRE(fixture_membership_at(live->rows, 0u, 0u, &membership, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          membership->kind == fixture_membership_model.ordinal &&
          membership->value.membership.member_count == 1u);
  REQUIRE(json_members(&reference, &membership->value.membership) && reference.ok);
  /* `[{...}]` to `{...}`: the one member is the reference. */
  reference.text[reference.length - 1u] = '\0';

  REQUIRE(fixture_person_get(live->plan, query_ada.identifier, &ada) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_rows(live->plan, ada, &step) == TYPE_BRIDGE_STATUS_OK);
  live->label = "model_values_and_references.person";
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_person_at(live->rows, 0u, 0u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          person != NULL && printable(step_view_of(person->identifier)) &&
          (!person->has_nickname || printable(step_view_of(person->nickname))));
  json_put(&json, "{\"aliases\":[");
  for (index = 0u; index < person->aliases_count; ++index) {
    REQUIRE(printable(step_view_of(person->aliases[index])));
    json_put(&json, "%s\"%s\"", index ? "," : "", person->aliases[index]);
  }
  json_put(&json, "],\"key\":\"%s\",\"model\":\"person\",\"nickname\":\"%s\",\"reference\":%s,",
           person->identifier, person->has_nickname ? person->nickname : "",
           reference.text + 1);
  /* A scalar domain is listed when its field reads back as written. */
  memcpy(&written_double, &query_ada.double_bits, sizeof(written_double));
  {
    const char *const domains[9] = {"boolean", "date",   "datetime", "datetime_tz", "decimal",
                                    "double",  "duration", "long",   "string"};
    const bool kept[9] = {
        person->val_bool == (query_ada.boolean_value != 0u),
        same(person->val_date, query_ada.date),
        same(person->val_datetime, query_ada.datetime),
        same(person->val_datetime_tz, query_ada.datetime_tz),
        same(person->val_decimal, query_ada.decimal),
        memcmp(&person->val_double, &written_double, sizeof(written_double)) == 0,
        same(person->val_duration, query_ada.duration),
        person->val_constrained == query_ada.constrained,
        same(person->identifier, query_ada.identifier)};
    size_t listed = 0u;
    json_put(&json, "\"scalar_domains\":[");
    for (index = 0u; index < 9u; ++index) {
      if (kept[index]) json_put(&json, "%s\"%s\"", listed++ ? "," : "", domains[index]);
    }
    json_put(&json, "]}");
  }
  REQUIRE(emit_json(live, "model_values_and_references", &json));
  puts("C model values and references on steps: passed");
  return 1;
}

static int lane_owner_iid_set(step_live_t *live) {
  const type_bridge_iid_t *both[2];
  fixture_person_handle_t listed;
  step_keys_t owners, present, iids;
  step_json_t json = {{0}, 0u, true};
  tb_step_t step;
  both[0] = crud.ada.typed;
  both[1] = crud.dana.typed;
  live->label = "owner_iid_set.owner_keys";
  REQUIRE(people_where(live, owns_score, &owners));
  live->label = "owner_iid_set.optional_present_keys";
  REQUIRE(people_where(live, owns_nickname, &present));
  REQUIRE(fixture_person_all(live->plan, &listed) == TYPE_BRIDGE_STATUS_OK &&
          fixture_person_where(live->plan, &listed,
                               type_bridge_plan_step_iid_in(live->plan, listed.binding, both,
                                                            2u)) == TYPE_BRIDGE_STATUS_OK);
  live->label = "owner_iid_set.iid_set_keys";
  REQUIRE(by_identifier(live, listed, &step) &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, &iids));
  json_put(&json, "{\"iid_set_keys\":");
  json_keys(&json, &iids);
  json_put(&json, ",\"optional_field\":\"nickname\",\"optional_present_keys\":");
  json_keys(&json, &present);
  json_put(&json, ",\"owner_field\":\"score\",\"owner_keys\":");
  json_keys(&json, &owners);
  json_put(&json, "}");
  REQUIRE(emit_json(live, "owner_iid_set", &json));
  puts("C13 owner/IID-set predicates on steps: passed");
  return 1;
}

/* The query employee and manager, exactly employees (exact 1) or with
 * subtypes, in identifier order, as `[{"key":...,"model":...}]`. */
static int json_staff(step_live_t *live, uint8_t exact, step_json_t *json) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t direction = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  const fixture_employee_plan_view_t *staff = NULL;
  fixture_employee_handle_t h;
  tb_cond_t either[2];
  tb_step_t step;
  uint32_t key = 0u;
  size_t count = 0u;
  size_t row;
  REQUIRE((exact ? fixture_employee_exact(p, &h) : fixture_employee_all(p, &h)) ==
          TYPE_BRIDGE_STATUS_OK);
  either[0] = tb_string_eq(fixture_employee_plan_identifier(p, h),
                           tb_string(step_view_of("query-employee")));
  either[1] = tb_string_eq(fixture_employee_plan_identifier(p, h),
                           tb_string(step_view_of("query-manager")));
  REQUIRE(fixture_employee_where(p, &h, type_bridge_plan_step_any(p, either, 2u)) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_employee_rows(p, h, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_string_step_value(p, fixture_employee_plan_identifier(p, h), &key) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_sort(p, step, &key, &direction, 1u, &step) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) && answered_rows(live, &count));
  json_put(json, "[");
  for (row = 0u; row < count; ++row) {
    const char *identifier = NULL;
    const char *model = NULL;
    REQUIRE(fixture_employee_at(live->rows, row, 0u, &staff, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            staff != NULL);
    if (staff->kind == fixture_employee_model.ordinal) {
      identifier = staff->value.employee.identifier;
      model = "employee";
    } else if (staff->kind == fixture_manager_model.ordinal) {
      identifier = staff->value.manager.identifier;
      model = "manager";
    }
    REQUIRE(model != NULL && printable(step_view_of(identifier)));
    json_put(json, "%s{\"key\":\"%s\",\"model\":\"%s\"}", row ? "," : "", identifier, model);
  }
  json_put(json, "]");
  return 1;
}

static int lane_exact_subtypes(step_live_t *live) {
  step_json_t json = {{0}, 0u, true};
  json_put(&json, "{\"declared_model\":\"employee\",\"exact\":");
  live->label = "exact_subtypes.exact";
  REQUIRE(json_staff(live, 1u, &json));
  json_put(&json, ",\"subtypes\":");
  live->label = "exact_subtypes.subtypes";
  REQUIRE(json_staff(live, 0u, &json));
  json_put(&json, "}");
  REQUIRE(emit_json(live, "exact_subtypes", &json));
  puts("C14 exact/subtype closed union on steps: passed");
  return 1;
}

/* The caller's model and scalar types are checked by the C compiler.
 * These two invalid predicates still type-check, but cannot produce plans. */
static int filter_refusal(type_bridge_plan_builder_t *other, int cross_plan) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_execution_diagnostic_view_v1_t item;
  type_bridge_canonical_bytes_t *text = NULL;
  fixture_person_handle_t person;
  tb_step_t step;
  tb_cond_t predicate;
  int ok = 0;
  const char *expected = cross_plan ? "c_plan_builder_id_unknown" : "query_plan_duration_range";
  if (fixture_plan_open(NULL, &p, &diagnostics) != TYPE_BRIDGE_STATUS_OK ||
      fixture_person_all(p, &person) != TYPE_BRIDGE_STATUS_OK) goto done;
  if (cross_plan) {
    fixture_person_handle_t stranger;
    if (fixture_person_all(other, &stranger) != TYPE_BRIDGE_STATUS_OK) goto done;
    predicate = tb_integer_64_eq(fixture_person_plan_foo_zubar(other, stranger), tb_integer_64(138));
  } else {
    predicate = tb_duration_lt(fixture_person_plan_val_duration(p, person),
                               tb_duration(step_view_of("P2D")));
  }
  ok = fixture_person_where(p, &person, predicate) == TYPE_BRIDGE_STATUS_OK &&
       fixture_person_rows(p, person, &step) == TYPE_BRIDGE_STATUS_OK &&
       type_bridge_plan_step_explain(p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &text,
                                     &diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
       text == NULL &&
       type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &item) == TYPE_BRIDGE_STATUS_OK &&
       item.code.length == strlen(expected) && memcmp(item.code.data, expected, item.code.length) == 0;
done:
  if (!ok) step_report(diagnostics);
  type_bridge_canonical_bytes_close(&text);
  type_bridge_execution_diagnostics_close(&diagnostics);
  type_bridge_plan_builder_free(&p);
  return ok;
}

/* Count a conjunction and check a second filter in one read. */
static int staged_filters(step_live_t *live, tb_step_t count_step, tb_step_t exists_step,
                          int64_t *count, bool *exists) {
  type_bridge_staged_transaction_t *tx = NULL;
  type_bridge_staged_step_t *staged[2] = {NULL, NULL};
  type_bridge_rows_result_t *results[2] = {NULL, NULL};
  type_bridge_execution_diagnostics_t **diagnostics = &live->diagnostics;
  type_bridge_execution_diagnostics_close(diagnostics);
  if (!live->proxy) plan_mark("single_type_filter.staged");
  type_bridge_status_t opened =
      live->proxy ? type_bridge_proxy_connection_transaction(
                        live->proxy, TYPE_BRIDGE_TRANSACTION_READ, &tx, diagnostics)
                  : type_bridge_database_transaction(
                        live->database, TYPE_BRIDGE_TRANSACTION_READ, &tx, diagnostics);
  int ok = opened == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_staged_transaction_stage_step(tx, live->plan, &count_step, 1u,
               TYPE_BRIDGE_PLAN_STEP_COUNT, &staged[0], diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_staged_transaction_stage_step(tx, live->plan, &exists_step, 1u,
               TYPE_BRIDGE_PLAN_STEP_EXISTS, &staged[1], diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_staged_transaction_commit(tx, diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_staged_step_rows(staged[0], &results[0], diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_staged_step_rows(staged[1], &results[1], diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_rows_result_integer_64(results[0], 0u, 0u, count, diagnostics) ==
               TYPE_BRIDGE_STATUS_OK &&
           type_bridge_rows_result_bool(results[1], 0u, 0u, exists, diagnostics) ==
               TYPE_BRIDGE_STATUS_OK;
  if (!live->proxy) plan_mark("");
  for (size_t i = 0; i < 2u; ++i) {
    type_bridge_rows_result_free(&results[i]);
    type_bridge_staged_step_free(&staged[i]);
  }
  type_bridge_staged_transaction_close(&tx);
  return ok;
}

static int lane_single_type_filter(step_live_t *live) {
  /* Sorted by name: the fact is canonical JSON with sorted keys. */
  static const struct {
    const char *name;
    const char *label;
    tb_cond_t (*compare)(tb_integer_64_t, tb_integer_64_t);
  } comparisons[] = {
      {"ge", "single_type_filter.ge", tb_integer_64_ge},
      {"gt", "single_type_filter.gt", tb_integer_64_gt},
      {"le", "single_type_filter.le", tb_integer_64_le},
      {"lt", "single_type_filter.lt", tb_integer_64_lt},
      {"ne", "single_type_filter.ne", tb_integer_64_ne},
  };
  step_json_t json = {{0}, 0u, true};
  fixture_person_handle_t person, filtered, conflict;
  tb_cond_t terms[2];
  tb_step_t step, other;
  step_keys_t keys, first;
  int64_t count = -1;
  bool exists = true;
  type_bridge_plan_builder_t *p = live->plan;
  REQUIRE(filter_refusal(p, 0) && filter_refusal(p, 1));
  REQUIRE(people(live, &filtered) && people(live, &conflict));
  terms[0] = tb_integer_64_eq(fixture_person_plan_foo_zubar(p, filtered), tb_integer_64(138));
  terms[1] = tb_integer_64_eq(fixture_person_plan_score_zugte(p, filtered), tb_integer_64(40));
  REQUIRE(fixture_person_where(p, &filtered, type_bridge_plan_step_all(p, terms, 2u)) ==
          TYPE_BRIDGE_STATUS_OK);
  terms[0] = tb_integer_64_eq(fixture_person_plan_foo_zubar(p, conflict), tb_integer_64(145));
  terms[1] = tb_integer_64_eq(fixture_person_plan_score_zugte(p, conflict), tb_integer_64(45));
  REQUIRE(fixture_person_where(p, &conflict, type_bridge_plan_step_all(p, terms, 2u)) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_rows(p, filtered, &step) == TYPE_BRIDGE_STATUS_OK &&
          fixture_person_rows(p, conflict, &other) == TYPE_BRIDGE_STATUS_OK &&
          staged_filters(live, step, other, &count, &exists));
  live->label = "single_type_filter.first";
  REQUIRE(by_identifier(live, filtered, &step) &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_FIRST, &first) && first.count == 1u);
  REQUIRE(people(live, &person));
  REQUIRE(fixture_person_where(
              p, &person,
              tb_integer_64_eq(fixture_person_plan_foo_zubar(p, person), tb_integer_64(138))) ==
          TYPE_BRIDGE_STATUS_OK);
  live->label = "single_type_filter.eq";
  REQUIRE(by_identifier(live, person, &step) &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, &keys));
  json_put(&json, "{\"count\":%" PRId64 ",\"eq\":", count);
  json_keys(&json, &keys);
  json_put(&json, ",\"exists_conflict\":%s,\"first\":\"%s\"", exists ? "true" : "false",
           first.key[0]);
  for (size_t i = 0u; i < sizeof(comparisons) / sizeof(comparisons[0]); ++i) {
    REQUIRE(people(live, &person));
    tb_integer_64_t field = fixture_person_plan_foo_zubar(p, person);
    REQUIRE(fixture_person_where(p, &person, comparisons[i].compare(field, tb_integer_64(138))) ==
            TYPE_BRIDGE_STATUS_OK);
    live->label = comparisons[i].label;
    REQUIRE(by_identifier(live, person, &step) &&
            read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, &keys));
    json_put(&json, ",\"%s\":", comparisons[i].name);
    json_keys(&json, &keys);
  }
  json_put(&json, "}");
  REQUIRE(emit_json(live, "single_type_filter", &json));
  puts("C11 single-type filters on steps: passed");
  return 1;
}

static int lane_scalar_boolean(step_live_t *live) {
  step_keys_t both, either, negated, compared;
  step_json_t json = {{0}, 0u, true};
  live->label = "scalar_boolean.and";
  REQUIRE(people_where(live, high_and_true, &both));
  live->label = "scalar_boolean.or";
  REQUIRE(people_where(live, NULL, &either));
  live->label = "scalar_boolean.not";
  REQUIRE(people_where(live, not_true, &negated));
  live->label = "scalar_boolean.field_comparison";
  REQUIRE(people_where(live, score_at_least_floor, &compared));
  json_put(&json, "{\"and_keys\":");
  json_keys(&json, &both);
  json_put(&json, ",\"field_comparison_keys\":");
  json_keys(&json, &compared);
  json_put(&json, ",\"not_keys\":");
  json_keys(&json, &negated);
  json_put(&json, ",\"or_keys\":");
  json_keys(&json, &either);
  json_put(&json, "}");
  REQUIRE(emit_json(live, "scalar_boolean", &json));
  puts("C15 boolean and field-comparison predicates on steps: passed");
  return 1;
}

/* The membership's players and the network link's, read by IID and key;
 * the membership rows are also the hydrated result. */
static int lane_roles(step_live_t *live) {
  const fixture_membership_plan_view_t *membership = NULL;
  const fixture_network_link_plan_view_t *link = NULL;
  fixture_network_link_handle_t h;
  step_json_t hydrated = {{0}, 0u, true};
  step_json_t roles = {{0}, 0u, true};
  step_keys_t participants;
  tb_step_t step;
  size_t count = 0u;
  size_t row;
  REQUIRE(read_membership(live, TYPE_BRIDGE_PLAN_STEP_ROWS, &count));
  json_put(&hydrated, "{\"rows\":[");
  for (row = 0u; row < count; ++row) {
    REQUIRE(fixture_membership_at(live->rows, row, 0u, &membership, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            membership->kind == fixture_membership_model.ordinal);
    json_put(&hydrated, "%s{\"model\":\"membership\",\"roles\":{\"member\":", row ? "," : "");
    REQUIRE(json_members(&hydrated, &membership->value.membership));
    json_put(&hydrated, "}}");
  }
  json_put(&hydrated, "]}");
  REQUIRE(count == 1u);
  live->label = "roles.membership";
  REQUIRE(read_membership(live, TYPE_BRIDGE_PLAN_STEP_ONE, &count) && count == 1u);
  REQUIRE(fixture_membership_at(live->rows, 0u, 0u, &membership, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          membership->kind == fixture_membership_model.ordinal);
  json_put(&roles, "{\"membership\":{\"players\":");
  REQUIRE(json_members(&roles, &membership->value.membership));
  json_put(&roles, ",\"relation\":\"membership\",\"role\":\"member\"},");

  REQUIRE(fixture_network_link_get(live->plan, "query-link", &h) == TYPE_BRIDGE_STATUS_OK &&
          fixture_network_link_rows(live->plan, h, &step) == TYPE_BRIDGE_STATUS_OK);
  live->label = "roles.network";
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_network_link_at(live->rows, 0u, 0u, &link, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          link != NULL && link->origin_count == 1u && link->destination_count == 1u &&
          link->participant_count <= 4u && link->origin[0].has_identifier &&
          printable(step_view_of(link->origin[0].identifier)) &&
          link->destination[0].has_identifier &&
          printable(step_view_of(link->destination[0].identifier)));
  memset(&participants, 0, sizeof(participants));
  for (row = 0u; row < link->participant_count; ++row) {
    REQUIRE(link->participant[row].has_identifier &&
            copy_text(link->participant[row].identifier, participants.key[row], STEP_KEY_TEXT));
  }
  participants.count = link->participant_count;
  sort_keys(&participants);
  json_put(&roles, "\"network_link\":{\"destination\":\"%s\",\"origin\":\"%s\",\"participants\":",
           link->destination[0].identifier, link->origin[0].identifier);
  json_keys(&roles, &participants);
  json_put(&roles, ",\"relation\":\"network-link\"}}");
  REQUIRE(emit_json(live, "roles", &roles) && emit_json(live, "hydrated_result", &hydrated));
  puts("C16 role players and hydrated relation rows on steps: passed");
  return 1;
}

/* Who Ada reaches in one origin-to-destination hop of a network link, and
 * every pair of the two people, sorted. */
static int lane_topology(step_live_t *live) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t ordinal = fixture_network_link_model.ordinal;
  const uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL};
  const uint32_t directions[2] = {TYPE_BRIDGE_PLAN_STEP_ASCENDING, TYPE_BRIDGE_PLAN_STEP_ASCENDING};
  fixture_person_handle_t source, target, left, right;
  step_keys_t from, to;
  step_json_t json = {{0}, 0u, true};
  uint32_t link = 0u;
  uint32_t columns[2];
  uint32_t keys[2];
  tb_step_t step;
  size_t row;
  REQUIRE(type_of(live, &fixture_network_link_model, &link));
  REQUIRE(fixture_person_get(p, query_ada.identifier, &source) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_all(p, &target) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_where(p, &target,
                               tb_string_eq(fixture_person_plan_identifier(p, target),
                                            tb_string(step_view_of(query_dana.identifier)))) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_where(
              p, &target,
              type_bridge_plan_step_reachable(
                  p, source.binding, target.binding, link,
                  type_bridge_plan_builder_model_role(p, ordinal, 1u), /* origin */
                  type_bridge_plan_builder_model_role(p, ordinal, 0u), /* destination */
                  1u, 1u)) == TYPE_BRIDGE_STATUS_OK);
  columns[0] = source.binding;
  columns[1] = target.binding;
  REQUIRE(type_bridge_plan_step_select(p, kinds, columns, 2u, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS));
  REQUIRE(person_keys(live, 0u, &from) && person_keys(live, 1u, &to));
  json_put(&json, "{\"cross_join_pairs\":[");

  REQUIRE(people(live, &left) && people(live, &right));
  REQUIRE(type_bridge_plan_step_cross(p, left.binding, right.binding, &step) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_string_step_value(p, fixture_person_plan_identifier(p, left),
                                             &keys[0]) == TYPE_BRIDGE_STATUS_OK &&
          type_bridge_plan_string_step_value(p, fixture_person_plan_identifier(p, right),
                                             &keys[1]) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_sort(p, step, keys, directions, 2u, &step) ==
          TYPE_BRIDGE_STATUS_OK);
  {
    step_keys_t lefts, rights;
    live->label = "topology.cross_join";
    REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS));
    REQUIRE(person_keys(live, 0u, &lefts) && person_keys(live, 1u, &rights));
    for (row = 0u; row < lefts.count; ++row) {
      json_put(&json, "%s[\"%s\",\"%s\"]", row ? "," : "", lefts.key[row], rights.key[row]);
    }
  }
  json_put(&json, "],\"reachable\":[");
  for (row = 0u; row < from.count; ++row) {
    json_put(&json, "%s{\"from\":\"%s\",\"max_hops\":1,\"to\":\"%s\"}", row ? "," : "",
             from.key[row], to.key[row]);
  }
  json_put(&json, "]}");
  REQUIRE(emit_json(live, "topology", &json));
  puts("C17 bounded reachability and sorted cross join on steps: passed");
  return 1;
}

/* The network link's origin with its participants collected: the role
 * condition is stated on the collected participant. */
static int lane_selection_shapes(step_live_t *live) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL,
                             TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
  const type_bridge_iid_t *one[1];
  fixture_network_link_handle_t link;
  fixture_person_handle_t origin, participant;
  fixture_network_link_plan_origin_match_t origin_match;
  step_json_t json = {{0}, 0u, true};
  step_keys_t origins, members;
  char iids[4][STEP_IID_TEXT];
  bool distinct = true;
  uint32_t columns[2];
  tb_step_t steps[2];
  size_t index;
  size_t other;
  one[0] = crud.network_link.typed;
  REQUIRE(fixture_network_link_all(p, &link) == TYPE_BRIDGE_STATUS_OK &&
          fixture_network_link_where(
              p, &link, type_bridge_plan_step_iid_in(p, link.binding, one, 1u)) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_all(p, &origin) == TYPE_BRIDGE_STATUS_OK &&
          fixture_person_all(p, &participant) == TYPE_BRIDGE_STATUS_OK);
  memset(&origin_match, 0, sizeof(origin_match));
  origin_match.person = origin;
  REQUIRE(fixture_network_link_where(p, &link,
                                     fixture_network_link_links_origin(p, link, origin_match)) ==
          TYPE_BRIDGE_STATUS_OK);
  /* The raw links condition: under Models, participant is an ordered role
   * with no generated links helper. */
  REQUIRE(fixture_person_where(
              p, &participant,
              type_bridge_plan_step_links(
                  p, link.binding,
                  type_bridge_plan_builder_model_role(p, fixture_network_link_model.ordinal,
                                                      2u), /* participant */
                  participant.binding)) == TYPE_BRIDGE_STATUS_OK);
  columns[0] = origin.binding;
  columns[1] = participant.binding;
  REQUIRE(fixture_network_link_rows(p, link, &steps[0]) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_select(p, kinds, columns, 2u, &steps[1]) ==
          TYPE_BRIDGE_STATUS_OK);
  live->label = "selection_shapes.positional";
  REQUIRE(fire_steps(live, false, steps, 2u, TYPE_BRIDGE_PLAN_STEP_ROWS));
  /* Under Models the setup writes no participants (STEP_UNORDERED_LISTS). */
  REQUIRE(person_keys(live, 0u, &origins) && origins.count <= 1u);
  memset(&members, 0, sizeof(members));
  REQUIRE(origins.count == 0u ||
          (type_bridge_rows_result_collect_count(live->rows, 0u, 1u, &members.count,
                                                 &live->diagnostics) == TYPE_BRIDGE_STATUS_OK &&
           members.count <= 4u));
  for (index = 0u; index < members.count; ++index) {
    const fixture_person_plan_view_t *member = NULL;
    REQUIRE(fixture_person_collect_at(live->rows, 0u, 1u, index, &member, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            member != NULL && copy_text(member->identifier, members.key[index], STEP_KEY_TEXT) &&
            copy_text(member->iid, iids[index], STEP_IID_TEXT));
    for (other = 0u; other < index; ++other) {
      distinct = distinct && strcmp(iids[other], iids[index]) != 0;
    }
  }
  sort_keys(&members);
  json_put(&json, "{\"collected_distinct\":%s,\"positional\":[\"%s\",",
           distinct ? "true" : "false", origins.key[0]);
  json_keys(&json, &members);
  json_put(&json, "]}");
  REQUIRE(emit_json(live, "selection_shapes", &json));
  puts("C18 positional one+collect shape on steps: passed");
  return 1;
}

/* The staged requests the proxy server's trace holds (TypeDB's own
 * request count is not visible to a client); -1 on the direct connection
 * or without a trace. */
static long traced_requests(const step_live_t *live) {
  const char *path = getenv("TYPE_BRIDGE_C_REMOTE_TRACE");
  char line[512];
  long count = 0;
  FILE *file;
  if (live->proxy == NULL || path == NULL || path[0] == '\0') return -1;
  file = fopen(path, "r");
  if (file == NULL) return -1;
  while (fgets(line, sizeof(line), file) != NULL) {
    if (strstr(line, "\"event\":\"request\"") != NULL) ++count;
  }
  return fclose(file) == 0 ? count : -1;
}

static int lane_terminals(step_live_t *live) {
  const uint64_t offset = 0u;
  const uint64_t limit = 1u;
  fixture_person_handle_t h;
  step_keys_t one, first, rows, page;
  step_json_t json = {{0}, 0u, true};
  tb_step_t step;
  int64_t count = -1;
  bool exists = false;
  long requests;
  REQUIRE(fixture_person_all(live->plan, &h) == TYPE_BRIDGE_STATUS_OK &&
          fixture_person_where(live->plan, &h,
                               tb_string_eq(fixture_person_plan_identifier(live->plan, h),
                                            tb_string(step_view_of(query_dana.identifier)))) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_person_rows(live->plan, h, &step) == TYPE_BRIDGE_STATUS_OK);
  requests = traced_requests(live);
  live->label = "terminals.one";
  REQUIRE(read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ONE, &one) && one.count == 1u);
  if (requests >= 0) {
    /* one() through the proxy is one request. */
    const long exchanges = traced_requests(live) - requests;
    char fact[64];
    REQUIRE(exchanges == 1 &&
            snprintf(fact, sizeof(fact), "{\"exchange_count\":%ld,\"terminal\":\"one\"}",
                     exchanges) < (int)sizeof(fact) &&
            emit_fact(live->proof, "remote_one_exchange", fact));
  }
  live->label = "terminals.first";
  REQUIRE(people(live, &h) && by_identifier(live, h, &step) &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_FIRST, &first) && first.count == 1u);
  live->label = "terminals.rows";
  REQUIRE(people(live, &h) && by_identifier(live, h, &step) &&
          type_bridge_plan_step_limit(live->plan, step, 2u, &step) == TYPE_BRIDGE_STATUS_OK &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows));
  live->label = "terminals.page";
  REQUIRE(people(live, &h) && by_identifier(live, h, &step) &&
          type_bridge_plan_step_offset(live->plan, step, offset, &step) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_plan_step_limit(live->plan, step, limit, &step) == TYPE_BRIDGE_STATUS_OK &&
          read_keys(live, step, TYPE_BRIDGE_PLAN_STEP_ROWS, &page));
  REQUIRE(people(live, &h) && fixture_person_rows(live->plan, h, &step) == TYPE_BRIDGE_STATUS_OK);
  live->label = "terminals.count";
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_COUNT) && answered_integer(live, &count));
  live->label = "terminals.exists";
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_EXISTS) &&
          type_bridge_rows_result_bool(live->rows, 0u, 0u, &exists, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  json_put(&json, "{\"count\":%" PRId64 ",\"exists\":%s,\"first\":\"%s\",\"one\":\"%s\","
                  "\"page\":{\"items\":",
           count, exists ? "true" : "false", first.key[0], one.key[0]);
  json_keys(&json, &page);
  json_put(&json, ",\"limit\":%" PRIu64 ",\"offset\":%" PRIu64 "},\"rows\":", limit, offset);
  json_keys(&json, &rows);
  json_put(&json, "}");
  REQUIRE(emit_json(live, "terminals", &json));
  puts("C19 one/first/rows/page/count/exists on steps: passed");
  return 1;
}

/* Count rows grouped by `group_count` integer fields of the people, as
 * `[{"count":n,"key":k}]` (one field) or `"key":[a,b]` (two), by key. */
static int json_field_groups(step_live_t *live, size_t group_count, step_json_t *json) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t reducer = TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT;
  const uint32_t no_value = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
  fixture_person_handle_t h;
  uint32_t groups[2];
  int64_t found[4][3];
  tb_step_t step;
  size_t count = 0u;
  size_t row;
  size_t column;
  REQUIRE(people(live, &h) && fixture_person_rows(p, h, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_integer_64_step_value(p, fixture_person_plan_score(p, h),
                                                 &groups[0]) == TYPE_BRIDGE_STATUS_OK &&
          type_bridge_plan_integer_64_step_value(p, fixture_person_plan_score_zugte(p, h),
                                                 &groups[1]) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_reduce(p, step, groups, group_count, &reducer, &no_value, 1u,
                                       &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) && answered_rows(live, &count) &&
          count <= 4u);
  /* A row holds the groups, then the count. */
  for (row = 0u; row < count; ++row) {
    for (column = 0u; column <= group_count; ++column) {
      REQUIRE(type_bridge_rows_result_integer_64(live->rows, row, column, &found[row][column],
                                                 &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
    }
  }
  for (row = 1u; row < count; ++row) {
    size_t at = row;
    int64_t held[3];
    memcpy(held, found[row], sizeof(held));
    while (at > 0u && found[at - 1u][0] > held[0]) {
      memcpy(found[at], found[at - 1u], sizeof(held));
      --at;
    }
    memcpy(found[at], held, sizeof(held));
  }
  json_put(json, "[");
  for (row = 0u; row < count; ++row) {
    if (group_count == 1u) {
      json_put(json, "%s{\"count\":%" PRId64 ",\"key\":%" PRId64 "}", row ? "," : "",
               found[row][1], found[row][0]);
    } else {
      json_put(json, "%s{\"count\":%" PRId64 ",\"key\":[%" PRId64 ",%" PRId64 "]}",
               row ? "," : "", found[row][2], found[row][0], found[row][1]);
    }
  }
  json_put(json, "]");
  return 1;
}

/* Count the people grouped by the person itself (TypeQL's `groupby $p`),
 * as `[{"count":n,"key":k,"model":"person"}]` by key: a row's group cell
 * is the person's model. */
static int json_binding_groups(step_live_t *live, step_json_t *json) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t reducer = TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT;
  const uint32_t no_value = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
  fixture_person_handle_t h;
  step_keys_t keys;
  int64_t counts[4];
  uint32_t group = 0u;
  tb_step_t step;
  size_t row;
  REQUIRE(people(live, &h) && fixture_person_rows(p, h, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_thing_value(p, h.binding, &group) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_reduce(p, step, &group, 1u, &reducer, &no_value, 1u, &step) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) && person_keys(live, 0u, &keys));
  for (row = 0u; row < keys.count; ++row) {
    REQUIRE(type_bridge_rows_result_integer_64(live->rows, row, 1u, &counts[row],
                                               &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
  }
  for (row = 1u; row < keys.count; ++row) {
    size_t at = row;
    char held[STEP_KEY_TEXT];
    int64_t count = counts[row];
    memcpy(held, keys.key[row], sizeof(held));
    while (at > 0u && strcmp(keys.key[at - 1u], held) > 0) {
      memcpy(keys.key[at], keys.key[at - 1u], sizeof(held));
      counts[at] = counts[at - 1u];
      --at;
    }
    memcpy(keys.key[at], held, sizeof(held));
    counts[at] = count;
  }
  json_put(json, "[");
  for (row = 0u; row < keys.count; ++row) {
    json_put(json, "%s{\"count\":%" PRId64 ",\"key\":\"%s\",\"model\":\"person\"}",
             row ? "," : "", counts[row], keys.key[row]);
  }
  json_put(json, "]");
  return 1;
}

/* Every reducer over the people's scores, then counts grouped by the
 * person, by score, and by score and floor. */
static int lane_grouped_reducer(step_live_t *live) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t reducers[7] = {
      TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT, TYPE_BRIDGE_PLAN_STEP_REDUCE_SUM,
      TYPE_BRIDGE_PLAN_STEP_REDUCE_MIN,   TYPE_BRIDGE_PLAN_STEP_REDUCE_MAX,
      TYPE_BRIDGE_PLAN_STEP_REDUCE_MEAN,  TYPE_BRIDGE_PLAN_STEP_REDUCE_MEDIAN,
      TYPE_BRIDGE_PLAN_STEP_REDUCE_STD};
  fixture_person_handle_t h;
  step_json_t json = {{0}, 0u, true};
  uint32_t values[7];
  int64_t integers[4];
  double doubles[3];
  uint64_t bits[3];
  tb_step_t step;
  size_t index;
  REQUIRE(people(live, &h) && fixture_person_rows(p, h, &step) == TYPE_BRIDGE_STATUS_OK);
  values[0] = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
  REQUIRE(type_bridge_plan_integer_64_step_value(p, fixture_person_plan_score(p, h),
                                                 &values[1]) == TYPE_BRIDGE_STATUS_OK);
  for (index = 2u; index < 7u; ++index) values[index] = values[1];
  REQUIRE(type_bridge_plan_step_reduce(p, step, NULL, 0u, reducers, values, 7u, &step) ==
          TYPE_BRIDGE_STATUS_OK);
  live->label = "grouped_reducer.global";
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS));
  for (index = 0u; index < 4u; ++index) {
    REQUIRE(type_bridge_rows_result_integer_64(live->rows, 0u, index, &integers[index],
                                               &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
  }
  for (index = 0u; index < 3u; ++index) {
    REQUIRE(type_bridge_rows_result_double_64(live->rows, 0u, 4u + index, &doubles[index],
                                              &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
    memcpy(&bits[index], &doubles[index], sizeof(bits[index]));
  }
  json_put(&json, "{\"groups\":{\"binding\":");
  live->label = "grouped_reducer.binding";
  REQUIRE(json_binding_groups(live, &json));
  json_put(&json, ",\"field\":");
  live->label = "grouped_reducer.field";
  REQUIRE(json_field_groups(live, 1u, &json));
  json_put(&json, ",\"field_tuple\":");
  live->label = "grouped_reducer.field_tuple";
  REQUIRE(json_field_groups(live, 2u, &json));
  json_put(&json,
           "},\"reducers\":{\"count\":%" PRId64 ",\"max\":%" PRId64 ",\"mean_bits\":\"%016" PRIx64
           "\",\"median_bits\":\"%016" PRIx64 "\",\"min\":%" PRId64 ",\"std_bits\":\"%016" PRIx64
           "\",\"sum\":%" PRId64 "}}",
           integers[0], integers[3], bits[0], bits[1], integers[2], bits[2], integers[1]);
  REQUIRE(emit_json(live, "grouped_reducer", &json));
  puts("C20 reducers and binding and field groups on steps: passed");
  return 1;
}

/* G02: the people whose score qualifying_score admits from the minimum,
 * then from its own result (a nested call), each read in identifier order
 * as their scores. */
static int lane_schema_function(step_live_t *live) {
  type_bridge_plan_builder_t *p = live->plan;
  const int64_t minimum = 30;
  const fixture_person_plan_view_t *person = NULL;
  step_json_t json = {{0}, 0u, true};
  int64_t scores[2][2];
  size_t nested;
  size_t count = 0u;
  size_t row;
  for (nested = 0u; nested < 2u; ++nested) {
    fixture_person_handle_t h;
    tb_integer_64_t qualifying;
    tb_step_t step;
    REQUIRE(people(live, &h));
    qualifying = fixture_qualifying_score_plan(p, h, tb_integer_64(minimum));
    if (nested == 1u) qualifying = fixture_qualifying_score_plan(p, h, qualifying);
    REQUIRE(fixture_person_where(p, &h, tb_integer_64_ge(qualifying,
                                                         fixture_person_plan_score(p, h))) ==
            TYPE_BRIDGE_STATUS_OK);
    REQUIRE(by_identifier(live, h, &step));
    live->label = nested ? "schema_function.nested" : "schema_function.simple";
    REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) && answered_rows(live, &count) &&
            count == 2u);
    for (row = 0u; row < 2u; ++row) {
      REQUIRE(fixture_person_at(live->rows, row, 0u, &person, &live->diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              person != NULL);
      scores[nested][row] = person->score;
    }
  }
  json_put(&json,
           "{\"minimum\":%" PRId64 ",\"nested_values\":[%" PRId64 ",%" PRId64
           "],\"values\":[%" PRId64 ",%" PRId64 "]}",
           minimum, scores[1][0], scores[1][1], scores[0][0], scores[0][1]);
  return emit_json(live, "schema_function", &json);
}

static int lane_scalar_domain(step_live_t *live) {
  step_keys_t keys;
  step_json_t json = {{0}, 0u, true};
  live->label = "scalar_domain.rows";
  REQUIRE(people_where(live, score_at_least_operand, &keys));
  json_put(&json, "{\"domain\":\"long\",\"keys\":");
  json_keys(&json, &keys);
  json_put(&json, ",\"operand\":%d,\"operator\":\"gte\"}", SCORE_OPERAND);
  REQUIRE(emit_json(live, "scalar_domain", &json));
  puts("C28 scalar-domain comparison on steps: passed");
  return 1;
}

/* A handle over the lane's connection that is stopped by `cancellation`
 * (when not NULL) or narrowed to `limits`; exactly one member is set. */
typedef struct step_handle {
  type_bridge_database_t *database;
  type_bridge_proxy_connection_t *proxy;
} step_handle_t;

static type_bridge_status_t derive(step_live_t *live,
                                   const type_bridge_query_execution_limits_v1_t *limits,
                                   const type_bridge_cancellation_t *cancellation,
                                   step_handle_t *out) {
  memset(out, 0, sizeof(*out));
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  if (live->proxy != NULL) {
    return cancellation != NULL
               ? type_bridge_proxy_connection_with_cancellation(live->proxy, cancellation,
                                                                &out->proxy, &live->diagnostics)
               : type_bridge_proxy_connection_with_limits(live->proxy, limits, &out->proxy,
                                                          &live->diagnostics);
  }
  return cancellation != NULL
             ? type_bridge_database_with_cancellation(live->database, cancellation,
                                                      &out->database, &live->diagnostics)
             : type_bridge_database_with_limits(live->database, limits, &out->database,
                                                &live->diagnostics);
}

/* Close `handle`, keeping the last answer's diagnostics. */
static int release(step_handle_t *handle) {
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  if (handle->database != NULL) {
    status = type_bridge_database_close(&handle->database, &diagnostics);
    step_report(diagnostics);
    type_bridge_execution_diagnostics_close(&diagnostics);
  }
  if (handle->proxy != NULL) status = type_bridge_proxy_connection_close(&handle->proxy);
  return status == TYPE_BRIDGE_STATUS_OK;
}

/* Fire `step` as a read on `handle`: the status, with live->rows and
 * live->diagnostics holding the answer or the refusal. */
static type_bridge_status_t attempt(step_live_t *live, const step_handle_t *handle,
                                    tb_step_t step) {
  type_bridge_rows_result_free(&live->rows);
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  return handle->proxy != NULL
             ? type_bridge_proxy_connection_read(handle->proxy, live->plan, &step, 1u,
                                                 TYPE_BRIDGE_PLAN_STEP_ROWS, &live->rows,
                                                 &live->diagnostics)
             : type_bridge_database_read(handle->database, live->plan, &step, 1u,
                                         TYPE_BRIDGE_PLAN_STEP_ROWS, &live->rows,
                                         &live->diagnostics);
}

/* Whether the last attempt was refused in `category`, without rows. */
static bool refused_as(step_live_t *live, type_bridge_status_t status,
                       type_bridge_execution_diagnostic_category_t category) {
  type_bridge_execution_diagnostic_view_v1_t item;
  return status != TYPE_BRIDGE_STATUS_OK && live->rows == NULL &&
         type_bridge_execution_diagnostics_get_v1(live->diagnostics, 0u, &item) ==
             TYPE_BRIDGE_STATUS_OK &&
         item.category == category;
}

/* Fire `step` on the lane's connection narrowed to `limits`. */
static type_bridge_status_t attempt_under(step_live_t *live,
                                          const type_bridge_query_execution_limits_v1_t *limits,
                                          tb_step_t step) {
  step_handle_t limited;
  type_bridge_status_t status;
  if (derive(live, limits, NULL, &limited) != TYPE_BRIDGE_STATUS_OK) {
    step_report(live->diagnostics);
    return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
  }
  status = attempt(live, &limited, step);
  if (!release(&limited)) status = TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
  return status;
}

/* G05/G06: a requested cancellation stops a step read before it is sent;
 * a zero ceiling of each dimension refuses a read that needs it, an
 * unbounded timeout answers; a raised dimension answers; a statement
 * count past its maximum is refused. Through the proxy, the cancelled read
 * sends no request. */
static int lane_resource_limits(step_live_t *live) {
  type_bridge_query_execution_limits_v1_t policy = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  type_bridge_query_execution_limits_v1_t limits;
  type_bridge_execution_diagnostic_view_v1_t item;
  type_bridge_cancellation_t *cancellation = NULL;
  step_handle_t derived;
  fixture_membership_handle_t membership;
  fixture_person_handle_t h;
  step_json_t json = {{0}, 0u, true};
  const type_bridge_iid_t *one[1];
  char code[STEP_KEY_TEXT] = {0};
  bool zero_tightening_all = true;
  bool plus_one_kept_all = true;
  bool past_maximum_refused;
  bool no_partial_result = false;
  bool cancelled;
  long requests = traced_requests(live);
  tb_step_t people_rows;
  tb_step_t member_rows;
  type_bridge_status_t status;
  size_t count = 0u;
  size_t index;
  /* Replay the journey's 30 s timeout and three-statement ceiling. The
   * initializer now uses 60 s and leaves the statement ceiling unset. */
  policy.timeout_milliseconds = 30000;
  policy.statements = TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS;
  one[0] = crud.membership.typed;
  REQUIRE(people(live, &h) && by_identifier(live, h, &people_rows));
  REQUIRE(fixture_membership_all(live->plan, &membership) == TYPE_BRIDGE_STATUS_OK &&
          fixture_membership_where(live->plan, &membership,
                                   type_bridge_plan_step_iid_in(live->plan, membership.binding,
                                                                one, 1u)) ==
              TYPE_BRIDGE_STATUS_OK &&
          fixture_membership_rows(live->plan, membership, &member_rows) ==
              TYPE_BRIDGE_STATUS_OK);

  REQUIRE(type_bridge_cancellation_open(&cancellation) == TYPE_BRIDGE_STATUS_OK &&
          type_bridge_cancellation_request(cancellation) == TYPE_BRIDGE_STATUS_OK &&
          derive(live, NULL, cancellation, &derived) == TYPE_BRIDGE_STATUS_OK);
  status = attempt(live, &derived, people_rows);
  cancelled = status == TYPE_BRIDGE_STATUS_CANCELLED &&
              refused_as(live, status, TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_CANCELLED) &&
              type_bridge_execution_diagnostics_get_v1(live->diagnostics, 0u, &item) ==
                  TYPE_BRIDGE_STATUS_OK &&
              item.code.length == strlen("provider_cancelled") &&
              memcmp(item.code.data, "provider_cancelled", item.code.length) == 0;
  REQUIRE(release(&derived) &&
          type_bridge_cancellation_close(&cancellation) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(cancelled && traced_requests(live) == requests);
  puts("G05 pre-dispatch cancellation of a step read: passed");

  /* Zero: dimension 0 is the timeout, which zero unbounds; 6, role
   * players, is read through the membership, which answers its member. */
  for (index = 0u; index < 8u; ++index) {
    bool kept;
    limits = policy;
    switch (index) {
      case 0u: limits.timeout_milliseconds = 0; break;
      case 1u: limits.items = 0u; break;
      case 2u: limits.bytes = 0u; break;
      case 3u: limits.graph_nodes = 0u; break;
      case 4u: limits.attribute_values = 0u; break;
      case 5u: limits.collection_members = 0u; break;
      case 6u: limits.role_players = 0u; break;
      default: limits.statements = 0u; break;
    }
    status = attempt_under(live, &limits, index == 6u ? member_rows : people_rows);
    if (index == 0u) {
      kept = status == TYPE_BRIDGE_STATUS_OK && answered_rows(live, &count) && count == 2u;
    } else {
      kept = refused_as(live, status, TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_RESOURCE_LIMIT);
    }
    if (index == 6u && kept) {
      REQUIRE(type_bridge_execution_diagnostics_get_v1(live->diagnostics, 0u, &item) ==
                  TYPE_BRIDGE_STATUS_OK &&
              copy_view(item.code, code, sizeof(code)));
      no_partial_result = live->rows == NULL;
    }
    if (!kept) {
      fprintf(stderr, "zero limit dimension %zu answered status %d\n", index, (int)status);
      step_report(live->diagnostics);
    }
    zero_tightening_all = zero_tightening_all && kept;
  }

  /* Plus one: every dimension but the statement count raised past its
   * default is kept, and the read answers. */
  for (index = 0u; index < 7u; ++index) {
    bool kept;
    limits = policy;
    switch (index) {
      case 0u: limits.timeout_milliseconds += 1; break;
      case 1u: limits.items += 1u; break;
      case 2u: limits.bytes += 1u; break;
      case 3u: limits.graph_nodes += 1u; break;
      case 4u: limits.attribute_values += 1u; break;
      case 5u: limits.collection_members += 1u; break;
      default: limits.role_players += 1u; break;
    }
    status = attempt_under(live, &limits, index == 6u ? member_rows : people_rows);
    kept = status == TYPE_BRIDGE_STATUS_OK && answered_rows(live, &count) &&
           count == (index == 6u ? 1u : 2u);
    if (!kept) {
      fprintf(stderr, "raised limit dimension %zu answered status %d\n", index, (int)status);
      step_report(live->diagnostics);
    }
    plus_one_kept_all = plus_one_kept_all && kept;
  }

  /* Past maximum: more than 4,096 statements is refused by name. */
  limits = policy;
  limits.statements = 4097u;
  status = derive(live, &limits, NULL, &derived);
  past_maximum_refused =
      status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && derived.database == NULL &&
      derived.proxy == NULL &&
      type_bridge_execution_diagnostics_get_v1(live->diagnostics, 0u, &item) ==
          TYPE_BRIDGE_STATUS_OK &&
      item.code.length == strlen("c_query_execution_limits_invalid") &&
      memcmp(item.code.data, "c_query_execution_limits_invalid", item.code.length) == 0;
  REQUIRE(release(&derived));
  type_bridge_execution_diagnostics_close(&live->diagnostics);

  json_put(&json,
           "{\"defaults\":{\"attribute_values\":%" PRIu64 ",\"bytes\":%" PRIu64
           ",\"collection_members\":%" PRIu64 ",\"graph_nodes\":%" PRIu64 ",\"items\":%" PRIu64
           ",\"role_players\":%" PRIu64 ",\"statements\":%u,\"timeout_milliseconds\":%" PRId64
           "},\"enforced\":{\"category\":\"resource_limit\",\"code\":\"%s\","
           "\"dimension\":\"role_players\",\"no_partial_result\":%s},"
           "\"past_maximum_refused\":%s,\"plus_one_kept_all\":%s,\"zero_tightening_all\":%s}",
           policy.attribute_values, policy.bytes, policy.collection_members, policy.graph_nodes,
           policy.items, policy.role_players, policy.statements, policy.timeout_milliseconds,
           code, no_partial_result ? "true" : "false", past_maximum_refused ? "true" : "false",
           plus_one_kept_all ? "true" : "false", zero_tightening_all ? "true" : "false");
  REQUIRE(emit_json(live, "resource_limits", &json));
  puts("G06 step limits: zero ceilings, raised limits, past-maximum refusal: passed");
  return 1;
}

/* Every typed query lane on `live`. */
/* A stored manager answers a put through its parent, retaining its IID and note. */
static int staff_type_matches(step_live_t *live) {
  type_bridge_plan_builder_t *p = live->plan;
  fixture_employee_handle_t h;
  fixture_employee_values_t values = {0};
  const fixture_employee_plan_view_t *staff = NULL;
  tb_step_t step;
  size_t count = 0u;
  values.identifier = "query-manager";
  values.party_name = "Query Manager";
  values.rank = 5;
  REQUIRE(fixture_employee_get_exact(p, values.identifier, &h) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fixture_employee_rows(p, h, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) &&
          answered_rows(live, &count) && count == 0u);
  REQUIRE(fixture_employee_put(p, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_employee_at(live->rows, 0u, 0u, &staff, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          staff->kind == fixture_manager_model.ordinal &&
          strcmp(staff->value.manager.iid, crud.manager.text) == 0 &&
          strcmp(staff->value.manager.manager_note, "query lead") == 0);
  REQUIRE(fixture_employee_put_many(p, &values, 1u, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ROWS) &&
          answered_rows(live, &count) && count == 1u);
  REQUIRE(fixture_employee_at(live->rows, 0u, 0u, &staff, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          staff->kind == fixture_manager_model.ordinal &&
          strcmp(staff->value.manager.iid, crud.manager.text) == 0);
  values.identifier = "query-employee";
  values.party_name = "Query Employee";
  values.rank = 3;
  REQUIRE(fixture_employee_put_exact(p, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_employee_at(live->rows, 0u, 0u, &staff, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          staff->kind == fixture_employee_model.ordinal &&
          strcmp(staff->value.employee.iid, crud.employee.text) == 0);
  REQUIRE(fixture_employee_put_exact_many(p, &values, 1u, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ROWS) &&
          answered_rows(live, &count) && count == 1u);
  return 1;
}

static int queries_on(step_live_t *live) {
  REQUIRE(staff_type_matches(live));
  return lane_model_values(live) && lane_owner_iid_set(live) && lane_exact_subtypes(live) &&
         lane_single_type_filter(live) && lane_scalar_boolean(live) && lane_roles(live) &&
         lane_topology(live) &&
         lane_selection_shapes(live) && lane_terminals(live) && lane_grouped_reducer(live) &&
         lane_scalar_domain(live) && lane_schema_function(live) && lane_resource_limits(live);
}

/* A proxy connection to the staged server at TYPE_BRIDGE_C_REMOTE_PORT. */
static int open_proxy(const type_bridge_schema_package_t *package,
                      type_bridge_proxy_connection_t **out_proxy) {
  const char *port = getenv("TYPE_BRIDGE_C_REMOTE_PORT");
  type_bridge_proxy_connection_options_v1_t options;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  char endpoint[64];
  if (port == NULL || port[0] == '\0' ||
      snprintf(endpoint, sizeof(endpoint), "http://127.0.0.1:%s", port) >= (int)sizeof(endpoint)) {
    return 0;
  }
  memset(&options, 0, sizeof(options));
  options.struct_size = (uint32_t)sizeof(options);
  options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
  options.endpoint = step_view_of(endpoint);
  options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  if (type_bridge_proxy_connection_open_v1(package, &options, NULL, out_proxy, &diagnostics) !=
      TYPE_BRIDGE_STATUS_OK) {
    step_report(diagnostics);
    type_bridge_execution_diagnostics_close(&diagnostics);
    return 0;
  }
  return 1;
}

/* The typed query lanes on the setup's data: on the direct connection,
 * then through a proxy connection to the staged server, whose answers
 * must equal the direct ones. 1 when every lane was measured on both. */
static int sdk_steps_queries(const type_bridge_schema_package_t *package) {
  const type_bridge_iid_t *both[2];
  type_bridge_proxy_connection_t *proxy = NULL;
  step_live_t remote;
  int measured = 0;
  both[0] = crud.ada.typed;
  both[1] = crud.dana.typed;
  if (!sdk_queries_step_cardinality(crud.live.database, both)) return 0;
  puts("C structured cardinality failure of a step one(): passed");
  if (!queries_on(&crud.live) || !open_proxy(package, &proxy)) return 0;
  if (open_live(NULL, &remote)) {
    remote.proxy = proxy;
    remote.proof = "remote_runtime";
    measured = queries_on(&remote);
  }
  close_live(&remote);
  if (type_bridge_proxy_connection_close(&proxy) != TYPE_BRIDGE_STATUS_OK || !measured) return 0;
  puts("C typed query lanes through a proxy equal the direct ones: passed");
  return 1;
}

/* P5: a membership's insert, read, count, member change (an unlink and a
 * link in one write), keyless put, delete and repeated delete. */
static int relation_crud(step_live_t *live) {
  step_iid_t first = {NULL, {0}};
  step_iid_t second = {NULL, {0}};
  step_iid_t matched = {NULL, {0}};
  int64_t count = -1;
  int64_t deleted = -1;
  bool found = false;
  int measured = 0;
  if (!write_membership(live, &crud.ada, 0u, &first)) goto cleanup;
  puts("P5 database relation insert: passed");
  if (!read_at(live, &fixture_membership_model, &first, &found) || !found ||
      !member_is(live, &crud.ada, NULL, 0u)) {
    goto cleanup;
  }
  puts("P5 database relation get: passed");
  if (!count_of(live, &fixture_membership_model, &count) || count != 1) goto cleanup;
  puts("P5 database relation count: passed");
  {
    fixture_membership_handle_t membership;
    fixture_membership_plan_member_player_t ada;
    fixture_membership_plan_member_player_t replacement;
    tb_step_t steps[2];
    memset(&ada, 0, sizeof(ada));
    memset(&replacement, 0, sizeof(replacement));
    if (!membership_handle(live, &first, &membership) ||
        !person_handle(live, &crud.ada, &ada.person) ||
        !person_handle(live, &crud.cara, &replacement.person) ||
        fixture_membership_unlink_member(live->plan, membership, ada, &steps[0]) !=
            TYPE_BRIDGE_STATUS_OK ||
        fixture_membership_link_member(live->plan, membership, replacement, &steps[1]) !=
            TYPE_BRIDGE_STATUS_OK ||
        !fire_steps(live, true, steps, 2u, TYPE_BRIDGE_PLAN_STEP_ONE) ||
        !member_is(live, &crud.cara, NULL, 0u) ||
        !read_at(live, &fixture_membership_model, &first, &found) || !found ||
        !member_is(live, &crud.cara, NULL, 0u)) {
      goto cleanup;
    }
  }
  puts("P5 database relation member change: passed");
  /* No membership holds Ada now, so her put inserts; Cara's matches the
   * first one. */
  if (!write_membership(live, &crud.ada, 1u, &second) || same(second.text, first.text) || !write_membership(live, &crud.cara, 1u, &matched) ||
      !same(matched.text, first.text) || !count_of(live, &fixture_membership_model, &count) ||
      count != 2) {
    goto cleanup;
  }
  puts("P5 database relation put: passed");
  if (!delete_at(live, &fixture_membership_model, &first, &deleted) || deleted != 1 ||
      !delete_at(live, &fixture_membership_model, &second, &deleted) || deleted != 1 ||
      !delete_at(live, &fixture_membership_model, &second, &deleted) || deleted != 0) {
    goto cleanup;
  }
  puts("P5 database relation delete and repeated delete: passed");
  if (!count_of(live, &fixture_membership_model, &count) || count != 0) goto cleanup;
  puts("P5 final relation count zero: passed");
  puts("P5 generated C relation CRUD journey: passed");
  measured = 1;
cleanup:
  type_bridge_iid_close(&first.typed);
  type_bridge_iid_close(&second.typed);
  type_bridge_iid_close(&matched.typed);
  return measured;
}

static int crud_finish(step_live_t *live) {
  char fact[512];
  int64_t count = -1;
  int64_t deleted = -1;
  /* relation_lifecycle: the query membership's delete is a write that
   * removes it and a read that then finds none. */
  REQUIRE(delete_once(live, &fixture_network_link_model, &crud.network_link));
  REQUIRE(delete_once(live, &fixture_membership_model, &crud.membership));
  REQUIRE(snprintf(fact, sizeof(fact),
                   "{\"created\":%s,\"deleted\":true,\"model\":\"membership\","
                   "\"player_key\":\"%s\",\"role\":\"member\"}",
                   crud.relation_created ? "true" : "false",
                   crud.relation_player_key) < (int)sizeof(fact));
  REQUIRE(emit_fact(live->proof, "relation_lifecycle", fact));
  REQUIRE(delete_once(live, &fixture_manager_model, &crud.manager));
  REQUIRE(delete_once(live, &fixture_employee_model, &crud.employee));
  puts("C14/C16/C17 query fixture cleanup: passed");

  REQUIRE(relation_crud(live));

  REQUIRE(delete_once(live, &fixture_person_model, &crud.ada));
  REQUIRE(delete_once(live, &fixture_person_model, &crud.cara));
  REQUIRE(delete_once(live, &fixture_person_model, &crud.dana));
  REQUIRE(delete_at(live, &fixture_person_model, &crud.dana, &deleted) && deleted == 0);
  puts("P4 database delete and repeated delete: passed");
  REQUIRE(count_of(live, &fixture_person_model, &count) && count == 0);
  REQUIRE(snprintf(fact, sizeof(fact),
                   "{\"created\":%s,\"deleted\":true,\"key\":\"%s\","
                   "\"model\":\"person\",\"read_after_create\":%s}",
                   crud.entity_created ? "true" : "false", crud.entity_key,
                   crud.entity_read_after_create ? "true" : "false") < (int)sizeof(fact));
  REQUIRE(emit_fact(live->proof, "entity_lifecycle", fact));
  puts("P4 final database count zero: passed");
  puts("P4 generated C entity CRUD journey: passed");
  return 1;
}

/* Remove what the setup wrote, then run the relation CRUD and the person
 * deletes; 1 when every lane was measured. */
static int sdk_steps_crud_finish(void) {
  step_iid_t *const iids[7] = {&crud.ada,        &crud.cara,       &crud.dana,
                               &crud.employee,   &crud.manager,    &crud.membership,
                               &crud.network_link};
  const int measured = crud_finish(&crud.live);
  size_t index;
  for (index = 0u; index < 7u; ++index) {
    type_bridge_iid_close(&iids[index]->typed);
  }
  close_live(&crud.live);
  return measured;
}

#ifdef TYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC
/* The Serialization codec lane: a person and the employment it plays in,
 * read as one row of a step select on the direct connection and through
 * the proxy. Each row's model view encodes as its canonical snapshot
 * record; both connections must give the same bytes, which go to the
 * evidence directory. */

static const step_person_t serialized = {
    "v5-live-person", NULL, NULL, 70, 0, 0, 1u, 55, "2026-08-03", "2026-08-03T03:55:00",
    "2026-08-03T03:55:00Z", "128.45", UINT64_C(0x402047ae147ae148), "P6D"};

/* Insert the person with no aliases, foo__bar, nickname or score floor. */
static int write_serialized(step_live_t *live, step_iid_t *out_iid) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t ordinal = fixture_person_model.ordinal;
  const fixture_person_plan_view_t *person = NULL;
  uint32_t fields[10];
  uint32_t values[10];
  size_t n = 0u;
  uint32_t type = 0u;
  uint32_t created = 0u;
  double double_value;
  tb_step_t step;
  int ok = 1;
  memcpy(&double_value, &serialized.double_bits, sizeof(double_value));
  REQUIRE(type_of(live, &fixture_person_model, &type));
#define FIELD(index, call)                                                     \
  do {                                                                         \
    fields[n] = type_bridge_plan_builder_model_field(p, ordinal, (index));     \
    ok = ok && (call) == TYPE_BRIDGE_STATUS_OK;                                \
    ++n;                                                                       \
  } while (0)
  FIELD(2u, type_bridge_plan_string_step_value(
                p, tb_string(step_view_of(serialized.identifier)), &values[n]));
  FIELD(4u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(serialized.score),
                                                   &values[n]));
  FIELD(6u, type_bridge_plan_bool_step_value(p, tb_bool(serialized.boolean_value), &values[n]));
  FIELD(7u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(serialized.constrained),
                                                   &values[n]));
  FIELD(8u, type_bridge_plan_date_step_value(p, tb_date(step_view_of(serialized.date)),
                                             &values[n]));
  FIELD(9u, type_bridge_plan_datetime_step_value(
                p, tb_datetime(step_view_of(serialized.datetime)), &values[n]));
  FIELD(10u, type_bridge_plan_datetime_tz_step_value(
                 p, tb_datetime_tz(step_view_of(serialized.datetime_tz)), &values[n]));
  FIELD(11u, type_bridge_plan_decimal_step_value(
                 p, tb_decimal(step_view_of(serialized.decimal)), &values[n]));
  FIELD(12u, type_bridge_plan_double_64_step_value(p, tb_double_64(double_value), &values[n]));
  FIELD(13u, type_bridge_plan_duration_step_value(
                 p, tb_duration(step_view_of(serialized.duration)), &values[n]));
#undef FIELD
  REQUIRE(ok);
  REQUIRE(type_bridge_plan_step_insert(p, type, 0u, fields, values, n, NULL, NULL, 0u, &step,
                                       &created) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(fixture_person_at(live->rows, 0u, 0u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          person != NULL && copy_step_iid(person->iid, out_iid));
  return 1;
}

/* Insert an employment whose employee is the person at `person`. */
static int write_employment(step_live_t *live, const step_iid_t *person) {
  fixture_employment_values_t values;
  tb_step_t step;
  memset(&values, 0, sizeof(values));
  REQUIRE(person_handle(live, person, &values.employee));
  REQUIRE(fixture_employment_insert(live->plan, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
  return fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE);
}

/* The employment and its employee as one row of a step select, each
 * encoded as its snapshot record. */
static int snapshot_pair(step_live_t *live, type_bridge_canonical_bytes_t **out_entity,
                         type_bridge_canonical_bytes_t **out_relation, step_iid_t *out_iid) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL};
  const fixture_employment_plan_view_t *employment = NULL;
  const fixture_person_plan_view_t *person = NULL;
  fixture_employment_handle_t link;
  fixture_person_handle_t employee;
  fixture_employment_plan_employee_match_t match;
  uint32_t columns[2];
  tb_step_t step;
  size_t count = 0u;
  memset(&match, 0, sizeof(match));
  REQUIRE(fixture_person_get(p, serialized.identifier, &employee) == TYPE_BRIDGE_STATUS_OK &&
          fixture_employment_all(p, &link) == TYPE_BRIDGE_STATUS_OK);
  match.person = employee;
  REQUIRE(fixture_employment_where(p, &link, fixture_employment_links_employee(p, link, match)) ==
          TYPE_BRIDGE_STATUS_OK);
  columns[0] = link.binding;
  columns[1] = employee.binding;
  REQUIRE(type_bridge_plan_step_select(p, kinds, columns, 2u, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_ROWS) && answered_rows(live, &count) &&
          count == 1u);
  REQUIRE(fixture_employment_at(live->rows, 0u, 0u, &employment, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          fixture_person_at(live->rows, 0u, 1u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          employment != NULL && person != NULL);
  REQUIRE(type_bridge_rows_result_view_snapshot(live->rows, &fixture_person_model, person,
                                                out_entity, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_rows_result_view_snapshot(live->rows, &fixture_employment_model, employment,
                                                out_relation, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  if (out_iid != NULL) REQUIRE(copy_step_iid(employment->iid, out_iid));
  return 1;
}

static int same_bytes(const type_bridge_canonical_bytes_t *left,
                      const type_bridge_canonical_bytes_t *right) {
  type_bridge_byte_view_t a = {NULL, 0u};
  type_bridge_byte_view_t b = {NULL, 0u};
  return type_bridge_canonical_bytes_view(left, &a) == TYPE_BRIDGE_STATUS_OK &&
         type_bridge_canonical_bytes_view(right, &b) == TYPE_BRIDGE_STATUS_OK &&
         a.length != 0u && a.length == b.length && memcmp(a.data, b.data, a.length) == 0;
}

static int write_evidence(const char *directory, const char *name,
                          const type_bridge_canonical_bytes_t *bytes) {
  type_bridge_byte_view_t view = {NULL, 0u};
  char path[4096];
  FILE *stream;
  if (type_bridge_canonical_bytes_view(bytes, &view) != TYPE_BRIDGE_STATUS_OK ||
      snprintf(path, sizeof(path), "%s/%s", directory, name) >= (int)sizeof(path)) {
    return 0;
  }
  stream = fopen(path, "wbx");
  if (stream == NULL) return 0;
  if (fwrite(view.data, 1u, view.length, stream) != view.length) {
    (void)fclose(stream);
    return 0;
  }
  return fclose(stream) == 0;
}

/* 1 when the snapshots were equal on both connections and written to
 * TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE_DIR. */
static int sdk_steps_serialization(const type_bridge_schema_package_t *package,
                                   const type_bridge_database_t *database) {
  const char *directory = getenv("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE_DIR");
  type_bridge_canonical_bytes_t *direct[2] = {NULL, NULL};
  type_bridge_canonical_bytes_t *remote[2] = {NULL, NULL};
  type_bridge_proxy_connection_t *proxy = NULL;
  step_live_t storage;
  step_live_t *live = &storage;
  step_live_t through;
  step_iid_t person = {NULL, {0}};
  step_iid_t employment = {NULL, {0}};
  size_t index;
  int measured = 0;
  if (directory == NULL || !open_live(database, live)) return 0;
  memset(&through, 0, sizeof(through));
  if (write_serialized(live, &person) && write_employment(live, &person) &&
      snapshot_pair(live, &direct[0], &direct[1], &employment) &&
      open_proxy(package, &proxy) && open_live(NULL, &through)) {
    long requests;
    through.proxy = proxy;
    requests = traced_requests(&through);
    measured = snapshot_pair(&through, &remote[0], &remote[1], NULL) &&
               (requests < 0 || traced_requests(&through) - requests == 1) &&
               same_bytes(direct[0], remote[0]) && same_bytes(direct[1], remote[1]) &&
               write_evidence(directory, "entity.bin", direct[0]) &&
               write_evidence(directory, "relation.bin", direct[1]);
  }
  measured = delete_once(live, &fixture_employment_model, &employment) &&
             delete_once(live, &fixture_person_model, &person) && measured;
  close_live(&through);
  (void)type_bridge_proxy_connection_close(&proxy);
  for (index = 0u; index < 2u; ++index) {
    (void)type_bridge_canonical_bytes_close(&direct[index]);
    (void)type_bridge_canonical_bytes_close(&remote[index]);
  }
  type_bridge_iid_close(&person.typed);
  type_bridge_iid_close(&employment.typed);
  close_live(live);
  if (!measured) return 0;
  puts("Serialization C live codec direct/remote parity: passed");
  return 1;
}
#endif

/* The program: the CRUD, query and Serialization lanes on one database. */
#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "generated C entity check failed at line %d\n",         \
              __LINE__);                                                       \
      return __LINE__;                                                         \
    }                                                                          \
  } while (0)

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
  database_config.address = step_view_of(address);
  database_config.database = step_view_of(database_name);
  database_config.username = step_view_of(username);
  database_config.password = step_view_of(password);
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
  CHECK(sdk_steps_serialization(package, database));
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
