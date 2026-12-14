/* The C Projected live producer, on step statements. Every printed fact is
 * read back from the live database. */
#include <inttypes.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <projected/models.h>
#include <projected_foreign/models.h>

#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C Projected live failure at line %d\n", __LINE__);      \
      report(live.diagnostics);                                                \
      return __LINE__;                                                         \
    }                                                                          \
  } while (0)

/* In a helper: report the failed line and answer 0. */
#define REQUIRE(condition)                                                     \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C Projected live failure at line %d\n", __LINE__);      \
      report(live->diagnostics);                                               \
      return 0;                                                                \
    }                                                                          \
  } while (0)

#define FACT_BYTES 1024u

/* The connection, the one plan every statement is recorded on, and the
 * answer of the last fired statement. */
typedef struct live {
  type_bridge_database_t *database;
  type_bridge_plan_builder_t *plan;
  type_bridge_rows_result_t *rows;
  type_bridge_execution_diagnostics_t *diagnostics;
} live_t;

typedef struct iid_copy {
  type_bridge_iid_t *typed;
  char text[160];
} iid_copy_t;

typedef struct person_fixture {
  const char *identifier;
  const char *nickname;
  int64_t score;
  int64_t foo_bar;
  int64_t score_gte;
  uint8_t boolean_value;
  const char *date;
  const char *datetime;
  const char *datetime_tz;
  const char *decimal;
  uint64_t double_bits;
  const char *duration;
} person_fixture_t;

/* What the journey creates, by iid. */
typedef struct created {
  iid_copy_t ada, dana, robot, negative_robot;
  iid_copy_t interaction_robot, interaction_absent, interaction_person;
  iid_copy_t plain_activity, event, container;
} created_t;

static type_bridge_byte_view_t view_of(const char *text) {
  return (type_bridge_byte_view_t){(const uint8_t *)text, strlen(text)};
}

static void report(type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t item;
  if (diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &item) ==
          TYPE_BRIDGE_STATUS_OK) {
    fprintf(stderr, "%.*s: %.*s\n", (int)item.code.length,
            (const char *)item.code.data, (int)item.message.length,
            (const char *)item.message.data);
  }
}

static uint32_t required_http_port(void) {
  const char *value = getenv("TYPE_BRIDGE_PROJECTED_LIVE_HTTP_PORT");
  char *end = NULL;
  unsigned long parsed;
  const unsigned char *cursor;
  if (value == NULL || value[0] == '\0') {
    return 0u;
  }
  for (cursor = (const unsigned char *)value; *cursor != '\0'; ++cursor) {
    if (*cursor < (unsigned char)'0' || *cursor > (unsigned char)'9') {
      return 0u;
    }
  }
  parsed = strtoul(value, &end, 10);
  if (end == NULL || *end != '\0' || parsed == 0ul || parsed > 65535ul) {
    return 0u;
  }
  return (uint32_t)parsed;
}

static int text_is(type_bridge_byte_view_t actual, const char *expected) {
  size_t length = strlen(expected);
  return actual.data != NULL && actual.length == length &&
         memcmp(actual.data, expected, length) == 0;
}

/* A read value goes into a JSON string as it is: printable ASCII only. */
static int json_safe(const char *text) {
  const unsigned char *cursor;
  if (text == NULL) {
    return 0;
  }
  for (cursor = (const unsigned char *)text; *cursor != '\0'; ++cursor) {
    if (*cursor < 0x20u || *cursor > 0x7eu || *cursor == '"' || *cursor == '\\') {
      return 0;
    }
  }
  return 1;
}

/* Append to a fact buffer; 0 when it does not fit. */
static int append(char *buffer, const char *format, ...) {
  size_t used = strlen(buffer);
  va_list arguments;
  int written;
  va_start(arguments, format);
  written = vsnprintf(buffer + used, FACT_BYTES - used, format, arguments);
  va_end(arguments);
  return written >= 0 && (size_t)written < FACT_BYTES - used;
}

static int copy_iid(const char *text, iid_copy_t *output) {
  size_t length = text == NULL ? 0u : strlen(text);
  if (length == 0u || length >= sizeof(output->text)) {
    return 0;
  }
  memcpy(output->text, text, length + 1u);
  return type_bridge_iid_open(view_of(output->text), &output->typed) ==
         TYPE_BRIDGE_STATUS_OK;
}

/* Fire `step` as a read or a write, answering as `result`; the previous
 * answer is freed first. */
static int fire(live_t *live, bool write, tb_step_t step, uint32_t result) {
  type_bridge_status_t status;
  type_bridge_rows_result_free(&live->rows);
  type_bridge_execution_diagnostics_close(&live->diagnostics);
  status = write ? type_bridge_database_write(live->database, live->plan, &step, 1u,
                                              result, &live->rows, &live->diagnostics)
                 : type_bridge_database_read(live->database, live->plan, &step, 1u,
                                             result, &live->rows, &live->diagnostics);
  REQUIRE(status == TYPE_BRIDGE_STATUS_OK && live->rows != NULL);
  return 1;
}

static int type_of(live_t *live, const type_bridge_projected_token_v1_t *model,
                   uint32_t *out_type) {
  REQUIRE(type_bridge_plan_builder_type_token(live->plan, model,
                                              view_of("projected_plan_open"),
                                              out_type) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* The thing of `model` (subtypes included) whose iid is `iid`. */
static int thing_at(live_t *live, const type_bridge_projected_token_v1_t *model,
                    const iid_copy_t *iid, uint32_t *out_thing) {
  const type_bridge_iid_t *one[1];
  uint32_t type = 0u;
  uint32_t thing = 0u;
  one[0] = iid->typed;
  REQUIRE(type_of(live, model, &type));
  REQUIRE(type_bridge_plan_step_thing(live->plan, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, type,
                                      &thing) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_thing_and(
              live->plan, thing,
              type_bridge_plan_step_iid_in(live->plan, thing, one, 1u),
              out_thing) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* Read the `model` row whose iid is `iid`: its view, or NULL when none is
 * stored. The view borrows live->rows. */
static int read_iid(live_t *live, const type_bridge_projected_token_v1_t *model,
                    const iid_copy_t *iid, const void **out_view) {
  uint32_t thing = 0u;
  tb_step_t step;
  size_t count = 0u;
  *out_view = NULL;
  REQUIRE(thing_at(live, model, iid, &thing));
  REQUIRE(type_bridge_plan_step_of(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_FIRST));
  REQUIRE(type_bridge_rows_result_count(live->rows, &count, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          count <= 1u);
  if (count == 1u) {
    REQUIRE(type_bridge_rows_result_model_view(live->rows, 0u, 0u, model, out_view,
                                               &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            *out_view != NULL);
  }
  return 1;
}

/* Every stored `model` thing, subtypes included. */
static int count_of(live_t *live, const type_bridge_projected_token_v1_t *model,
                    int64_t *out_count) {
  uint32_t type = 0u;
  uint32_t thing = 0u;
  tb_step_t step;
  REQUIRE(type_of(live, model, &type));
  REQUIRE(type_bridge_plan_step_thing(live->plan, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, type,
                                      &thing) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_plan_step_of(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, false, step, TYPE_BRIDGE_PLAN_STEP_COUNT));
  REQUIRE(type_bridge_rows_result_integer_64(live->rows, 0u, 0u, out_count,
                                             &live->diagnostics) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

/* Delete the `model` thing at `iid`; it must no longer read. */
static int delete_iid(live_t *live, const type_bridge_projected_token_v1_t *model,
                      const iid_copy_t *iid) {
  uint32_t thing = 0u;
  tb_step_t step;
  int64_t deleted = 0;
  const void *after = NULL;
  REQUIRE(thing_at(live, model, iid, &thing));
  REQUIRE(type_bridge_plan_step_delete(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_COUNT));
  REQUIRE(type_bridge_rows_result_integer_64(live->rows, 0u, 0u, &deleted,
                                             &live->diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          deleted == 1);
  REQUIRE(read_iid(live, model, iid, &after) && after == NULL);
  return 1;
}

/* Insert a person through the generic insert: the generated one is absent
 * because a person owns an ordered list, which this journey leaves empty. */
static int insert_person(live_t *live, const person_fixture_t *fixture,
                         iid_copy_t *out_iid) {
  type_bridge_plan_builder_t *p = live->plan;
  const uint32_t ordinal = projected_person_model.ordinal;
  uint32_t fields[13];
  uint32_t values[13];
  size_t n = 0u;
  uint32_t type = 0u;
  uint32_t created = 0u;
  double double_value;
  tb_step_t step;
  const projected_person_plan_view_t *person = NULL;
  int ok = 1;
  memcpy(&double_value, &fixture->double_bits, sizeof(double_value));
  REQUIRE(type_of(live, &projected_person_model, &type));
#define FIELD(index, call)                                                     \
  do {                                                                         \
    fields[n] = type_bridge_plan_builder_model_field(p, ordinal, (index));     \
    ok = ok && (call) == TYPE_BRIDGE_STATUS_OK;                                \
    ++n;                                                                       \
  } while (0)
  FIELD(1u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->foo_bar),
                                                   &values[n]));
  FIELD(2u, type_bridge_plan_string_step_value(p, tb_string(view_of(fixture->identifier)),
                                               &values[n]));
  if (fixture->nickname != NULL) {
    FIELD(3u, type_bridge_plan_string_step_value(p, tb_string(view_of(fixture->nickname)),
                                                 &values[n]));
  }
  FIELD(4u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->score),
                                                   &values[n]));
  FIELD(5u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->score_gte),
                                                   &values[n]));
  FIELD(6u, type_bridge_plan_bool_step_value(p, tb_bool(fixture->boolean_value), &values[n]));
  FIELD(7u, type_bridge_plan_integer_64_step_value(p, tb_integer_64(fixture->score),
                                                   &values[n]));
  FIELD(8u, type_bridge_plan_date_step_value(p, tb_date(view_of(fixture->date)), &values[n]));
  FIELD(9u, type_bridge_plan_datetime_step_value(p, tb_datetime(view_of(fixture->datetime)),
                                                 &values[n]));
  FIELD(10u, type_bridge_plan_datetime_tz_step_value(
                 p, tb_datetime_tz(view_of(fixture->datetime_tz)), &values[n]));
  FIELD(11u, type_bridge_plan_decimal_step_value(p, tb_decimal(view_of(fixture->decimal)),
                                                 &values[n]));
  FIELD(12u, type_bridge_plan_double_64_step_value(p, tb_double_64(double_value), &values[n]));
  FIELD(13u, type_bridge_plan_duration_step_value(p, tb_duration(view_of(fixture->duration)),
                                                  &values[n]));
#undef FIELD
  REQUIRE(ok);
  REQUIRE(type_bridge_plan_step_insert(p, type, 0u, fields, values, n, NULL, NULL, 0u, &step,
                                       &created) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(projected_person_at(live->rows, 0u, 0u, &person, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          strcmp(person->identifier, fixture->identifier) == 0 &&
          copy_iid(person->iid, out_iid));
  return 1;
}

static int insert_robot(live_t *live, int64_t key, int64_t constrained,
                        iid_copy_t *out_iid) {
  projected_robot_values_t values = {0};
  const projected_robot_plan_view_t *robot = NULL;
  tb_step_t step;
  values.robot_id = key;
  values.val_constrained = constrained;
  REQUIRE(projected_robot_insert(live->plan, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
  REQUIRE(projected_robot_at(live->rows, 0u, 0u, &robot, &live->diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          robot->robot_id == key && copy_iid(robot->iid, out_iid));
  return 1;
}

/* Players are named by their iid. */
static int person_player(live_t *live, const iid_copy_t *iid,
                         projected_person_handle_t *out) {
  const type_bridge_iid_t *one[1];
  one[0] = iid->typed;
  REQUIRE(projected_person_all(live->plan, out) == TYPE_BRIDGE_STATUS_OK &&
          projected_person_where(
              live->plan, out,
              type_bridge_plan_step_iid_in(live->plan, out->binding, one, 1u)) ==
              TYPE_BRIDGE_STATUS_OK);
  return 1;
}

static int create_live_records(live_t *live, created_t *created) {
  static const person_fixture_t ada = {
      "data-ada", "Ada", 38, 7, 40, 0u, "2026-08-12", "2026-08-12T09:30:00",
      "2026-08-12T09:30:00Z", "38.5", UINT64_C(0x4043000000000000), "PT38S"};
  static const person_fixture_t dana = {
      "data-dana", NULL, 45, 9, 40, 1u, "2026-08-13", "2026-08-13T10:45:00",
      "2026-08-13T10:45:00Z", "45.5", UINT64_C(0x4046800000000000), "PT45S"};
  type_bridge_plan_builder_t *p = live->plan;
  projected_person_handle_t ada_player;
  projected_person_handle_t dana_player;
  projected_robot_handle_t robot_player;
  projected_event_handle_t event_player;
  tb_step_t step;
  REQUIRE(insert_person(live, &ada, &created->ada));
  REQUIRE(insert_person(live, &dana, &created->dana));
  REQUIRE(insert_robot(live, 7, 12, &created->robot));
  REQUIRE(insert_robot(live, -7, 13, &created->negative_robot));
  REQUIRE(person_player(live, &created->ada, &ada_player));
  REQUIRE(person_player(live, &created->dana, &dana_player));
  {
    const type_bridge_iid_t *one[1];
    one[0] = created->robot.typed;
    REQUIRE(projected_robot_all(p, &robot_player) == TYPE_BRIDGE_STATUS_OK &&
            projected_robot_where(
                p, &robot_player,
                type_bridge_plan_step_iid_in(p, robot_player.binding, one, 1u)) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    const char *keys[3] = {"data-interaction-robot", "data-interaction-absent",
                           "data-interaction-person"};
    iid_copy_t *iids[3] = {&created->interaction_robot, &created->interaction_absent,
                           &created->interaction_person};
    size_t index;
    for (index = 0u; index < 3u; ++index) {
      projected_interaction_values_t values;
      const projected_interaction_plan_view_t *interaction = NULL;
      memset(&values, 0, sizeof(values));
      values.identifier = keys[index];
      if (index == 0u) {
        values.actor.robot = robot_player;
        values.target = ada_player;
      } else if (index == 1u) {
        values.target = dana_player;
      } else {
        values.actor.person = ada_player;
        values.target = dana_player;
      }
      REQUIRE(projected_interaction_insert(p, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
      REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
      REQUIRE(projected_interaction_at(live->rows, 0u, 0u, &interaction,
                                       &live->diagnostics) == TYPE_BRIDGE_STATUS_OK &&
              copy_iid(interaction->iid, iids[index]));
    }
  }
  {
    projected_plain_activity_values_t values;
    const projected_plain_activity_plan_view_t *plain = NULL;
    memset(&values, 0, sizeof(values));
    values.participant = ada_player;
    REQUIRE(projected_plain_activity_insert(p, &values, &step, NULL) ==
            TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(projected_plain_activity_at(live->rows, 0u, 0u, &plain, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            copy_iid(plain->iid, &created->plain_activity));
  }
  {
    projected_event_values_t values;
    const projected_event_plan_view_t *event = NULL;
    const type_bridge_iid_t *one[1];
    memset(&values, 0, sizeof(values));
    values.subject = ada_player;
    REQUIRE(projected_event_insert(p, &values, &step, NULL) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(projected_event_at(live->rows, 0u, 0u, &event, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            copy_iid(event->iid, &created->event));
    one[0] = created->event.typed;
    REQUIRE(projected_event_all(p, &event_player) == TYPE_BRIDGE_STATUS_OK &&
            projected_event_where(
                p, &event_player,
                type_bridge_plan_step_iid_in(p, event_player.binding, one, 1u)) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    /* The item role takes several players, so the generated insert is
     * absent; the generic insert names the role. */
    const projected_container_plan_view_t *container = NULL;
    uint32_t type = 0u;
    uint32_t created_container = 0u;
    uint32_t role = 0u;
    /* A model's roles resolve once its type is registered on the plan. */
    REQUIRE(type_of(live, &projected_container_model, &type));
    role = type_bridge_plan_builder_model_role(p, projected_container_model.ordinal, 0u);
    REQUIRE(type_bridge_plan_step_insert(p, type, 0u, NULL, NULL, 0u, &role,
                                         &event_player.binding, 1u, &step,
                                         &created_container) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(fire(live, true, step, TYPE_BRIDGE_PLAN_STEP_ONE));
    REQUIRE(projected_container_at(live->rows, 0u, 0u, &container, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            copy_iid(container->iid, &created->container));
  }
  return 1;
}

static int require_counts(live_t *live, const int64_t expected[6]) {
  const type_bridge_projected_token_v1_t *models[6] = {
      &projected_person_model, &projected_robot_model, &projected_interaction_model,
      &projected_plain_activity_model, &projected_event_model, &projected_container_model};
  size_t index;
  for (index = 0u; index < 6u; ++index) {
    int64_t count = -1;
    REQUIRE(count_of(live, models[index], &count) && count == expected[index]);
  }
  return 1;
}

/* canonical_scalar_values: Ada as a step read hydrates her. */
static int observe_scalars(live_t *live, const created_t *created, char *fact) {
  const projected_person_plan_view_t *ada = NULL;
  const projected_person_plan_view_t *dana = NULL;
  uint64_t bits = 0u;
  REQUIRE(read_iid(live, &projected_person_model, &created->dana, (const void **)&dana) &&
          dana != NULL && strcmp(dana->identifier, "data-dana") == 0 && !dana->has_nickname);
  REQUIRE(read_iid(live, &projected_person_model, &created->ada, (const void **)&ada) &&
          ada != NULL && ada->has_nickname);
  REQUIRE(json_safe(ada->identifier) && json_safe(ada->nickname) &&
          json_safe(ada->val_date) && json_safe(ada->val_datetime) &&
          json_safe(ada->val_datetime_tz) && json_safe(ada->val_decimal) &&
          json_safe(ada->val_duration));
  memcpy(&bits, &ada->val_double, sizeof(bits));
  REQUIRE(append(
      fact,
      "{\"hydrated\":{\"boolean\":{\"kind\":\"boolean\",\"value\":%s},"
      "\"date\":{\"kind\":\"date\",\"value\":\"%s\"},"
      "\"datetime\":{\"kind\":\"datetime\",\"value\":\"%s\"},"
      "\"datetime_tz\":{\"kind\":\"datetime_tz\",\"value\":\"%s\"},"
      "\"decimal\":{\"kind\":\"decimal\",\"value\":\"%s\"},"
      "\"double\":{\"bits\":\"%016" PRIx64 "\",\"kind\":\"double\"},"
      "\"duration\":{\"kind\":\"duration\",\"value\":\"%s\"},"
      "\"long\":{\"kind\":\"long\",\"value\":\"%" PRId64 "\"},"
      "\"string\":{\"kind\":\"string\",\"value\":\"%s\"}},"
      "\"model\":\"person\",\"ref\":\"%s\"}",
      ada->val_bool ? "true" : "false", ada->val_date, ada->val_datetime,
      ada->val_datetime_tz, ada->val_decimal, bits, ada->val_duration, ada->score,
      ada->nickname, ada->identifier));
  return 1;
}

/* An interaction's optional actor as the relation row carries it. */
static int append_actor(live_t *live, const created_t *created, const char *relation_ref,
                        const iid_copy_t *iid, char *fact) {
  const projected_interaction_plan_view_t *interaction = NULL;
  REQUIRE(read_iid(live, &projected_interaction_model, iid, (const void **)&interaction) &&
          interaction != NULL && interaction->actor_count <= 1u &&
          interaction->target_count == 1u);
  if (interaction->actor_count == 0u) {
    return append(fact, "{\"actor\":null,\"relation_ref\":\"%s\"}", relation_ref);
  }
  if (interaction->actor[0].kind == projected_person_model.ordinal) {
    const projected_person_plan_player_exact_view_t *person = &interaction->actor[0].value.person;
    REQUIRE(json_safe(person->identifier) &&
            strcmp(person->iid, created->ada.text) == 0);
    return append(fact, "{\"actor\":{\"key\":\"%s\",\"model\":\"person\"},"
                        "\"relation_ref\":\"%s\"}",
                  person->identifier, relation_ref);
  }
  REQUIRE(interaction->actor[0].kind == projected_robot_model.ordinal);
  {
    const projected_robot_plan_player_view_t *robot = &interaction->actor[0].value.robot;
    REQUIRE(robot->has_robot_id && strcmp(robot->iid, created->robot.text) == 0);
    return append(fact, "{\"actor\":{\"key\":\"%" PRId64 "\",\"model\":\"robot\"},"
                        "\"relation_ref\":\"%s\"}",
                  robot->robot_id, relation_ref);
  }
}

/* integer_key_polymorphic_optional_role: signed keys, then each actor. */
static int observe_interactions(live_t *live, const created_t *created, char *fact) {
  const projected_robot_plan_view_t *robot = NULL;
  int64_t negative = 0;
  int64_t positive = 0;
  REQUIRE(read_iid(live, &projected_robot_model, &created->negative_robot,
                   (const void **)&robot) &&
          robot != NULL);
  negative = robot->robot_id;
  REQUIRE(read_iid(live, &projected_robot_model, &created->robot, (const void **)&robot) &&
          robot != NULL);
  positive = robot->robot_id;
  REQUIRE(append(fact,
                 "{\"integer_keys\":[{\"model\":\"robot\",\"ref\":\"robot-negative-7\","
                 "\"value\":\"%" PRId64 "\"},{\"model\":\"robot\",\"ref\":\"robot-7\","
                 "\"value\":\"%" PRId64 "\"}],\"optional_role\":\"actor\","
                 "\"relation\":\"interaction\",\"states\":[",
                 negative, positive));
  REQUIRE(append_actor(live, created, "interaction-absent", &created->interaction_absent,
                       fact));
  REQUIRE(append(fact, ","));
  REQUIRE(append_actor(live, created, "interaction-person", &created->interaction_person,
                       fact));
  REQUIRE(append(fact, ","));
  REQUIRE(append_actor(live, created, "interaction-robot", &created->interaction_robot,
                       fact));
  REQUIRE(append(fact, "]}"));
  return 1;
}

/* inherited_plain_activity_role_lifecycle, before its delete: read as a
 * base activity, first and as every row, the plain activity answers as
 * itself (a base activity has no instances of its own: its role is
 * abstract), and it carries Ada as its participant. */
static int observe_plain_activity(live_t *live, const created_t *created,
                                  char *participant_key, size_t key_size, bool *identity,
                                  bool *inherited) {
  static const uint32_t reads[2] = {TYPE_BRIDGE_PLAN_STEP_FIRST, TYPE_BRIDGE_PLAN_STEP_ROWS};
  const projected_plain_activity_plan_view_t *plain = NULL;
  uint32_t thing = 0u;
  tb_step_t step;
  REQUIRE(thing_at(live, &projected_base_activity_model, &created->plain_activity, &thing));
  REQUIRE(type_bridge_plan_step_of(live->plan, thing, &step) == TYPE_BRIDGE_STATUS_OK);
  *inherited = true;
  for (size_t index = 0u; index < 2u; ++index) {
    const projected_base_activity_plan_view_t *base = NULL;
    size_t count = 0u;
    REQUIRE(fire(live, false, step, reads[index]));
    REQUIRE(type_bridge_rows_result_count(live->rows, &count, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            count == 1u);
    REQUIRE(projected_base_activity_at(live->rows, 0u, 0u, &base, &live->diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            base != NULL);
    *inherited = *inherited && base->kind == projected_plain_activity_model.ordinal &&
                 strcmp(base->value.plain_activity.iid, created->plain_activity.text) == 0;
  }
  REQUIRE(read_iid(live, &projected_plain_activity_model, &created->plain_activity,
                   (const void **)&plain) &&
          plain != NULL);
  REQUIRE(plain->participant_count == 1u &&
          plain->participant[0].kind == projected_person_model.ordinal &&
          json_safe(plain->participant[0].identifier) &&
          strlen(plain->participant[0].identifier) < key_size);
  memcpy(participant_key, plain->participant[0].identifier,
         strlen(plain->participant[0].identifier) + 1u);
  *identity = strcmp(plain->participant[0].iid, created->ada.text) == 0;
  return 1;
}

/* relation_as_player: the container's item is the event, by iid. */
static int observe_container(live_t *live, const created_t *created, bool *preserved) {
  const projected_event_plan_view_t *event = NULL;
  const projected_container_plan_view_t *container = NULL;
  REQUIRE(read_iid(live, &projected_event_model, &created->event, (const void **)&event) &&
          event != NULL && event->subject_count == 1u &&
          strcmp(event->subject[0].identifier, "data-ada") == 0);
  REQUIRE(read_iid(live, &projected_container_model, &created->container,
                   (const void **)&container) &&
          container != NULL && container->item_count == 1u &&
          container->item[0].kind == projected_event_model.ordinal);
  *preserved = strcmp(container->item[0].iid, created->event.text) == 0;
  return 1;
}

/* cleanup, and the plain activity's delete observations. */
static int cleanup_live_records(live_t *live, const created_t *created, char *fact,
                                bool *read_after_delete, int64_t *plain_count) {
  const struct {
    const type_bridge_projected_token_v1_t *model;
    const iid_copy_t *iid;
    const char *ref;
  } order[10] = {
      {&projected_container_model, &created->container, "container-event"},
      {&projected_event_model, &created->event, "event-ada"},
      {&projected_plain_activity_model, &created->plain_activity, "plain-activity-ada"},
      {&projected_interaction_model, &created->interaction_person, "interaction-person"},
      {&projected_interaction_model, &created->interaction_absent, "interaction-absent"},
      {&projected_interaction_model, &created->interaction_robot, "interaction-robot"},
      {&projected_robot_model, &created->negative_robot, "robot-negative-7"},
      {&projected_robot_model, &created->robot, "robot-7"},
      {&projected_person_model, &created->dana, "data-dana"},
      {&projected_person_model, &created->ada, "data-ada"},
  };
  const struct {
    const type_bridge_projected_token_v1_t *model;
    const char *name;
  } models[6] = {
      {&projected_container_model, "container"},
      {&projected_event_model, "event"},
      {&projected_interaction_model, "interaction"},
      {&projected_person_model, "person"},
      {&projected_plain_activity_model, "plain-activity"},
      {&projected_robot_model, "robot"},
  };
  size_t index;
  REQUIRE(append(fact, "{\"order\":["));
  for (index = 0u; index < 10u; ++index) {
    REQUIRE(delete_iid(live, order[index].model, order[index].iid));
    if (order[index].model == &projected_plain_activity_model) {
      const void *after = NULL;
      REQUIRE(read_iid(live, &projected_plain_activity_model, &created->plain_activity,
                       &after));
      *read_after_delete = after != NULL;
      REQUIRE(count_of(live, &projected_plain_activity_model, plain_count));
    }
    REQUIRE(append(fact, "%s\"%s\"", index == 0u ? "" : ",", order[index].ref));
  }
  REQUIRE(append(fact, "],\"zero_checks\":["));
  for (index = 0u; index < 6u; ++index) {
    int64_t count = -1;
    REQUIRE(count_of(live, models[index].model, &count));
    REQUIRE(append(fact, "%s{\"count_after_cleanup\":%" PRId64 ",\"model\":\"%s\"}",
                   index == 0u ? "" : ",", count, models[index].name));
  }
  REQUIRE(append(fact, "]}"));
  return 1;
}

int main(void) {
  static const int64_t created_counts[6] = {2, 2, 3, 1, 1, 1};
  static char scalars[FACT_BYTES];
  static char cleanup[FACT_BYTES];
  static char plain[FACT_BYTES];
  static char interactions[FACT_BYTES];
  static char relation_as_player[FACT_BYTES];
  const char *address = getenv("TYPE_BRIDGE_PROJECTED_LIVE_ADDRESS");
  const char *database_name = getenv("TYPE_BRIDGE_PROJECTED_LIVE_DATABASE");
  const char *username = getenv("TYPEDB_USERNAME");
  const char *password = getenv("TYPEDB_PASSWORD");
  /* The harness selects the server from the SDK profile matrix. */
  const char *expected_server_version =
      getenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION");
  uint32_t http_port = required_http_port();
  type_bridge_schema_package_t *package = NULL;
  type_bridge_schema_package_t *foreign_package = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_runtime_config_v1_t runtime_config = {
      sizeof(type_bridge_runtime_config_v1_t),
      TYPE_BRIDGE_RUNTIME_CONFIG_VERSION,
      TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN,
      0u,
      {0u, 0u, 0u, 0u}};
  type_bridge_database_config_t database_config = {0};
  type_bridge_byte_view_t version = {0};
  live_t live = {NULL, NULL, NULL, NULL};
  created_t created;
  char participant[64] = {0};
  bool participant_identity = false;
  bool inherited = false;
  bool preserved = false;
  bool read_after_delete = true;
  int64_t plain_count = -1;
  size_t index;
  memset(&created, 0, sizeof(created));

  CHECK(address != NULL && address[0] != '\0');
  CHECK(expected_server_version != NULL &&
        expected_server_version[0] != '\0');
  CHECK(database_name != NULL && database_name[0] != '\0');
  CHECK(username != NULL && username[0] != '\0');
  CHECK(password != NULL);
  CHECK(http_port != 0u);
  CHECK(projected_schema_package_open(&package, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        package != NULL && live.diagnostics == NULL);
  CHECK(projected_foreign_schema_package_open(&foreign_package, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        foreign_package != NULL && live.diagnostics == NULL);
  database_config.struct_size = sizeof(database_config);
  database_config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  database_config.address = view_of(address);
  database_config.database = view_of(database_name);
  database_config.username = view_of(username);
  database_config.password = view_of(password);
  database_config.http_port = http_port;
  database_config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        runtime != NULL && live.diagnostics == NULL);
  CHECK(type_bridge_database_open(runtime, package, &database_config, NULL,
                                  &live.database, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        live.database != NULL && live.diagnostics == NULL);
  CHECK(type_bridge_database_server_version(live.database, &version) ==
            TYPE_BRIDGE_STATUS_OK &&
        text_is(version, expected_server_version));

  /* A statement of the foreign package's plan is refused on this database. */
  {
    type_bridge_plan_builder_t *foreign = NULL;
    projected_foreign_person_handle_t person;
    tb_step_t step;
    CHECK(projected_foreign_plan_open(NULL, &foreign, &live.diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_foreign_person_get(foreign, "data-ada", &person) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_foreign_person_rows(foreign, person, &step) == TYPE_BRIDGE_STATUS_OK);
    CHECK(type_bridge_database_read(live.database, foreign, &step, 1u,
                                    TYPE_BRIDGE_PLAN_STEP_ROWS, &live.rows,
                                    &live.diagnostics) != TYPE_BRIDGE_STATUS_OK &&
          live.rows == NULL && live.diagnostics != NULL);
    type_bridge_execution_diagnostics_close(&live.diagnostics);
    type_bridge_plan_builder_free(&foreign);
  }

  CHECK(projected_plan_open(NULL, &live.plan, &live.diagnostics) == TYPE_BRIDGE_STATUS_OK &&
        live.plan != NULL);
  CHECK(create_live_records(&live, &created));
  CHECK(require_counts(&live, created_counts));
  CHECK(observe_scalars(&live, &created, scalars));
  CHECK(observe_interactions(&live, &created, interactions));
  CHECK(observe_plain_activity(&live, &created, participant, sizeof(participant),
                               &participant_identity, &inherited));
  CHECK(inherited);
  CHECK(observe_container(&live, &created, &preserved));
  CHECK(cleanup_live_records(&live, &created, cleanup, &read_after_delete, &plain_count));
  CHECK(append(plain,
               "{\"count_after_delete\":%" PRId64 ",\"created\":true,\"deleted\":%s,"
               "\"inherited_relation\":\"base-activity\",\"model\":\"plain-activity\","
               "\"participant\":{\"key\":\"%s\",\"model\":\"person\"},"
               "\"read_after_create\":true,\"read_after_delete\":%s,"
               "\"ref\":\"plain-activity-ada\",\"role\":\"participant\","
               "\"role_identity_preserved\":%s}",
               plain_count, read_after_delete ? "false" : "true", participant,
               read_after_delete ? "true" : "false",
               participant_identity ? "true" : "false"));
  CHECK(append(relation_as_player,
               "{\"owner\":{\"model\":\"container\",\"ref\":\"container-event\"},"
               "\"player\":{\"model\":\"event\",\"ref\":\"event-ada\"},"
               "\"preserved\":%s,\"role\":\"item\"}",
               preserved ? "true" : "false"));

  type_bridge_rows_result_free(&live.rows);
  type_bridge_plan_builder_free(&live.plan);
  {
    iid_copy_t *iids[10] = {&created.ada, &created.dana, &created.robot,
                            &created.negative_robot, &created.interaction_robot,
                            &created.interaction_absent, &created.interaction_person,
                            &created.plain_activity, &created.event, &created.container};
    for (index = 0u; index < 10u; ++index) {
      CHECK(type_bridge_iid_close(&iids[index]->typed) == TYPE_BRIDGE_STATUS_OK);
    }
  }
  CHECK(type_bridge_database_close(&live.database, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        live.database == NULL && live.diagnostics == NULL);
  CHECK(type_bridge_runtime_close(&runtime, &live.diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        runtime == NULL && live.diagnostics == NULL);
  CHECK(type_bridge_schema_package_close(&foreign_package) ==
            TYPE_BRIDGE_STATUS_OK &&
        type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);

  printf("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\tcanonical_scalar_values\t%s\n", scalars);
  printf("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\tcleanup\t%s\n", cleanup);
  printf("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\tinherited_plain_activity_role_lifecycle\t%s\n",
         plain);
  printf("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\tinteger_key_polymorphic_optional_role\t%s\n",
         interactions);
  printf("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\trelation_as_player\t%s\n", relation_as_player);
  return 0;
}
