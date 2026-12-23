/* A generated C consumer of inherited handles and concrete row views. */
#include <tree/models.h>
#include "step_checks.h"

#define READ(end)                                                                                      \
  (direct ? type_bridge_database_read(database, p, &step, 1u, end, &rows, &diagnostics)                \
          : type_bridge_proxy_connection_read(proxy, p, &step, 1u, end, &rows, &diagnostics))
#define WRITE(steps, n, end)                                                                           \
  (direct ? type_bridge_database_write(database, p, steps, n, end, &rows, &diagnostics)                \
          : type_bridge_proxy_connection_write(proxy, p, steps, n, end, &rows, &diagnostics))

/* Each 12.2d regression runs in its own database, on both transports. */
static int core_regression(const char *scenario, type_bridge_database_t *database,
                           type_bridge_proxy_connection_t *proxy, type_bridge_plan_builder_t *p) {
  int failed = 1;
  const bool direct = database != NULL;
  tb_step_t step;
  size_t count;
  int64_t number;
  tree_person_handle_t person;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  if (strcmp(scenario, "get") == 0) {
    CHECK(tree_person_get(p, "L", &person));
    CHECK(tree_person_rows(p, person, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    if (count != 1) fprintf(stderr, "parent get returned %zu rows for key L\n", count);
    EXPECT(count == 1);
    const tree_person_plan_view_t *result;
    CHECK(tree_person_at(rows, 0, 0, &result, &diagnostics));
    EXPECT(result->kind == tree_lead_model.ordinal && strcmp(result->value.lead.code, "L") == 0);
    failed = 0;
    goto cleanup;
  }

  CHECK(tree_person_all(p, &person));
  CHECK(tree_person_rows(p, person, &step));
  if (strcmp(scenario, "sort_binds_its_key") == 0) {
    /* A sort binds its key as TypeQL's `has`: of P, S and L only L has a
       score, so only L is a row after the sort. */
    uint32_t key, direction = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
    CHECK(type_bridge_plan_integer_64_step_value(p, tree_person_plan_score(p, person), &key));
    CHECK(type_bridge_plan_step_sort(p, step, &key, &direction, 1, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    if (count != 1) fprintf(stderr, "sort returned %zu rows, expected L alone\n", count);
    EXPECT(count == 1);
    const tree_person_plan_view_t *value;
    CHECK(tree_person_at(rows, 0, 0, &value, &diagnostics));
    EXPECT(value->kind == tree_lead_model.ordinal && strcmp(value->value.lead.code, "L") == 0);
  } else if (strcmp(scenario, "list_sort") == 0) {
    uint32_t key, direction = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
    CHECK(type_bridge_plan_string_step_value(p, tree_person_plan_tag(p, person), &key));
    CHECK(type_bridge_plan_step_sort(p, step, &key, &direction, 1, &step));
    /* A multi-valued sort key binds one row per value, as `match $p isa
       person, has tag $t; sort $t;` does: L by "a" and by "b", then S by
       "second"; P has no tag, so it is not a row. */
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    if (count != 3) fprintf(stderr, "sort returned %zu rows, expected one per tag\n", count);
    EXPECT(count == 3);
    const uint32_t sorted[] = {tree_lead_model.ordinal, tree_lead_model.ordinal,
                               tree_staff_model.ordinal};
    for (size_t i = 0; i < count; ++i) {
      const tree_person_plan_view_t *value;
      CHECK(tree_person_at(rows, i, 0, &value, &diagnostics));
      EXPECT(value->kind == sorted[i]);
    }
  } else if (strcmp(scenario, "window_reduce") == 0) {
    uint32_t reducer = TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT, value = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
    CHECK(type_bridge_plan_step_limit(p, step, 2, &step));
    CHECK(type_bridge_plan_step_reduce(p, step, NULL, 0, &reducer, &value, 1, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
    EXPECT(number == 2);
  } else if (strcmp(scenario, "one") == 0) {
    EXPECT(READ(TYPE_BRIDGE_PLAN_STEP_ONE) != TYPE_BRIDGE_STATUS_OK);
    if (!has_code(diagnostics, "query_model_exactly_one")) report(diagnostics);
    EXPECT(has_code(diagnostics, "query_model_exactly_one"));
  } else if (strcmp(scenario, "zero_one") == 0) {
    CHECK(tree_person_get(p, "missing", &person));
    CHECK(tree_person_rows(p, person, &step));
    type_bridge_status_t status = READ(TYPE_BRIDGE_PLAN_STEP_ONE);
    if (!has_code(diagnostics, "query_model_exactly_one")) report(diagnostics);
    EXPECT(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && rows == NULL &&
           has_code(diagnostics, "query_model_exactly_one"));
  } else if (strcmp(scenario, "delete_rows") == 0) {
    tree_ticket_handle_t ticket;
    const tree_ticket_plan_view_t *deleted;
    CHECK(tree_ticket_all(p, &ticket));
    CHECK(tree_ticket_where(p, &ticket,
                            tb_string_eq(tree_ticket_plan_code(p, ticket), tb_string(view("taken")))));
    CHECK(tree_ticket_delete(p, ticket, &step));
    CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 1);
    CHECK(tree_ticket_at(rows, 0, 0, &deleted, &diagnostics));
    EXPECT(deleted->deleted && strcmp(deleted->code, "taken") == 0);
    type_bridge_rows_result_free(&rows);
    CHECK(tree_ticket_rows(p, ticket, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_COUNT));
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
    EXPECT(number == 0);
  } else if (strcmp(scenario, "optional_column") == 0 || strcmp(scenario, "many_column") == 0) {
    const bool many = strcmp(scenario, "many_column") == 0;
    uint32_t ids[2] = {person.binding, 0};
    const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE};
    if (many)
      CHECK(type_bridge_plan_string_step_value(p, tree_person_plan_tag(p, person), &ids[1]));
    else
      CHECK(type_bridge_plan_integer_64_step_value(p, tree_person_plan_score(p, person), &ids[1]));
    CHECK(type_bridge_plan_step_select(p, kinds, ids, 2, &step));
    if (many) {
      /* A multi-valued column binds one row per value in its `try`, as
         `match $p isa person; try { $p has tag $t; }; select $p, $t;`
         does: P without a tag is one row with the cell absent, S with
         "second" one row, and L with "a" and "b" two rows. */
      CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
      CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
      if (count != 4) fprintf(stderr, "tag column returned %zu rows, expected one per tag and P\n", count);
      EXPECT(count == 4);
      unsigned seen = 0;
      for (size_t i = 0; i < count; ++i) {
        bool absent;
        const char *tag = NULL;
        const tree_person_plan_view_t *model;
        CHECK(tree_person_at(rows, i, 0, &model, &diagnostics));
        CHECK(type_bridge_rows_result_absent(rows, i, 1, &absent, &diagnostics));
        if (model->kind == tree_person_model.ordinal) {
          EXPECT(absent);
          seen |= 1;
          continue;
        }
        EXPECT(!absent);
        CHECK(type_bridge_rows_result_string(rows, i, 1, &tag, &diagnostics));
        unsigned bit = model->kind == tree_staff_model.ordinal && strcmp(tag, "second") == 0 ? 2u
                       : model->kind == tree_lead_model.ordinal && strcmp(tag, "a") == 0    ? 4u
                       : model->kind == tree_lead_model.ordinal && strcmp(tag, "b") == 0    ? 8u
                                                                                             : 0u;
        EXPECT(bit != 0 && (seen & bit) == 0);
        seen |= bit;
      }
      EXPECT(seen == 15);
    } else {
      CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
      CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
      if (count != 3) fprintf(stderr, "optional score column returned %zu rows for three persons\n", count);
      EXPECT(count == 3);
      unsigned seen = 0;
      for (size_t i = 0; i < count; ++i) {
        bool absent;
        const tree_person_plan_view_t *model;
        CHECK(tree_person_at(rows, i, 0, &model, &diagnostics));
        CHECK(type_bridge_rows_result_absent(rows, i, 1, &absent, &diagnostics));
        if (model->kind == tree_lead_model.ordinal) {
          EXPECT(!absent);
          CHECK(type_bridge_rows_result_integer_64(rows, i, 1, &number, &diagnostics));
          EXPECT(number == 3);
          seen |= 1;
        } else {
          EXPECT(absent);
          seen |= model->kind == tree_staff_model.ordinal ? 2u :
                  model->kind == tree_person_model.ordinal ? 4u : 0u;
        }
      }
      EXPECT(seen == 7);
      type_bridge_rows_result_free(&rows);

      bool absent;
      CHECK(tree_person_get(p, "P", &person));
      CHECK(type_bridge_plan_integer_64_step_value(p, tree_person_plan_score(p, person), &ids[1]));
      CHECK(type_bridge_plan_step_select(p, &kinds[1], &ids[1], 1, &step));
      CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
      CHECK(type_bridge_rows_result_absent(rows, 0, 0, &absent, &diagnostics));
      EXPECT(absent);
    }
  } else if (strcmp(scenario, "abstract_write") == 0) {
    tree_party_handle_t party;
    const tree_party_plan_view_t *family;
    CHECK(tree_party_all(p, &party));
    CHECK(tree_party_where(p, &party,
                           tb_string_eq(tree_party_plan_code(p, party), tb_string(view("L")))));
    CHECK(tree_party_set(p, party, &(tree_party_set_t){.score = tb_integer_64(42)}, &step));
    CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(tree_party_at(rows, 0, 0, &family, &diagnostics));
    EXPECT(family->kind == tree_lead_model.ordinal && family->value.lead.score == 42);
  } else if (strcmp(scenario, "type_test") == 0) {
    uint32_t type;
    CHECK(type_bridge_plan_builder_type_token(p, &tree_lead_model, view("tree_plan_open"), &type));
    CHECK(tree_person_where(p, &person, type_bridge_plan_step_is(p, person.binding, type, 1u)));
    CHECK(tree_person_rows(p, person, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
    const tree_person_plan_view_t *value;
    CHECK(tree_person_at(rows, 0, 0, &value, &diagnostics));
    EXPECT(value->kind == tree_lead_model.ordinal && strcmp(value->value.lead.code, "L") == 0);
  } else {
    goto cleanup;
  }
  failed = 0;
cleanup:
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

static bool matches_lead(const tree_lead_plan_exact_view_t *lead) {
  return strcmp(lead->code, "L") == 0 && strcmp(lead->title, "chief") == 0 &&
         lead->has_score && lead->score == 3 && lead->tag_count == 2 &&
         ((strcmp(lead->tag[0], "a") == 0 && strcmp(lead->tag[1], "b") == 0) ||
          (strcmp(lead->tag[0], "b") == 0 && strcmp(lead->tag[1], "a") == 0));
}

static int read_families(type_bridge_database_t *database, type_bridge_proxy_connection_t *proxy,
                         type_bridge_plan_builder_t *p) {
  int failed = 1;
  const bool direct = database != NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  tb_step_t step;
  tree_person_handle_t person;
  tree_party_handle_t party;
  type_bridge_plan_builder_t *other = NULL;
  const tree_party_plan_view_t *family;
  const tree_person_plan_view_t *plain;
  int64_t number;
  size_t count;
  CHECK(tree_party_all(p, &party));
  CHECK(tree_party_rows(p, party, &step));
  /* Both plans have a first step. Fire must check which plan owns it. */
  tb_step_t foreign;
  CHECK(tree_plan_open(NULL, &other, &diagnostics));
  CHECK(tree_person_exact(other, &person));
  CHECK(tree_person_rows(other, person, &foreign));
  EXPECT(WRITE(&foreign, 1, TYPE_BRIDGE_PLAN_STEP_COUNT) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  EXPECT(rows == NULL);
  type_bridge_execution_diagnostics_close(&diagnostics);
  tb_step_t derived;
  EXPECT(type_bridge_plan_step_limit(p, foreign, 1, &derived) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  const struct {
    const tb_step_t *steps;
    size_t count;
    uint32_t result;
  } invalid[] = {{&step, 1, 77}, {&step, 0, TYPE_BRIDGE_PLAN_STEP_ROWS},
                 {NULL, 0, TYPE_BRIDGE_PLAN_STEP_ROWS}, {NULL, 1, TYPE_BRIDGE_PLAN_STEP_ROWS}};
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); ++i) {
    EXPECT(WRITE(invalid[i].steps, invalid[i].count, invalid[i].result) ==
           TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(rows == NULL);
    type_bridge_execution_diagnostics_close(&diagnostics);
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_COUNT));
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
    EXPECT(number == 3);
    type_bridge_rows_result_free(&rows);
  }
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 3);
  unsigned seen = 0;
  for (size_t i = 0; i < count; ++i) {
    CHECK(tree_party_at(rows, i, 0, &family, &diagnostics));
    if (family->kind == tree_lead_model.ordinal) {
      EXPECT(matches_lead(&family->value.lead));
      seen |= 1;
    } else if (family->kind == tree_staff_model.ordinal) {
      EXPECT(strcmp(family->value.staff.code, "S") == 0 && !family->value.staff.has_score);
      seen |= 2;
    } else {
      EXPECT(family->kind == tree_person_model.ordinal && !family->value.person.has_score);
      EXPECT(strcmp(family->value.person.code, "P") == 0);
      seen |= 4;
    }
  }
  EXPECT(seen == 7);
  type_bridge_rows_result_free(&rows);
  CHECK(tree_person_exact(p, &person));
  CHECK(tree_person_rows(p, person, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 1);
  CHECK(tree_person_at(rows, 0, 0, &plain, &diagnostics));
  EXPECT(plain->kind == tree_person_model.ordinal && strcmp(plain->value.person.code, "P") == 0);
  type_bridge_rows_result_free(&rows);

  /* Each of three people paired with each of two assets. */
  tree_asset_handle_t asset;
  CHECK(tree_asset_all(p, &asset));
  CHECK(tree_person_all(p, &person));
  CHECK(type_bridge_plan_step_cross(p, person.binding, asset.binding, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 6);
  seen = 0;
  for (size_t i = 0; i < count; ++i) {
    const tree_asset_plan_view_t *item;
    CHECK(tree_person_at(rows, i, 0, &plain, &diagnostics));
    CHECK(tree_asset_at(rows, i, 1, &item, &diagnostics));
    unsigned bit = plain->kind == tree_lead_model.ordinal ? 1u :
                   plain->kind == tree_staff_model.ordinal ? 2u : 4u;
    EXPECT(item->kind == tree_asset_model.ordinal || item->kind == tree_ticket_model.ordinal);
    seen |= item->kind == tree_asset_model.ordinal ? bit : bit << 3;
  }
  EXPECT(seen == 63);
  type_bridge_rows_result_free(&rows);

  /* Follow visit:host to visit:guest from P. S is one hop away and L is two. */
  uint32_t visit;
  tree_person_handle_t source;
  CHECK(type_bridge_plan_builder_type_token(p, &tree_visit_model, view("tree_plan_open"), &visit));
  uint32_t guest = type_bridge_plan_builder_model_role(p, tree_visit_model.ordinal, 0u);
  uint32_t host = type_bridge_plan_builder_model_role(p, tree_visit_model.ordinal, 1u);
  CHECK(tree_person_get(p, "P", &source));
  for (uint8_t depth = 1; depth <= 2; ++depth) {
    CHECK(tree_person_all(p, &person));
    CHECK(tree_person_where(p, &person, type_bridge_plan_step_reachable(
        p, source.binding, person.binding, visit, host, guest, depth, depth)));
    CHECK(tree_person_rows(p, person, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
    CHECK(tree_person_at(rows, 0, 0, &plain, &diagnostics));
    if (depth == 1) EXPECT(plain->kind == tree_staff_model.ordinal && strcmp(plain->value.staff.code, "S") == 0);
    else EXPECT(plain->kind == tree_lead_model.ordinal && strcmp(plain->value.lead.code, "L") == 0);
    type_bridge_rows_result_free(&rows);
  }

  tree_team_handle_t team;
  CHECK(tree_team_get(p, "T", &team));
  CHECK(tree_person_all(p, &person));
  uint32_t ids[] = {team.binding, person.binding};
  uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
  CHECK(type_bridge_plan_step_select(p, kinds, ids, 2, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(type_bridge_rows_result_collect_count(rows, 0, 1, &count, &diagnostics));
  EXPECT(count == 3);
  seen = 0;
  for (size_t i = 0; i < count; ++i) {
    const tree_person_plan_view_t *member;
    CHECK(tree_person_collect_at(rows, 0, 1, i, &member, &diagnostics));
    if (member->kind == tree_lead_model.ordinal) {
      EXPECT(matches_lead(&member->value.lead));
      seen |= 1;
    } else if (member->kind == tree_person_model.ordinal) {
      EXPECT(strcmp(member->value.person.code, "P") == 0);
      seen |= 2;
    } else {
      EXPECT(member->kind == tree_staff_model.ordinal);
      seen |= 4;
    }
  }
  EXPECT(seen == 7);
  type_bridge_rows_result_free(&rows);

  /* The same optional column lends the concrete view or NULL. */
  kinds[1] = TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL;
  const char *codes[] = {"L", "missing"};
  for (size_t i = 0; i < 2; ++i) {
    CHECK(tree_person_all(p, &person));
    CHECK(tree_person_where(p, &person,
                            tb_string_eq(tree_person_plan_code(p, person), tb_string(view(codes[i])))));
    ids[1] = person.binding;
    CHECK(type_bridge_plan_step_select(p, kinds, ids, 2, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
    CHECK(tree_person_at(rows, 0, 1, &plain, &diagnostics));
    if (i == 0) {
      EXPECT(plain && plain->kind == tree_lead_model.ordinal && matches_lead(&plain->value.lead));
    } else {
      EXPECT(plain == NULL);
    }
    type_bridge_rows_result_free(&rows);
  }

  failed = 0;
cleanup:
  type_bridge_plan_builder_free(&other);
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

static int read_scalar_columns(type_bridge_database_t *database, type_bridge_proxy_connection_t *proxy,
                               type_bridge_plan_builder_t *p) {
  int failed = 1;
  const bool direct = database != NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  tb_step_t step;
  tree_lead_handle_t lead;
  int64_t number;
  CHECK(tree_lead_all(p, &lead));

  /* Read each scalar as a value column through its own typed C reader. */
  uint32_t columns[10], values[10];
  for (size_t i = 0; i < 10; ++i)
    columns[i] = TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE;
  CHECK(type_bridge_plan_string_step_value(p, tree_lead_plan_title(p, lead), &values[0]));
  CHECK(type_bridge_plan_integer_64_step_value(p, tree_lead_plan_score(p, lead), &values[1]));
  CHECK(type_bridge_plan_bool_step_value(p, tree_lead_plan_active(p, lead), &values[2]));
  CHECK(type_bridge_plan_double_64_step_value(p, tree_lead_plan_weight(p, lead), &values[3]));
  CHECK(type_bridge_plan_date_step_value(p, tree_lead_plan_day(p, lead), &values[4]));
  CHECK(type_bridge_plan_datetime_step_value(p, tree_lead_plan_clock(p, lead), &values[5]));
  CHECK(type_bridge_plan_datetime_tz_step_value(p, tree_lead_plan_zone(p, lead), &values[6]));
  CHECK(type_bridge_plan_datetime_tz_step_value(p, tree_lead_plan_fixed(p, lead), &values[7]));
  CHECK(type_bridge_plan_decimal_step_value(p, tree_lead_plan_amount(p, lead), &values[8]));
  CHECK(type_bridge_plan_duration_step_value(p, tree_lead_plan_span(p, lead), &values[9]));
  CHECK(type_bridge_plan_step_select(p, columns, values, 10, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  const char *text = NULL;
  double weight;
  bool active;
  CHECK(type_bridge_rows_result_string(rows, 0, 0, &text, &diagnostics));
  EXPECT(strcmp(text, "chief") == 0);
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 1, &number, &diagnostics));
  EXPECT(number == 3);
  CHECK(type_bridge_rows_result_bool(rows, 0, 2, &active, &diagnostics));
  EXPECT(active == true);
  CHECK(type_bridge_rows_result_double_64(rows, 0, 3, &weight, &diagnostics));
  EXPECT(weight == 1.2345678901234567);
  CHECK(type_bridge_rows_result_date(rows, 0, 4, &text, &diagnostics));
  EXPECT(strcmp(text, "2024-01-02") == 0);
  CHECK(type_bridge_rows_result_datetime(rows, 0, 5, &text, &diagnostics));
  EXPECT(strcmp(text, "2024-01-02T03:04:05.123456789") == 0);
  CHECK(type_bridge_rows_result_datetime_tz(rows, 0, 6, &text, &diagnostics));
  EXPECT(strcmp(text, "2024-01-02T03:04:05.123456789[Europe/Berlin]") == 0);
  CHECK(type_bridge_rows_result_datetime_tz(rows, 0, 7, &text, &diagnostics));
  EXPECT(strcmp(text, "2024-01-02T03:04:05.123456789+05:30") == 0);
  CHECK(type_bridge_rows_result_decimal(rows, 0, 8, &text, &diagnostics));
  EXPECT(strcmp(text, "123456789.9876543210123456789") == 0);
  CHECK(type_bridge_rows_result_duration(rows, 0, 9, &text, &diagnostics));
  EXPECT(strcmp(text, "P2M3DT4.123456789S") == 0);
  type_bridge_rows_result_free(&rows);

  failed = 0;
cleanup:
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

static int write_through_parents(type_bridge_database_t *database,
                                 type_bridge_proxy_connection_t *proxy, type_bridge_plan_builder_t *p) {
  int failed = 1;
  const bool direct = database != NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  tb_step_t step;
  tree_lead_handle_t lead;
  tree_person_handle_t person;
  tree_team_handle_t team;
  int64_t number;
  CHECK(tree_lead_all(p, &lead));
  CHECK(tree_lead_set(p, lead, &(tree_lead_set_t){.score = tb_integer_64(8)}, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT));
  type_bridge_rows_result_free(&rows);
  CHECK(tree_person_all(p, &person));
  CHECK(tree_person_where(p, &person,
                          tb_integer_64_eq(tree_person_plan_score(p, person), tb_integer_64(8))));
  CHECK(tree_person_rows(p, person, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  const tree_person_plan_view_t *refined;
  CHECK(tree_person_at(rows, 0, 0, &refined, &diagnostics));
  EXPECT(refined->kind == tree_lead_model.ordinal && refined->value.lead.score == 8);
  type_bridge_rows_result_free(&rows);
  CHECK(tree_person_set(p, person, &(tree_person_set_t){.score = tb_integer_64(9)}, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT));
  type_bridge_rows_result_free(&rows);

  /* An early assignment followed by a forbidden clear rolls back as a unit. */
  tb_step_t changes[2];
  CHECK(tree_lead_set(p, lead, &(tree_lead_set_t){.score = tb_integer_64(10)}, &changes[0]));
  CHECK(tree_lead_set(p, lead, &(tree_lead_set_t){.title = tb_string_none()}, &changes[1]));
  EXPECT(WRITE(changes, 2, TYPE_BRIDGE_PLAN_STEP_COUNT) != TYPE_BRIDGE_STATUS_OK);
  EXPECT(rows == NULL && has_code(diagnostics, "query_plan_required_field_delete"));
  type_bridge_execution_diagnostics_close(&diagnostics);
  CHECK(tree_lead_rows(p, lead, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  const tree_lead_plan_view_t *observed = NULL;
  CHECK(tree_lead_at(rows, 0, 0, &observed, &diagnostics));
  EXPECT(observed->score == 9 && strcmp(observed->title, "chief") == 0);
  type_bridge_rows_result_free(&rows);

  /* Link each declared player type and inspect the concrete role members. */
  tree_asset_handle_t asset;
  CHECK(tree_team_get(p, "T", &team));
  CHECK(tree_asset_exact(p, &asset));
  CHECK(tree_person_exact(p, &person));
  _Static_assert(sizeof(tree_team_plan_member_player_t) == sizeof(tree_asset_handle_t),
                 "a role input holds just the handle");
  tree_team_plan_member_player_t player = {.asset = asset};
  player.asset.model_ordinal = tree_team_model.ordinal;
  EXPECT(tree_team_link_member(p, team, player, &step) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  player.asset = asset;
  CHECK(tree_team_link_member(p, team, player, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT));
  type_bridge_rows_result_free(&rows);
  player.person = person;
  CHECK(tree_team_link_member(p, team, player, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT));
  type_bridge_rows_result_free(&rows);
  CHECK(tree_team_rows(p, team, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  const tree_team_plan_view_t *team_view = NULL;
  CHECK(tree_team_at(rows, 0, 0, &team_view, &diagnostics));
  EXPECT(team_view->member_count == 3);
  unsigned seen = 0;
  for (size_t i = 0; i < team_view->member_count; ++i) {
    uint32_t kind = team_view->member[i].kind;
    seen |= kind == tree_asset_model.ordinal    ? 1u
            : kind == tree_person_model.ordinal ? 2u
            : kind == tree_staff_model.ordinal  ? 4u
                                                : 0u;
  }
  EXPECT(seen == 7);
  type_bridge_rows_result_free(&rows);

  /* One relation can take an array of handles, independently of field arrays. */
  const tree_team_plan_member_player_t members[] = {{.person = person}, {.asset = asset}};
  const tree_team_values_t pair = {.code = "Pair", .member = members, .member_count = 2};
  CHECK(tree_team_insert(p, &pair, &step, NULL));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(tree_team_at(rows, 0, 0, &team_view, &diagnostics));
  EXPECT(team_view->member_count == 2);
  EXPECT(team_view->member[0].kind != team_view->member[1].kind);
  type_bridge_rows_result_free(&rows);

  /* Each row of a JSON list can supply a different number of keyed players. */
  CHECK(tree_team_insert_many_json(
      p, view("[{\"code\":\"Crew\",\"member\":[{\"$type\":\"person\",\"code\":\"P\"},"
              "{\"$type\":\"staff\",\"code\":\"S\"}]},"
              "{\"code\":\"Shift\",\"member\":[{\"$type\":\"lead\",\"code\":\"L\"}]}]"),
      &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
  size_t count;
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 2);
  type_bridge_rows_result_free(&rows);
  for (size_t i = 0; i < 2; ++i) {
    CHECK(tree_team_get(p, i == 0 ? "Crew" : "Shift", &team));
    CHECK(tree_team_rows(p, team, &step));
    CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
    CHECK(tree_team_at(rows, 0, 0, &team_view, &diagnostics));
    EXPECT(team_view->member_count == 2 - i);
    if (i == 0) {
      const uint32_t first = team_view->member[0].kind;
      const uint32_t second = team_view->member[1].kind;
      EXPECT((first == tree_person_model.ordinal && second == tree_staff_model.ordinal) ||
             (second == tree_person_model.ordinal && first == tree_staff_model.ordinal));
    } else {
      EXPECT(team_view->member[0].kind == tree_lead_model.ordinal);
    }
    type_bridge_rows_result_free(&rows);
  }

  /* The recording decides presence even for a nonzero ordinal or binding. */
  tree_visit_values_t visit = {.host.person = person, .guest.person = person};
  visit.guest.person.recording = NULL;
  for (size_t guests = 0; guests < 2; ++guests) {
    const tree_visit_plan_view_t *v;
    if (guests == 1) visit.guest.asset = asset;
    CHECK(tree_visit_insert(p, &visit, &step, NULL));
    CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
    CHECK(tree_visit_at(rows, 0, 0, &v, &diagnostics));
    EXPECT(v->guest_count == guests);
    if (guests == 1) EXPECT(v->guest[0].kind == tree_asset_model.ordinal);
    type_bridge_rows_result_free(&rows);
  }

  /* A supplied string needs a pointer, including in a later bulk row. */
  const tree_ticket_values_t invalid[] = {
      {.code = NULL, .zone = "2024-02-02T03:04:05Z"},
      {.code = "bad-title", .zone = "2024-02-02T03:04:05Z", .has_title = true, .title = NULL}};
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); ++i) {
    const tree_ticket_values_t batch[] = {{.code = "prefix", .zone = "2024-01-02T03:04:05Z"}, invalid[i]};
    EXPECT(tree_ticket_insert(p, &invalid[i], &step, NULL) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(tree_ticket_put(p, &invalid[i], &step, NULL) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(tree_ticket_insert_many(p, batch, 2, &step) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(tree_ticket_put_many(p, batch, 2, &step) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  }

  /* A duplicate key at commit must roll back the fresh row in the same bulk write. */
  const tree_ticket_values_t tickets[] = {{.code = "fresh", .zone = "2024-01-02T03:04:05Z"},
                                          {.code = "taken", .zone = "2024-02-02T03:04:05Z"}};
  CHECK(tree_ticket_insert_many(p, tickets, 2, &step));
  EXPECT(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS) != TYPE_BRIDGE_STATUS_OK);
  EXPECT(rows == NULL && has_code(diagnostics, "provider_operation_failed"));
  type_bridge_execution_diagnostics_close(&diagnostics);
  tree_ticket_handle_t ticket;
  CHECK(tree_ticket_all(p, &ticket));
  CHECK(tree_ticket_rows(p, ticket, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  const tree_ticket_plan_view_t *retained = NULL;
  CHECK(tree_ticket_at(rows, 0, 0, &retained, &diagnostics));
  EXPECT(strcmp(retained->code, "taken") == 0 && strcmp(retained->zone, "2024-03-02T03:04:05Z") == 0);
  type_bridge_rows_result_free(&rows);

  const tree_ticket_values_t valid[] = {
      {.code = "", .zone = "2024-01-02T03:04:05Z", .has_title = true, .title = ""},
      {.code = "untitled", .zone = "2024-02-02T03:04:05Z"}};
  CHECK(tree_ticket_insert_many(p, valid, 2, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(tree_ticket_at(rows, 0, 0, &retained, &diagnostics));
  EXPECT(strcmp(retained->code, "") == 0 && retained->has_title && strcmp(retained->title, "") == 0);
  CHECK(tree_ticket_at(rows, 1, 0, &retained, &diagnostics));
  EXPECT(strcmp(retained->code, "untitled") == 0 && !retained->has_title);
  type_bridge_rows_result_free(&rows);
  CHECK(tree_person_all(p, &person));
  CHECK(tree_person_where(p, &person,
                          tb_string_eq(tree_person_plan_code(p, person), tb_string(view("L")))));
  CHECK(tree_person_delete(p, person, &step));
  CHECK(WRITE(&step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT));
  type_bridge_rows_result_free(&rows);
  CHECK(tree_lead_rows(p, lead, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_COUNT));
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
  EXPECT(number == 0);
  type_bridge_rows_result_free(&rows);

  CHECK(tree_person_all(p, &person));
  CHECK(tree_person_where(p, &person, type_bridge_plan_step_any(p, NULL, 0)));
  CHECK(tree_person_rows(p, person, &step));
  type_bridge_status_t status = READ(TYPE_BRIDGE_PLAN_STEP_ROWS);
  if (!has_code(diagnostics, "empty_predicate")) report(diagnostics);
  EXPECT(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && rows == NULL &&
         has_code(diagnostics, "empty_predicate"));
  type_bridge_execution_diagnostics_close(&diagnostics);
  /* The next generated statement has no usable step, but the plan still
   * reports the original build error when fired. */
  EXPECT(tree_person_all(p, &person) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  EXPECT(tree_person_rows(p, person, &step) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  EXPECT(step._recording == NULL);
  EXPECT(READ(TYPE_BRIDGE_PLAN_STEP_COUNT) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  EXPECT(rows == NULL && has_code(diagnostics, "empty_predicate"));
  failed = 0;
cleanup:
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

int main(int argc, char **argv) {
  int failed = 1;
  bool direct;
  const char *scenario = getenv("TB_STEP_CASE");
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  type_bridge_proxy_connection_options_v1_t options;
  if (argc != 6 || scenario == NULL) return 2;

  direct = strcmp(argv[1], "direct") == 0;

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = 1u;
  runtime_config.worker_threads = 1u;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(tree_schema_package_open(&package, &diagnostics));
  if (direct) {
    memset(&config, 0, sizeof(config));
    config.struct_size = sizeof(config);
    config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
    config.address = view(argv[2]);
    config.database = view(argv[4]);
    config.username = view("admin");
    config.password = view("password");
    config.http_port = (uint32_t)strtoul(argv[3], NULL, 10);
    config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    CHECK(type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics));
  } else {
    memset(&options, 0, sizeof(options));
    options.struct_size = (uint32_t)sizeof(options);
    options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
    options.endpoint = view(argv[5]);
    options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    CHECK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy, &diagnostics));
  }

  CHECK(tree_plan_open(NULL, &p, &diagnostics));
  failed = strcmp(scenario, "family") != 0
               ? core_regression(scenario, database, proxy, p)
               : read_families(database, proxy, p) || read_scalar_columns(database, proxy, p) ||
                     write_through_parents(database, proxy, p);
cleanup:
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  if (proxy && type_bridge_proxy_connection_close(&proxy) != TYPE_BRIDGE_STATUS_OK) failed = 1;
  if (database && type_bridge_database_close(&database, &diagnostics) != TYPE_BRIDGE_STATUS_OK)
    failed = 1;
  type_bridge_execution_diagnostics_close(&diagnostics);
  type_bridge_schema_package_close(&package);
  if (runtime && type_bridge_runtime_close(&runtime, &diagnostics) != TYPE_BRIDGE_STATUS_OK) failed = 1;
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}
