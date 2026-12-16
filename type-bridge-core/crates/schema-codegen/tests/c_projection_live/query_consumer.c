#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <fixture/models.h>

#ifdef __cplusplus
extern "C" {
#endif
type_bridge_status_t TYPE_BRIDGE_CALL query_schema_package_open_flat(
    type_bridge_schema_package_t **out_package,
    type_bridge_execution_diagnostics_t **out_diagnostics);
#ifdef __cplusplus
}
#endif

/* query_steps.c, compiled in the same language as this unit. */
int sdk_models_step_lanes(const type_bridge_database_t *database);

#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C consumer check failed at line %d\n",           \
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

static int same_text(type_bridge_byte_view_t value, const char *text) {
  const size_t length = strlen(text);
  return value.length == length && value.data != NULL &&
         memcmp(value.data, text, length) == 0;
}

static int check_answer_ceiling_binds_calls(
    type_bridge_runtime_t *runtime, const type_bridge_schema_package_t *package,
    const type_bridge_database_t *database,
    const type_bridge_database_config_t *base_config,
    const type_bridge_query_execution_limits_v1_t *limits) {
  type_bridge_database_config_t config = *base_config;
  type_bridge_query_execution_limits_v1_t bounded_limits = *limits;
  type_bridge_database_t *bounded = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_execution_diagnostic_view_v1_t ceiling_refusal;
  type_bridge_execution_diagnostic_view_v1_t call_refusal;
  type_bridge_execution_diagnostics_t *call_diagnostics = NULL;
  type_bridge_database_t *derived = NULL;
  type_bridge_plan_builder_t *plan = NULL;
  type_bridge_rows_result_t *rows = NULL;
  fixture_person_handle_t person;
  tb_step_t step;

  memset(&ceiling_refusal, 0, sizeof(ceiling_refusal));
  memset(&call_refusal, 0, sizeof(call_refusal));
  bounded_limits.timeout_milliseconds = 0;
  bounded_limits.bytes = 1u;
  config.answer_limits = bounded_limits;
  CHECK(type_bridge_database_open(runtime, package, &config, NULL, &bounded,
                                     &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_with_limits(database, &bounded_limits, &derived,
                                         &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_plan_open(NULL, &plan, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_all(plan, &person) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_rows(plan, person, &step) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_read(bounded, plan, &step, 1u,
                                  TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &diagnostics) ==
        TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &ceiling_refusal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(rows == NULL);
  CHECK(type_bridge_database_read(derived, plan, &step, 1u,
                                  TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &call_diagnostics) ==
        TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            call_diagnostics, 0u, &call_refusal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(ceiling_refusal.category == call_refusal.category &&
        ceiling_refusal.code.length == call_refusal.code.length &&
        memcmp(ceiling_refusal.code.data, call_refusal.code.data,
               call_refusal.code.length) == 0 &&
        ceiling_refusal.detail_count == call_refusal.detail_count);
  CHECK(type_bridge_execution_diagnostics_close(&call_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_execution_diagnostics_close(&diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(rows == NULL);
  type_bridge_plan_builder_free(&plan);
  CHECK(type_bridge_database_close(&derived, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_close(&bounded, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(bounded == NULL && diagnostics == NULL);
  return 0;
}

int main(void) {
  const char *address = getenv("TYPEDB_ADDRESS");
  const char *database_name = getenv("TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE");
  const char *username = getenv("TYPEDB_USERNAME");
  const char *password = getenv("TYPEDB_PASSWORD");
  /* The harness selects the server from the SDK profile matrix. */
  const char *expected_server_version =
      getenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION");
  const char *http_port_text = getenv("TYPEDB_HTTP_PORT");
  char *http_end = NULL;
  unsigned long http_port = 0ul;
  type_bridge_schema_package_t *chunked_package = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_byte_view_t version;
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t database_config;
  type_bridge_query_execution_limits_v1_t limits =
      TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;

  CHECK(address != NULL && address[0] != '\0');
  CHECK(expected_server_version != NULL &&
        expected_server_version[0] != '\0');
  CHECK(database_name != NULL && database_name[0] != '\0');
  CHECK(username != NULL && username[0] != '\0');
  CHECK(password != NULL);
  CHECK(http_port_text != NULL && http_port_text[0] != '\0');
  http_port = strtoul(http_port_text, &http_end, 10);
  CHECK(http_end != NULL && *http_end == '\0' && http_port > 0ul &&
        http_port <= 65535ul);

  CHECK(fixture_schema_package_open(&chunked_package, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(chunked_package != NULL && diagnostics == NULL);
  CHECK(query_schema_package_open_flat(&package, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(package != NULL && diagnostics == NULL);
  CHECK(type_bridge_schema_package_close(&chunked_package) ==
        TYPE_BRIDGE_STATUS_OK);
  puts("Flat and chunked package opens: passed");

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION;
  runtime_config.worker_threads = TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);

  memset(&database_config, 0, sizeof(database_config));
  database_config.struct_size = sizeof(database_config);
  database_config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  database_config.address = view_of(address);
  database_config.database = view_of(database_name);
  database_config.username = view_of(username);
  database_config.password = view_of(password);
  database_config.http_port = (uint32_t)http_port;
  database_config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  database_config.connection_limits = limits;
  database_config.answer_limits = limits;
  CHECK(type_bridge_database_config_validate(
            &database_config, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_open(runtime, package, &database_config, NULL,
                                     &database,
                                     &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_server_version(database, &version) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(version, expected_server_version));

  CHECK(check_answer_ceiling_binds_calls(runtime, package, database,
                                         &database_config, &limits) == 0);
  puts("Database and derived answer ceilings: passed");
  CHECK(sdk_models_step_lanes(database) == 0);
  puts("Models runtime lanes on step statements: passed");

  CHECK(type_bridge_database_close(&database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_runtime_close(&runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostics == NULL);
  puts("Generated step consumer: passed");
  return 0;
}
