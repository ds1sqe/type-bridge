/* The reads of c.c with no step spelling yet, on the legacy session. */
#define TYPE_BRIDGE_C_LEGACY_V2 1
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tb_complex/models.h>

#include "c_legacy.h"

static type_bridge_execution_diagnostics_t *diagnostics;
static type_bridge_database_t *db;
static type_bridge_schema_package_t *package;
static tb_complex_query *query;
static void checked(type_bridge_status_t status, int line) {
  if (status != TYPE_BRIDGE_STATUS_OK) {
    type_bridge_execution_diagnostic_view_v1_t error;
    fprintf(stderr, "C legacy query line %d: status %d\n", line, (int)status);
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
static void where_take(tb_complex_query_predicate *predicate) {
  tb_complex_query *next = NULL;
  OK(tb_complex_query_where(query, predicate, &next, &diagnostics));
  OK(tb_complex_query_close(&query));
  query = next;
  OK(tb_complex_query_predicate_close(&predicate));
}
static void hidden(tb_complex_query_binding_ref_v1_t binding) {
  tb_complex_query *next = NULL;
  OK(tb_complex_query_match(query, binding, &next, &diagnostics));
  OK(tb_complex_query_close(&query));
  query = next;
}
#define BIND(model, mode, var)                                                 \
  tb_complex_##model##_query_##mode##_binding *var = NULL;                     \
  OK(tb_complex_##model##_query_##mode##_binding_open(session, &var,           \
                                                      &diagnostics))
#define CLOSE_BIND(model, mode, var)                                           \
  OK(tb_complex_##model##_query_##mode##_binding_close(&var))
#define HIDDEN(model, mode, var)                                               \
  hidden(tb_complex_##model##_query_##mode##_binding_ref(var))
#define LINK(model, role_name, relation, player_model, player_mode, player)                  \
  do {                                                                                       \
    tb_complex_##model##_##role_name##_query_role *role = NULL;                              \
    tb_complex_query_predicate *predicate = NULL;                                            \
    OK(tb_complex_##model##_##role_name##_query_role_from_exact(                             \
        relation, &role, &diagnostics));                                                     \
    OK(tb_complex_##model##_##role_name##_query_role_links(                                  \
        role,                                                                                \
        tb_complex_##model##_##role_name##_query_role_player_##player_model##_##player_mode( \
            player),                                                                         \
        &predicate, &diagnostics));                                                          \
    OK(tb_complex_##model##_##role_name##_query_role_close(&role));                          \
    where_take(predicate);                                                                   \
  } while (0)
#define COMPARE(model, name, binding, mode, attr, input, op, output)           \
  do {                                                                         \
    tb_complex_##model##_##name##_query_field *field = NULL;                   \
    tb_complex_##attr *value = NULL;                                           \
    OK(tb_complex_##model##_##name##_query_field_from_##mode(binding, &field,  \
                                                             &diagnostics));   \
    OK(tb_complex_##attr##_open(package, input, &value, &diagnostics));        \
    OK(tb_complex_##model##_##name##_query_field_compare_value(                \
        field, op, value, &output, &diagnostics));                             \
    OK(tb_complex_##model##_##name##_query_field_close(&field));               \
    OK(tb_complex_##attr##_close(&value));                                     \
  } while (0)
#define FILTER(model, name, binding, mode, attr, input, op)                    \
  do {                                                                         \
    tb_complex_query_predicate *predicate = NULL;                              \
    COMPARE(model, name, binding, mode, attr, input, op, predicate);           \
    where_take(predicate);                                                     \
  } while (0)

void legacy_count_by_person(type_bridge_database_t *database,
                            type_bridge_schema_package_t *schema,
                            unsigned width, uint64_t *count, uint8_t *exists) {
  db = database;
  package = schema;
  tb_complex_query_session *session = NULL;
  OK(tb_complex_query_session_open(package, &session, &diagnostics));
  BIND(person, subtypes, p);
  BIND(company, exact, c);
  BIND(department, exact, d);
  BIND(project, exact, j);
  BIND(task, exact, t);
  BIND(office, exact, o);
  BIND(employment, exact, e);
  BIND(membership, exact, m);
  BIND(assignment, exact, a);
  BIND(project_task, exact, x);
  BIND(located, exact, l);
  BIND(company_office, exact, z);
  tb_complex_person_query_subtypes_one_selection *ps = NULL;
  tb_complex_employment_query_exact_one_selection *es = NULL;
  OK(tb_complex_person_query_subtypes_one_selection_open(p, &ps, &diagnostics));
  OK(tb_complex_employment_query_exact_one_selection_open(e, &es, &diagnostics));
  OK(tb_complex_query_positional_2(
      session, tb_complex_person_query_subtypes_one_selection_ref(ps),
      tb_complex_employment_query_exact_one_selection_ref(es), &query,
      &diagnostics));
  OK(tb_complex_person_query_subtypes_one_selection_close(&ps));
  OK(tb_complex_employment_query_exact_one_selection_close(&es));
  if (width >= 4) {
    HIDDEN(company, exact, c);
    HIDDEN(membership, exact, m);
    LINK(employment, employer, e, company, exact, c);
    LINK(membership, member, m, person, subtypes, p);
    FILTER(company, identifier, c, exact, identifier, view("C"),
           TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH);
  }
  if (width >= 6) {
    tb_complex_query_predicate *blocked = NULL, *unblocked = NULL;
    HIDDEN(department, exact, d);
    HIDDEN(located, exact, l);
    LINK(membership, department, m, department, exact, d);
    LINK(located, department, l, department, exact, d);
    COMPARE(department, blocked, d, exact, blocked, 1u,
            TYPE_BRIDGE_QUERY_COMPARE_EQUAL, blocked);
    OK(tb_complex_query_predicate_not(blocked, &unblocked, &diagnostics));
    OK(tb_complex_query_predicate_close(&blocked));
    where_take(unblocked);
  }
  if (width >= 8) {
    HIDDEN(office, exact, o);
    HIDDEN(company_office, exact, z);
    LINK(located, office, l, office, exact, o);
    LINK(company_office, company, z, company, exact, c);
    LINK(company_office, office, z, office, exact, o);
    FILTER(office, site, o, exact, site, view("north"),
           TYPE_BRIDGE_QUERY_COMPARE_CONTAINS);
  }
  if (width >= 10) {
    tb_complex_person_score_query_field *score = NULL;
    tb_complex_project_priority_query_field *priority = NULL;
    tb_complex_query_predicate *comparison = NULL;
    HIDDEN(project, exact, j);
    HIDDEN(assignment, exact, a);
    LINK(assignment, worker, a, person, subtypes, p);
    LINK(assignment, project, a, project, exact, j);
    FILTER(project, priority, j, exact, priority, 1,
           TYPE_BRIDGE_QUERY_COMPARE_GE);
    OK(tb_complex_person_score_query_field_from_subtypes(p, &score, &diagnostics));
    OK(tb_complex_project_priority_query_field_from_exact(j, &priority, &diagnostics));
    OK(tb_complex_query_integer_field_compare_field(
        tb_complex_person_score_query_field_integer_field_ref(score),
        TYPE_BRIDGE_QUERY_COMPARE_GE,
        tb_complex_project_priority_query_field_integer_field_ref(priority),
        &comparison, &diagnostics));
    OK(tb_complex_person_score_query_field_close(&score));
    OK(tb_complex_project_priority_query_field_close(&priority));
    where_take(comparison);
  }
  if (width >= 12) {
    tb_complex_query_predicate *done = NULL, *site = NULL, *either = NULL;
    HIDDEN(task, exact, t);
    HIDDEN(project_task, exact, x);
    LINK(project_task, project, x, project, exact, j);
    LINK(project_task, task, x, task, exact, t);
    COMPARE(task, done, t, exact, done, 0u, TYPE_BRIDGE_QUERY_COMPARE_EQUAL, done);
    COMPARE(task, identifier, t, exact, identifier, view("T0008"),
            TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH, site);
    OK(tb_complex_query_predicate_or(done, site, &either, &diagnostics));
    OK(tb_complex_query_predicate_close(&done));
    OK(tb_complex_query_predicate_close(&site));
    where_take(either);
  }
  LINK(employment, worker, e, person, subtypes, p);
  FILTER(person, tag, p, subtypes, tag, view("a"), TYPE_BRIDGE_QUERY_COMPARE_EQUAL);
  FILTER(person, tag, p, subtypes, tag, view("z"), TYPE_BRIDGE_QUERY_COMPARE_EQUAL);
  FILTER(person, score, p, subtypes, score, 20, TYPE_BRIDGE_QUERY_COMPARE_GE);
  {
    tb_complex_query_predicate *bad_note = NULL, *allowed_note = NULL;
    tb_complex_query_predicate *left = NULL, *right = NULL, *either_id = NULL;
    tb_complex_query_predicate *present = NULL;
    tb_complex_employment_note_query_field *note = NULL;
    COMPARE(employment, note, e, exact, note, view("cross-"),
            TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH, bad_note);
    OK(tb_complex_query_predicate_not(bad_note, &allowed_note, &diagnostics));
    OK(tb_complex_query_predicate_close(&bad_note));
    where_take(allowed_note);
    COMPARE(person, identifier, p, subtypes, identifier, view("P"),
            TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH, left);
    COMPARE(person, identifier, p, subtypes, identifier, view("W"),
            TYPE_BRIDGE_QUERY_COMPARE_STARTS_WITH, right);
    OK(tb_complex_query_predicate_or(left, right, &either_id, &diagnostics));
    OK(tb_complex_query_predicate_close(&left));
    OK(tb_complex_query_predicate_close(&right));
    where_take(either_id);
    OK(tb_complex_employment_note_query_field_from_exact(e, &note, &diagnostics));
    OK(tb_complex_employment_note_query_field_presence(note, 1u, &present, &diagnostics));
    OK(tb_complex_employment_note_query_field_close(&note));
    where_take(present);
  }
  tb_complex_query_root_v1_t root = tb_complex_person_query_subtypes_binding_root(query, p);
  tb_complex_query_count_terminal *count_terminal = NULL;
  tb_complex_query_count_result *count_result = NULL;
  tb_complex_query_exists_terminal *exists_terminal = NULL;
  tb_complex_query_exists_result *exists_result = NULL;
  OK(tb_complex_query_count_by(root, &count_terminal, &diagnostics));
  OK(tb_complex_database_query_execute_count(db, count_terminal, NULL, NULL,
                                             &count_result, &diagnostics));
  OK(tb_complex_query_count_result_value(count_result, count, &diagnostics));
  OK(tb_complex_query_exists_by(root, &exists_terminal, &diagnostics));
  OK(tb_complex_database_query_execute_exists(db, exists_terminal, NULL, NULL,
                                              &exists_result, &diagnostics));
  OK(tb_complex_query_exists_result_value(exists_result, exists, &diagnostics));
  OK(tb_complex_query_count_result_close(&count_result));
  OK(tb_complex_query_count_terminal_close(&count_terminal));
  OK(tb_complex_query_exists_result_close(&exists_result));
  OK(tb_complex_query_exists_terminal_close(&exists_terminal));
  OK(tb_complex_query_close(&query));
  CLOSE_BIND(person, subtypes, p);
  CLOSE_BIND(company, exact, c);
  CLOSE_BIND(department, exact, d);
  CLOSE_BIND(project, exact, j);
  CLOSE_BIND(task, exact, t);
  CLOSE_BIND(office, exact, o);
  CLOSE_BIND(employment, exact, e);
  CLOSE_BIND(membership, exact, m);
  CLOSE_BIND(assignment, exact, a);
  CLOSE_BIND(project_task, exact, x);
  CLOSE_BIND(located, exact, l);
  CLOSE_BIND(company_office, exact, z);
  OK(tb_complex_query_session_close(&session));
}

#define ABSTRACT_CASE(MODEL, EDGE, ROLE)                                                     \
  static void legacy_##MODEL(tb_complex_query_session *session, uint64_t size) {             \
    BIND(MODEL, subtypes, root);                                                             \
    BIND(EDGE, exact, edge);                                                                 \
    tb_complex_##EDGE##_query_exact_one_selection *edge_selection = NULL;                    \
    tb_complex_##EDGE##_##ROLE##_query_role *role = NULL;                                    \
    tb_complex_query_predicate *link = NULL;                                                 \
    tb_complex_query *q = NULL, *next = NULL;                                                \
    OK(tb_complex_##EDGE##_query_exact_one_selection_open(edge, &edge_selection,             \
                                                          &diagnostics));                    \
    OK(tb_complex_##EDGE##_##ROLE##_query_role_from_exact(edge, &role, &diagnostics));       \
    OK(tb_complex_##EDGE##_##ROLE##_query_role_links(                                        \
        role, tb_complex_##EDGE##_##ROLE##_query_role_player_##MODEL##_subtypes(root),       \
        &link, &diagnostics));                                                               \
    /* The relations grouped by their abstract player. */                                    \
    OK(tb_complex_query_positional_1(                                                        \
        session, tb_complex_##EDGE##_query_exact_one_selection_ref(edge_selection), &q,      \
        &diagnostics));                                                                      \
    OK(tb_complex_query_match(q, tb_complex_##MODEL##_query_subtypes_binding_ref(root),      \
                              &next, &diagnostics));                                         \
    OK(tb_complex_query_close(&q)); q = next; next = NULL;                                   \
    OK(tb_complex_query_where(q, link, &next, &diagnostics));                                \
    OK(tb_complex_query_close(&q)); q = next; next = NULL;                                   \
    tb_complex_query_reducer_ref_v1_t reducer = tb_complex_query_reducer_count();            \
    tb_complex_query_reduction_terminal *model_terminal = NULL;                              \
    tb_complex_query_reduction_result *model_result = NULL;                                  \
    OK(tb_complex_query_reduce_grouped(                                                      \
        tb_complex_##EDGE##_query_exact_binding_root(q, edge),                               \
        tb_complex_##MODEL##_query_subtypes_reduction_group_slot_v1_t_from(root), &reducer,  \
        1, &model_terminal, &diagnostics));                                                  \
    OK(tb_complex_database_query_execute_reduction(db, model_terminal, NULL, NULL,           \
                                                   &model_result, &diagnostics));            \
    size_t groups = 0;                                                                       \
    OK(tb_complex_query_reduction_result_row_count(                                          \
        tb_complex_query_reduction_result_ref(model_result), &groups, &diagnostics));        \
    assert(groups == size);                                                                  \
    OK(tb_complex_query_reduction_result_close(&model_result));                              \
    OK(tb_complex_query_reduction_terminal_close(&model_terminal));                          \
    OK(tb_complex_query_close(&q));                                                          \
    /* A page of the relations, each with its players collected. */                          \
    tb_complex_##MODEL##_query_subtypes_collect_selection *collected = NULL;                 \
    OK(tb_complex_##MODEL##_query_subtypes_collect_selection_open(root, 1, NULL, 0,          \
                                                                  &collected, &diagnostics)); \
    OK(tb_complex_query_positional_2(                                                        \
        session, tb_complex_##EDGE##_query_exact_one_selection_ref(edge_selection),          \
        tb_complex_##MODEL##_query_subtypes_collect_selection_ref(collected), &q,            \
        &diagnostics));                                                                      \
    OK(tb_complex_query_where(q, link, &next, &diagnostics));                                \
    OK(tb_complex_query_close(&q)); q = next; next = NULL;                                   \
    tb_complex_query_page_terminal *page_terminal = NULL;                                    \
    tb_complex_query_page_result *page = NULL;                                               \
    OK(tb_complex_query_page_by(tb_complex_##EDGE##_query_exact_binding_root(q, edge), NULL, \
                                0, 0, size + 1, 1, &page_terminal, &diagnostics));           \
    OK(tb_complex_database_query_execute_page(db, page_terminal, NULL, NULL, &page,          \
                                              &diagnostics));                                \
    size_t count = 0;                                                                        \
    type_bridge_query_page_metadata_v1_t metadata;                                           \
    OK(tb_complex_query_result_row_count(tb_complex_query_page_result_ref(page), &count,     \
                                         &diagnostics));                                     \
    OK(tb_complex_query_page_metadata(page, &metadata, &diagnostics));                       \
    assert(count == size && metadata.has_total && metadata.total == size);                   \
    for (size_t i = 0; i < count; ++i) {                                                     \
      size_t members = 0;                                                                    \
      OK(tb_complex_##MODEL##_query_subtypes_collect_count(                                  \
          tb_complex_##MODEL##_query_subtypes_collect_result_slot_v1_t_page(page, 1), i,     \
          &members, &diagnostics));                                                          \
      assert(members == 1);                                                                  \
    }                                                                                        \
    OK(tb_complex_query_page_result_close(&page));                                           \
    OK(tb_complex_query_page_terminal_close(&page_terminal));                                \
    OK(tb_complex_query_close(&q));                                                          \
    OK(tb_complex_##MODEL##_query_subtypes_collect_selection_close(&collected));              \
    OK(tb_complex_query_predicate_close(&link));                                             \
    OK(tb_complex_##EDGE##_##ROLE##_query_role_close(&role));                                \
    OK(tb_complex_##EDGE##_query_exact_one_selection_close(&edge_selection));                \
    CLOSE_BIND(MODEL, subtypes, root);                                                       \
    CLOSE_BIND(EDGE, exact, edge);                                                           \
  }
ABSTRACT_CASE(party, friendship, participant)
ABSTRACT_CASE(association, relay, edge)

void legacy_abstract_groups_and_collections(type_bridge_database_t *database,
                                            type_bridge_schema_package_t *schema,
                                            uint64_t model_count) {
  db = database;
  package = schema;
  tb_complex_query_session *session = NULL;
  OK(tb_complex_query_session_open(package, &session, &diagnostics));
  legacy_party(session, model_count);
  legacy_association(session, model_count);
  OK(tb_complex_query_session_close(&session));
}
