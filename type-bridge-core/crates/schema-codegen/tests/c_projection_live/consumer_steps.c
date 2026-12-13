#define _POSIX_C_SOURCE 200809L

/* The live consumer's step statements. This unit includes the generated step
 * layer, which the legacy layers of consumer.c replace; both are static
 * inline, so the two units link into one program. */
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

int sdk_queries_step_cardinality(const type_bridge_database_t *database,
                                 const type_bridge_iid_t *const *people);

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
