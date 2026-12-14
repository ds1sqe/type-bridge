#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <fixture/models.h>

/* consumer_steps.c: the step statements, in a unit of their own. */
int sdk_steps_temporal_replacement(const type_bridge_database_t *database);
int sdk_steps_crud_setup(const type_bridge_database_t *database);
int sdk_steps_queries(const type_bridge_schema_package_t *package);
int sdk_steps_crud_finish(void);
#ifdef TYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC
int sdk_steps_serialization(const type_bridge_schema_package_t *package,
                            const type_bridge_database_t *database);
#endif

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
