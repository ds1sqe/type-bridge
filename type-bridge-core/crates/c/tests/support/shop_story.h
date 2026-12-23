/* The live shop consumers use the same schema package name and connection setup. */
#ifndef TYPE_BRIDGE_TEST_SHOP_STORY_H
#define TYPE_BRIDGE_TEST_SHOP_STORY_H
#include <shop/models.h>
#include "step_checks.h"

static int run_shop_story(int argc, char **argv,
                          int (*story)(type_bridge_schema_package_t *, type_bridge_database_t *,
                                       type_bridge_proxy_connection_t *, type_bridge_plan_builder_t **)) {
  int failed = 1;
  bool direct;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  type_bridge_proxy_connection_options_v1_t options;
  if (argc != 6) return 2;

  direct = strcmp(argv[1], "direct") == 0;

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = 1u;
  runtime_config.worker_threads = 1u;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(shop_schema_package_open(&package, &diagnostics));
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

  CHECK(shop_plan_open(NULL, &p, &diagnostics));
  failed = story(package, database, proxy, &p);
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
#endif
