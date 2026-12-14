#define _POSIX_C_SOURCE 200809L

/* The live consumer's step statements. This unit includes the generated step
 * layer, which the legacy layers of consumer.c replace; both are static
 * inline, so the two units link into one program. */
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

int sdk_queries_step_cardinality(const type_bridge_database_t *database,
                                 const type_bridge_iid_t *const *people);
int sdk_steps_temporal_replacement(const type_bridge_database_t *database);
int sdk_steps_crud_setup(const type_bridge_database_t *database, const char **out_ada,
                         const char **out_dana, const char **out_membership,
                         const char **out_network_link);
int sdk_steps_crud_finish(void);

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
int sdk_queries_step_cardinality(const type_bridge_database_t *database,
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

/* The connection, the one plan every statement of a lane is recorded on,
 * and the answer of the last fired statement. */
typedef struct step_live {
  const type_bridge_database_t *database;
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

static int copy_step_iid(const char *text, step_iid_t *output) {
  return copy_text(text, output->text, sizeof(output->text)) &&
         type_bridge_iid_open(step_view_of(output->text), &output->typed) ==
             TYPE_BRIDGE_STATUS_OK;
}

static int open_live(const type_bridge_database_t *database, step_live_t *live) {
  memset(live, 0, sizeof(*live));
  live->database = database;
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
  type_bridge_status_t status;
  type_bridge_rows_result_free(&live->rows);
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  status = write ? type_bridge_database_write(live->database, live->plan, steps, count,
                                              result, &live->rows, &live->diagnostics)
                 : type_bridge_database_read(live->database, live->plan, steps, count,
                                             result, &live->rows, &live->diagnostics);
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

static int emit_fact(const char *observation_ref, const char *json) {
  return printf("TYPE_BRIDGE_C_FACT\t%s\tdirect_runtime\t%s\n", observation_ref, json) > 0;
}

/* P4 temporal replacement fidelity: a set of another field keeps the
 * temporal values exactly as written. */
int sdk_steps_temporal_replacement(const type_bridge_database_t *database) {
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

/* Write the people, parties and relations the typed query lane reads; its
 * iids stay valid until sdk_steps_crud_finish. */
int sdk_steps_crud_setup(const type_bridge_database_t *database, const char **out_ada,
                         const char **out_dana, const char **out_membership,
                         const char **out_network_link) {
  memset(&crud, 0, sizeof(crud));
  if (!open_live(database, &crud.live) || !crud_setup(&crud.live)) return 0;
  *out_ada = crud.ada.text;
  *out_dana = crud.dana.text;
  *out_membership = crud.membership.text;
  *out_network_link = crud.network_link.text;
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
  REQUIRE(emit_fact("relation_lifecycle", fact));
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
  REQUIRE(emit_fact("entity_lifecycle", fact));
  puts("P4 final database count zero: passed");
  puts("P4 generated C entity CRUD journey: passed");
  return 1;
}

/* Remove what the setup wrote, then run the relation CRUD and the person
 * deletes; 1 when every lane was measured. */
int sdk_steps_crud_finish(void) {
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
