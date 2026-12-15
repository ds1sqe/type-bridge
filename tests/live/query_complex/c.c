/* Twelve bindings joined through step values. The runner owns schema,
 * data and database cleanup. */
#include <assert.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tb_complex/models.h>

static type_bridge_execution_diagnostics_t *diagnostics;
static type_bridge_database_t *db;
static void checked(type_bridge_status_t status, int line) {
  if (status != TYPE_BRIDGE_STATUS_OK) {
    type_bridge_execution_diagnostic_view_v1_t error;
    fprintf(stderr, "C query line %d: status %d\n", line, (int)status);
    if (diagnostics && type_bridge_execution_diagnostics_get_v1(
                           diagnostics, 0, &error) == TYPE_BRIDGE_STATUS_OK)
      fprintf(stderr, "%.*s: %.*s\n", (int)error.code.length, error.code.data,
              (int)error.message.length, error.message.data);
    exit(1);
  }
}
#define OK(call) checked((call), __LINE__)
static type_bridge_byte_view_t view(const char *text) {
  type_bridge_byte_view_t value = {(const uint8_t *)text, strlen(text)};
  return value;
}
static tb_string_t text(const char *value) { return tb_string(view(value)); }

static const uint32_t ascending[] = {TYPE_BRIDGE_PLAN_STEP_ASCENDING,
                                     TYPE_BRIDGE_PLAN_STEP_ASCENDING};
static const uint32_t count_reducer = TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT;
static const uint32_t no_value = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;

static type_bridge_rows_result_t *fire(type_bridge_plan_builder_t *p,
                                       const tb_step_t *steps, size_t count,
                                       uint32_t result) {
  type_bridge_rows_result_t *rows = NULL;
  OK(type_bridge_database_read(db, p, steps, count, result, &rows, &diagnostics));
  return rows;
}
static size_t row_count(const type_bridge_rows_result_t *rows) {
  size_t count = 0;
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  return count;
}
/* The one integer cell of a COUNT answer. */
static uint64_t read_count(type_bridge_plan_builder_t *p, const tb_step_t *steps,
                           size_t count) {
  type_bridge_rows_result_t *rows = fire(p, steps, count, TYPE_BRIDGE_PLAN_STEP_COUNT);
  int64_t value = 0;
  OK(type_bridge_rows_result_integer_64(rows, 0, 0, &value, &diagnostics));
  type_bridge_rows_result_free(&rows);
  return (uint64_t)value;
}
static bool read_exists(type_bridge_plan_builder_t *p, const tb_step_t *steps,
                        size_t count) {
  type_bridge_rows_result_t *rows = fire(p, steps, count, TYPE_BRIDGE_PLAN_STEP_EXISTS);
  bool value = false;
  OK(type_bridge_rows_result_bool(rows, 0, 0, &value, &diagnostics));
  type_bridge_rows_result_free(&rows);
  return value;
}
/* A page and its total, staged in one read transaction. */
static void read_page_and_total(type_bridge_plan_builder_t *p, const tb_step_t *page,
                                size_t page_count, const tb_step_t *total,
                                size_t total_count, type_bridge_rows_result_t **rows,
                                uint64_t *out_total) {
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged_page = NULL, *staged_total = NULL;
  type_bridge_rows_result_t *counted = NULL;
  int64_t value = 0;
  OK(type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_READ, &transaction,
                                      &diagnostics));
  OK(type_bridge_staged_transaction_stage_step(transaction, p, page, page_count,
                                               TYPE_BRIDGE_PLAN_STEP_ROWS,
                                               &staged_page, &diagnostics));
  OK(type_bridge_staged_transaction_stage_step(transaction, p, total, total_count,
                                               TYPE_BRIDGE_PLAN_STEP_COUNT,
                                               &staged_total, &diagnostics));
  OK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
  OK(type_bridge_staged_step_rows(staged_page, rows, &diagnostics));
  OK(type_bridge_staged_step_rows(staged_total, &counted, &diagnostics));
  OK(type_bridge_rows_result_integer_64(counted, 0, 0, &value, &diagnostics));
  *out_total = (uint64_t)value;
  type_bridge_rows_result_free(&counted);
  type_bridge_staged_step_free(&staged_page);
  type_bridge_staged_step_free(&staged_total);
  type_bridge_staged_transaction_close(&transaction);
}

/* A person or party view holds an employee or a person. */
#define FAMILY_IDENTIFIER(v)                                                   \
  ((v)->kind == tb_complex_employee_model.ordinal ? (v)->value.employee.identifier \
                                                  : (v)->value.person.identifier)
static const char *party_identifier(const type_bridge_rows_result_t *rows, size_t row) {
  const tb_complex_party_plan_view_t *party = NULL;
  OK(tb_complex_party_at(rows, row, 0, &party, &diagnostics));
  return FAMILY_IDENTIFIER(party);
}
static const char *association_identifier(const type_bridge_rows_result_t *rows,
                                          size_t row) {
  const tb_complex_association_plan_view_t *association = NULL;
  OK(tb_complex_association_at(rows, row, 0, &association, &diagnostics));
  return association->value.friendship.identifier;
}
static const char *friendship_player_identifier(const type_bridge_rows_result_t *rows,
                                                size_t row) {
  const tb_complex_friendship_plan_view_t *friendship = NULL;
  OK(tb_complex_friendship_at(rows, row, 0, &friendship, &diagnostics));
  assert(friendship->participant_count == 1);
  return FAMILY_IDENTIFIER(friendship->participant);
}
static const char *relay_player_identifier(const type_bridge_rows_result_t *rows,
                                           size_t row) {
  const tb_complex_relay_plan_view_t *relay = NULL;
  OK(tb_complex_relay_at(rows, row, 0, &relay, &diagnostics));
  assert(relay->edge_count == 1);
  return relay->edge->identifier;
}
static bool listed(const char *identifier, char *const *expected, size_t count) {
  for (size_t i = 0; i < count; ++i)
    if (strcmp(identifier, expected[i]) == 0) return true;
  return false;
}

/* An abstract entity and an abstract relation read their subtypes, as
 * roots, as role players and as group keys. The generated header omits
 * <m>_exact for an abstract model: an abstract exact read does not
 * compile. */
#define ABSTRACT_CASE(MODEL, EDGE, ROLE, ROOT_ID, NESTED_ID)                                    \
  static void abstract_##MODEL(char *const *expected, uint64_t size, uint64_t limit) {         \
    type_bridge_plan_builder_t *p = NULL;                                                       \
    type_bridge_rows_result_t *rows = NULL;                                                     \
    tb_complex_##MODEL##_handle_t all, one;                                                     \
    tb_complex_##EDGE##_handle_t edge;                                                          \
    tb_step_t of, sorted, page, step;                                                           \
    uint32_t key;                                                                               \
    uint64_t total = 0;                                                                         \
    OK(tb_complex_plan_open(NULL, &p, &diagnostics));                                           \
    OK(tb_complex_##MODEL##_all(p, &all));                                                      \
    OK(tb_complex_##MODEL##_rows(p, all, &of));                                                 \
    OK(type_bridge_plan_string_step_value(p, tb_complex_##MODEL##_plan_identifier(p, all),      \
                                          &key));                                               \
    OK(type_bridge_plan_step_sort(p, of, &key, ascending, 1, &sorted));                         \
    OK(type_bridge_plan_step_limit(p, sorted, limit, &page));                                   \
    rows = fire(p, &page, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);                                       \
    assert(row_count(rows) == size);                                                            \
    for (size_t i = 0; i < size; ++i) assert(strcmp(ROOT_ID(rows, i), expected[i]) == 0);     \
    type_bridge_rows_result_free(&rows);                                                        \
    rows = fire(p, &sorted, 1, TYPE_BRIDGE_PLAN_STEP_FIRST);                                    \
    assert(strcmp(ROOT_ID(rows, 0), expected[0]) == 0);                                         \
    type_bridge_rows_result_free(&rows);                                                        \
    OK(tb_complex_##MODEL##_get(p, expected[0], &one));                                         \
    OK(tb_complex_##MODEL##_rows(p, one, &step));                                               \
    rows = fire(p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ONE);                                        \
    assert(strcmp(ROOT_ID(rows, 0), expected[0]) == 0);                                         \
    type_bridge_rows_result_free(&rows);                                                        \
    assert(read_count(p, &of, 1) == size);                                                      \
    assert(read_exists(p, &of, 1));                                                             \
    read_page_and_total(p, &page, 1, &of, 1, &rows, &total);                                    \
    assert(row_count(rows) == size && total == size);                                           \
    type_bridge_rows_result_free(&rows);                                                        \
    OK(type_bridge_plan_step_reduce(p, of, &key, 1, &count_reducer, &no_value, 1, &step));      \
    rows = fire(p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);                                       \
    assert(row_count(rows) == size);                                                            \
    for (size_t i = 0; i < size; ++i) {                                                         \
      const char *group = NULL;                                                                 \
      int64_t members = 0;                                                                      \
      OK(type_bridge_rows_result_string(rows, i, 0, &group, &diagnostics));                     \
      OK(type_bridge_rows_result_integer_64(rows, i, 1, &members, &diagnostics));               \
      assert(listed(group, expected, size) && members == 1);                                    \
    }                                                                                           \
    type_bridge_rows_result_free(&rows);                                                        \
    OK(tb_complex_##EDGE##_all(p, &edge));                                                      \
    OK(tb_complex_##EDGE##_where(                                                               \
        p, &edge,                                                                               \
        tb_complex_##EDGE##_links_##ROLE(p, edge,                                               \
                                         (tb_complex_##EDGE##_plan_##ROLE##_player_t){          \
                                             .MODEL = all})));                                  \
    OK(tb_complex_##EDGE##_rows(p, edge, &of));                                                 \
    assert(read_count(p, &of, 1) == size);                                                      \
    OK(type_bridge_plan_step_limit(p, of, limit, &step));                                       \
    rows = fire(p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);                                       \
    assert(row_count(rows) == size);                                                            \
    for (size_t i = 0; i < size; ++i) assert(listed(NESTED_ID(rows, i), expected, size));     \
    type_bridge_rows_result_free(&rows);                                                        \
    /* Group the selected relations by their abstract player model. */                          \
    uint32_t player_value;                                                                      \
    OK(type_bridge_plan_step_thing_value(p, all.binding, &player_value));                       \
    OK(type_bridge_plan_step_reduce(p, of, &player_value, 1, &count_reducer, &no_value, 1, &step));\
    rows = fire(p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);                                       \
    assert(row_count(rows) == size);                                                            \
    for (size_t i = 0; i < size; ++i) {                                                         \
      int64_t members = 0;                                                                      \
      OK(type_bridge_rows_result_integer_64(rows, i, 1, &members, &diagnostics));               \
      assert(listed(ROOT_ID(rows, i), expected, size) && members == 1);                         \
    }                                                                                           \
    type_bridge_rows_result_free(&rows);                                                        \
    /* Put the role condition on the collected player to retain every edge. */                  \
    tb_complex_##MODEL##_handle_t player;                                                       \
    tb_complex_##EDGE##_handle_t relations;                                                     \
    OK(tb_complex_##EDGE##_all(p, &relations));                                                 \
    OK(tb_complex_##MODEL##_all(p, &player));                                                   \
    OK(tb_complex_##MODEL##_where(                                                              \
        p, &player, tb_complex_##EDGE##_links_##ROLE(                                           \
            p, relations, (tb_complex_##EDGE##_plan_##ROLE##_player_t){.MODEL = player})));     \
    const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL,                               \
                              TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};                            \
    const uint32_t columns[] = {relations.binding, player.binding};                             \
    OK(type_bridge_plan_step_select(p, kinds, columns, 2, &step));                              \
    OK(type_bridge_plan_step_limit(p, step, size + 1, &page));                                  \
    read_page_and_total(p, &page, 1, &step, 1, &rows, &total);                                  \
    assert(row_count(rows) == size && total == size);                                           \
    for (size_t i = 0; i < size; ++i) {                                                         \
      size_t members = 0;                                                                       \
      OK(type_bridge_rows_result_collect_count(rows, i, 1, &members, &diagnostics));            \
      assert(members == 1);                                                                     \
    }                                                                                           \
    type_bridge_rows_result_free(&rows);                                                        \
    type_bridge_plan_builder_free(&p);                                                          \
  }
ABSTRACT_CASE(party, friendship, participant, party_identifier,
              friendship_player_identifier)
ABSTRACT_CASE(association, relay, edge, association_identifier, relay_player_identifier)

static int compare_text(const void *left, const void *right) {
  return strcmp(*(char *const *)left, *(char *const *)right);
}

/* The join of step_queries.ts at `width`: the steps that match the
 * employment and each joined relation, in order. A statement fires them,
 * then its last step. */
typedef struct join {
  tb_complex_person_handle_t person;
  tb_complex_employment_handle_t employment;
  tb_step_t steps[8];
  size_t count;
} join_t;
static void step_join(type_bridge_plan_builder_t *p, unsigned width, join_t *join) {
  tb_complex_person_handle_t person;
  tb_complex_employment_handle_t employment;
  tb_complex_company_handle_t company;
  tb_complex_membership_handle_t membership;
  tb_complex_department_handle_t department;
  tb_complex_located_handle_t located;
  tb_complex_office_handle_t office;
  tb_complex_company_office_handle_t company_office;
  tb_complex_project_handle_t project;
  tb_complex_assignment_handle_t assignment;
  tb_complex_task_handle_t task;
  tb_complex_project_task_handle_t project_task;
  join->count = 0;
  OK(tb_complex_person_all(p, &person));
  tb_cond_t identifier[] = {
      tb_string_starts_with(tb_complex_person_plan_identifier(p, person), text("P")),
      tb_string_starts_with(tb_complex_person_plan_identifier(p, person), text("W")),
  };
  tb_cond_t person_conditions[] = {
      tb_string_eq(tb_complex_person_plan_tag(p, person), text("a")),
      tb_string_eq(tb_complex_person_plan_tag(p, person), text("z")),
      tb_integer_64_ge(tb_complex_person_plan_score(p, person), tb_integer_64(20)),
      type_bridge_plan_step_any(p, identifier, 2),
  };
  OK(tb_complex_person_where(p, &person, type_bridge_plan_step_all(p, person_conditions, 4)));
  OK(tb_complex_employment_all(p, &employment));
  /* No generated wrapper tests a field's presence: the generic has takes
   * the field's id (note is employment's field 0). */
  tb_cond_t employment_conditions[] = {
      tb_complex_employment_links_worker(
          p, employment, (tb_complex_employment_plan_worker_player_t){.person = person}),
      type_bridge_plan_step_has(p, employment.binding,
                                type_bridge_plan_builder_model_field(
                                    p, employment.model_ordinal, 0u),
                                1u),
      type_bridge_plan_step_not(
          p, tb_string_starts_with(tb_complex_employment_plan_note(p, employment),
                                   text("cross-"))),
  };
  OK(tb_complex_employment_where(p, &employment,
                                 type_bridge_plan_step_all(p, employment_conditions, 3)));
  if (width >= 4) {
    OK(tb_complex_company_all(p, &company));
    OK(tb_complex_company_where(
        p, &company,
        tb_string_starts_with(tb_complex_company_plan_identifier(p, company), text("C"))));
    OK(tb_complex_employment_where(p, &employment,
                                   tb_complex_employment_links_employer(p, employment, company)));
  }
  OK(tb_complex_employment_rows(p, employment, &join->steps[join->count++]));
  if (width >= 4) {
    OK(tb_complex_membership_all(p, &membership));
    OK(tb_complex_membership_where(
        p, &membership,
        tb_complex_membership_links_member(
            p, membership, (tb_complex_membership_plan_member_player_t){.person = person})));
    if (width >= 6) {
      OK(tb_complex_department_all(p, &department));
      OK(tb_complex_department_where(
          p, &department,
          type_bridge_plan_step_not(
              p, tb_bool_eq(tb_complex_department_plan_blocked(p, department), tb_bool(1)))));
      OK(tb_complex_membership_where(
          p, &membership, tb_complex_membership_links_department(p, membership, department)));
      OK(tb_complex_located_all(p, &located));
      OK(tb_complex_located_where(
          p, &located, tb_complex_located_links_department(p, located, department)));
      if (width >= 8) {
        OK(tb_complex_office_all(p, &office));
        OK(tb_complex_office_where(
            p, &office,
            tb_string_contains(tb_complex_office_plan_site(p, office), text("north"))));
        OK(tb_complex_located_where(p, &located,
                                    tb_complex_located_links_office(p, located, office)));
        OK(tb_complex_company_office_all(p, &company_office));
        tb_cond_t ends[] = {
            tb_complex_company_office_links_company(p, company_office, company),
            tb_complex_company_office_links_office(p, company_office, office),
        };
        OK(tb_complex_company_office_where(p, &company_office,
                                           type_bridge_plan_step_all(p, ends, 2)));
        OK(tb_complex_company_office_rows(p, company_office, &join->steps[join->count++]));
      }
      OK(tb_complex_located_rows(p, located, &join->steps[join->count++]));
    }
    OK(tb_complex_membership_rows(p, membership, &join->steps[join->count++]));
  }
  if (width >= 10) {
    OK(tb_complex_project_all(p, &project));
    OK(tb_complex_project_where(
        p, &project,
        tb_integer_64_ge(tb_complex_project_plan_priority(p, project), tb_integer_64(1))));
    OK(tb_complex_assignment_all(p, &assignment));
    tb_cond_t ends[] = {
        tb_complex_assignment_links_worker(
            p, assignment, (tb_complex_assignment_plan_worker_player_t){.person = person}),
        tb_complex_assignment_links_project(p, assignment, project),
    };
    OK(tb_complex_assignment_where(p, &assignment, type_bridge_plan_step_all(p, ends, 2)));
    OK(tb_complex_assignment_rows(p, assignment, &join->steps[join->count++]));
    OK(tb_complex_person_where(p, &person,
                               tb_integer_64_ge(tb_complex_person_plan_score(p, person),
                                                tb_complex_project_plan_priority(p, project))));
    if (width >= 12) {
      OK(tb_complex_task_all(p, &task));
      tb_cond_t open_or_named[] = {
          tb_bool_eq(tb_complex_task_plan_done(p, task), tb_bool(0)),
          tb_string_starts_with(tb_complex_task_plan_identifier(p, task), text("T0008")),
      };
      OK(tb_complex_task_where(p, &task, type_bridge_plan_step_any(p, open_or_named, 2)));
      OK(tb_complex_project_task_all(p, &project_task));
      tb_cond_t task_ends[] = {
          tb_complex_project_task_links_project(p, project_task, project),
          tb_complex_project_task_links_task(p, project_task, task),
      };
      OK(tb_complex_project_task_where(p, &project_task,
                                       type_bridge_plan_step_all(p, task_ends, 2)));
      OK(tb_complex_project_task_rows(p, project_task, &join->steps[join->count++]));
    }
  }
  join->person = person;
  join->employment = employment;
}
/* The join's steps, then `last`. */
static size_t joined(const join_t *join, tb_step_t last, tb_step_t *steps) {
  memcpy(steps, join->steps, join->count * sizeof(*steps));
  steps[join->count] = last;
  return join->count + 1;
}

static void print_tuple(const type_bridge_rows_result_t *rows, size_t row) {
  const tb_complex_person_plan_view_t *person = NULL;
  const tb_complex_employment_plan_view_t *employment = NULL;
  OK(tb_complex_person_at(rows, row, 0, &person, &diagnostics));
  OK(tb_complex_employment_at(rows, row, 1, &employment, &diagnostics));
  printf("[\"%s\",\"%s\"]", FAMILY_IDENTIFIER(person), employment->note);
}
static bool same_tuple(const type_bridge_rows_result_t *left, size_t left_row,
                       const type_bridge_rows_result_t *right, size_t right_row) {
  const tb_complex_person_plan_view_t *a = NULL, *b = NULL;
  const tb_complex_employment_plan_view_t *c = NULL, *d = NULL;
  OK(tb_complex_person_at(left, left_row, 0, &a, &diagnostics));
  OK(tb_complex_person_at(right, right_row, 0, &b, &diagnostics));
  OK(tb_complex_employment_at(left, left_row, 1, &c, &diagnostics));
  OK(tb_complex_employment_at(right, right_row, 1, &d, &diagnostics));
  return strcmp(FAMILY_IDENTIFIER(a), FAMILY_IDENTIFIER(b)) == 0 &&
         strcmp(c->note, d->note) == 0;
}

int main(void) {
  const char *width_env = getenv("TYPE_BRIDGE_COMPLEX_WIDTH");
  unsigned width = width_env ? (unsigned)strtoul(width_env, NULL, 10) : 12u;
  uint64_t size = strtoull(getenv("TYPE_BRIDGE_COMPLEX_SIZE"), NULL, 10);
  uint64_t model_count = strtoull(getenv("TYPE_BRIDGE_COMPLEX_MODEL_COUNT"), NULL, 10);
  uint64_t limit = model_count + 1;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_runtime_config_v1_t runtime_config = {0};
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION;
  runtime_config.worker_threads = 2;
  OK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  OK(tb_complex_schema_package_open(&package, &diagnostics));
  type_bridge_database_config_t config = {0};
  config.struct_size = sizeof(config);
  config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  config.address = view(getenv("TYPEDB_ADDRESS"));
  config.database = view(getenv("TYPE_BRIDGE_COMPLEX_DATABASE"));
  config.username = view("admin");
  config.password = view("password");
  config.http_port = (uint32_t)strtoul(getenv("TYPEDB_HTTP_PORT"), NULL, 10);
  OK(type_bridge_database_open(runtime, package, &config, NULL, &db, &diagnostics));
  const char *raw = getenv("TYPE_BRIDGE_COMPLEX_RAW_QUERY");
  if (raw) {
    type_bridge_raw_result_t *answer = NULL;
    type_bridge_diagnostics_t *raw_diagnostics = NULL;
    type_bridge_status_t status = type_bridge_database_execute_query(
        db, view(raw), TYPE_BRIDGE_TRANSACTION_READ, &answer, &raw_diagnostics);
    type_bridge_byte_view_t json;
    if (status != TYPE_BRIDGE_STATUS_OK) {
      if (raw_diagnostics &&
          type_bridge_diagnostics_json(raw_diagnostics, &json) == TYPE_BRIDGE_STATUS_OK)
        fprintf(stderr, "%.*s\n", (int)json.length, json.data);
      return 1;
    }
    OK(type_bridge_raw_result_json(answer, &json));
    printf("%.*s\n", (int)json.length, json.data);
    OK(type_bridge_raw_result_close(&answer));
    OK(type_bridge_diagnostics_close(&raw_diagnostics));
    OK(type_bridge_database_close(&db, &diagnostics));
    OK(type_bridge_schema_package_close(&package));
    OK(type_bridge_runtime_close(&runtime, &diagnostics));
    return 0;
  }
  if (!width_env) {
    const char *listed_ids = getenv("TYPE_BRIDGE_COMPLEX_MODEL_IDS");
    char *ids = malloc(strlen(listed_ids) + 1);
    char **parties = calloc(model_count, sizeof(*parties));
    char **associations = calloc(model_count, sizeof(*associations));
    assert(ids && parties && associations);
    strcpy(ids, listed_ids);
    char *cursor = ids;
    for (uint64_t i = 0; i < model_count; ++i) {
      char *comma = strchr(cursor, ',');
      parties[i] = cursor;
      if (comma) {
        *comma = '\0';
        cursor = comma + 1;
      }
      associations[i] = malloc(24);
      assert(associations[i]);
      snprintf(associations[i], 24, "F%04" PRIu64, i + 1);
    }
    qsort(parties, model_count, sizeof(*parties), compare_text);
    abstract_party(parties, model_count, limit);
    abstract_association(associations, model_count, limit);
    for (uint64_t i = 0; i < model_count; ++i) free(associations[i]);
    free(associations);
    free(parties);
    free(ids);
  }

  type_bridge_plan_builder_t *p = NULL;
  join_t join;
  tb_step_t steps[9], of, tuples, sorted, step;
  uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL};
  uint32_t columns[2], keys[2];
  OK(tb_complex_plan_open(NULL, &p, &diagnostics));
  step_join(p, width, &join);
  columns[0] = join.person.binding;
  columns[1] = join.employment.binding;
  OK(type_bridge_plan_string_step_value(p, tb_complex_person_plan_identifier(p, join.person),
                                        &keys[0]));
  OK(type_bridge_plan_string_step_value(p, tb_complex_employment_plan_note(p, join.employment),
                                        &keys[1]));
  OK(type_bridge_plan_step_select(p, kinds, columns, 2, &tuples));
  OK(type_bridge_plan_step_sort(p, tuples, keys, ascending, 2, &tuples));
  OK(type_bridge_plan_step_limit(p, tuples, limit, &step));
  type_bridge_rows_result_t *rows = fire(p, steps, joined(&join, step, steps),
                                         TYPE_BRIDGE_PLAN_STEP_ROWS);
  size_t count = row_count(rows);
  type_bridge_rows_result_t *first =
      fire(p, steps, joined(&join, tuples, steps), TYPE_BRIDGE_PLAN_STEP_FIRST);
  OK(type_bridge_plan_step_offset(p, tuples, 1, &step));
  OK(type_bridge_plan_step_limit(p, step, 1, &step));
  type_bridge_rows_result_t *offset =
      fire(p, steps, joined(&join, step, steps), TYPE_BRIDGE_PLAN_STEP_ROWS);
  assert(row_count(offset) == (count > 1 ? 1u : 0u));
  if (count > 1) assert(same_tuple(offset, 0, rows, 1));
  type_bridge_rows_result_free(&offset);

  /* The persons' page and their total, in one read transaction. */
  tb_step_t total_steps[9];
  type_bridge_rows_result_t *page = NULL;
  uint64_t total = 0;
  OK(tb_complex_person_rows(p, join.person, &of));
  OK(type_bridge_plan_step_sort(p, of, keys, ascending, 1, &sorted));
  OK(type_bridge_plan_step_offset(p, sorted, 1, &step));
  OK(type_bridge_plan_step_limit(p, step, 1, &step));
  size_t page_length = joined(&join, step, steps);
  read_page_and_total(p, steps, page_length, total_steps, joined(&join, of, total_steps),
                      &page, &total);
  assert(total == count);
  assert(row_count(page) == (count > 1 ? 1u : 0u));

  OK(type_bridge_plan_step_reduce(p, of, keys, 1, &count_reducer, &no_value, 1, &step));
  type_bridge_rows_result_t *groups =
      fire(p, steps, joined(&join, step, steps), TYPE_BRIDGE_PLAN_STEP_ROWS);
  assert(row_count(groups) == count);

  type_bridge_plan_builder_t *abstract_plan = NULL;
  tb_complex_party_handle_t party;
  OK(tb_complex_plan_open(NULL, &abstract_plan, &diagnostics));
  OK(tb_complex_party_all(abstract_plan, &party));
  OK(tb_complex_party_rows(abstract_plan, party, &step));
  type_bridge_rows_result_t *abstract_rows =
      fire(abstract_plan, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);
  size_t abstract_count = row_count(abstract_rows);
  assert(read_count(abstract_plan, &step, 1) == abstract_count);
  type_bridge_rows_result_free(&abstract_rows);
  tb_cond_t tags[] = {
      tb_string_eq(tb_complex_party_plan_tag(abstract_plan, party), text("a")),
      tb_string_eq(tb_complex_party_plan_tag(abstract_plan, party), text("z")),
  };
  OK(tb_complex_party_where(abstract_plan, &party, type_bridge_plan_step_all(abstract_plan, tags, 2)));
  OK(tb_complex_party_rows(abstract_plan, party, &step));
  uint64_t tagged_count = read_count(abstract_plan, &step, 1);
  type_bridge_rows_result_t *tagged = fire(abstract_plan, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS);
  assert(row_count(tagged) == tagged_count);
  type_bridge_rows_result_free(&tagged);
  assert(read_exists(abstract_plan, &step, 1) == (tagged_count != 0u));
  OK(tb_complex_party_where(
      abstract_plan, &party,
      tb_string_eq(tb_complex_party_plan_identifier(abstract_plan, party), text("P0002"))));
  OK(tb_complex_party_rows(abstract_plan, party, &step));
  type_bridge_rows_result_t *first_tagged =
      fire(abstract_plan, &step, 1, TYPE_BRIDGE_PLAN_STEP_FIRST);
  assert((row_count(first_tagged) != 0u) == (size >= 2u));
  type_bridge_rows_result_free(&first_tagged);
  type_bridge_plan_builder_free(&abstract_plan);

  /* Each matching person contributes one tuple in this fixture. */
  const size_t root_count = joined(&join, of, steps);
  const uint64_t distinct = read_count(p, steps, root_count);
  const bool exists = read_exists(p, steps, root_count);

  printf("{\"rows\":[");
  for (size_t i = 0; i < count; ++i) {
    if (i) putchar(',');
    print_tuple(rows, i);
  }
  printf("],\"first\":");
  if (row_count(first))
    print_tuple(first, 0);
  else
    printf("null");
  printf(",\"count\":%" PRIu64 ",\"exists\":%s", distinct, exists ? "true" : "false");
  printf(",\"page_id\":");
  if (row_count(page)) {
    const tb_complex_person_plan_view_t *person = NULL;
    OK(tb_complex_person_at(page, 0, 0, &person, &diagnostics));
    printf("\"%s\"", FAMILY_IDENTIFIER(person));
  } else
    printf("null");
  printf(",\"groups\":[");
  for (size_t i = 0; i < row_count(groups); ++i) {
    const char *identifier = NULL;
    int64_t members = 0;
    OK(type_bridge_rows_result_string(groups, i, 0, &identifier, &diagnostics));
    OK(type_bridge_rows_result_integer_64(groups, i, 1, &members, &diagnostics));
    printf("%s[\"%s\",%" PRId64 "]", i ? "," : "", identifier, members);
  }
  printf("],\"abstract_count\":%zu,\"tagged_count\":%" PRIu64 "}\n", abstract_count,
         tagged_count);
  type_bridge_rows_result_free(&groups);
  type_bridge_rows_result_free(&page);
  type_bridge_rows_result_free(&first);
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  OK(type_bridge_database_close(&db, &diagnostics));
  OK(type_bridge_schema_package_close(&package));
  OK(type_bridge_runtime_close(&runtime, &diagnostics));
  return 0;
}
