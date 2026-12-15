/* The shop's Coke embedding through the generated C step layer: written,
 * read back with the same float32 bits, replaced (as TypeDB takes it, with
 * no `let`), found by equality, refused at the wrong length before anything
 * is sent, and cleared. */
#include <math.h>
#include <stdint.h>
#include <shop/models.h>
#include "step_checks.h"

#define READ(end)                                                                                      \
  (direct ? type_bridge_database_read(database, p, &step, 1u, end, &rows, &diagnostics)                \
          : type_bridge_proxy_connection_read(proxy, p, &step, 1u, end, &rows, &diagnostics))
#define WRITE(end)                                                                                     \
  (direct ? type_bridge_database_write(database, p, &step, 1u, end, &rows, &diagnostics)               \
          : type_bridge_proxy_connection_write(proxy, p, &step, 1u, end, &rows, &diagnostics))

static const float COKE[4] = {0.9f, 0.1f, 0.0f, 0.0f};
static const float DRINK[4] = {0.0f, 1.0f, 0.0f, 0.0f};
static const float SHORT[3] = {1.0f, 0.0f, 0.0f};
static const float NONFINITE[4] = {NAN, 0.0f, 0.0f, 0.0f};
static const float TOO_LONG[65536] = {0};
static const struct {
  type_bridge_float_view_t vector;
  const char *code;
} REFUSED[] = {
    {{SHORT, 3u}, "wrong_scalar_domain"},
    {{NULL, 0u}, "invalid_canonical_scalar"},
    {{NONFINITE, 4u}, "invalid_canonical_scalar"},
    {{TOO_LONG, 65536u}, "invalid_canonical_scalar"},
};

static type_bridge_float_view_t floats(const float *data, size_t length) {
  type_bridge_float_view_t value = {data, length};
  return value;
}

/* The same float32 bits, element by element. */
static bool same_bits(type_bridge_float_view_t actual, const float *expected) {
  if (actual.data == NULL || actual.length != 4u) return false;
  for (size_t i = 0; i < 4u; ++i) {
    uint32_t left, right;
    memcpy(&left, &actual.data[i], sizeof(left));
    memcpy(&right, &expected[i], sizeof(right));
    if (left != right) return false;
  }
  return true;
}

static bool contains(type_bridge_byte_view_t text, const char *needle) {
  const size_t length = strlen(needle);
  for (size_t i = 0; i + length <= text.length; ++i)
    if (memcmp(text.data + i, needle, length) == 0) return true;
  return false;
}

static bool text_is(type_bridge_byte_view_t text, const char *expected) {
  return text.length == strlen(expected) && memcmp(text.data, expected, text.length) == 0;
}

static bool refused_at(type_bridge_execution_diagnostics_t *diagnostics, const char *code,
                       bool field) {
  type_bridge_execution_diagnostic_view_v1_t item = {.struct_size = sizeof(item), .version = 1};
  type_bridge_execution_diagnostic_path_view_v1_t at = {.struct_size = sizeof(at)};
  if (!has_code(diagnostics, code) ||
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &item) != TYPE_BRIDGE_STATUS_OK ||
      item.path_count != (field ? 2u : 1u) ||
      type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0, 0, &at) != TYPE_BRIDGE_STATUS_OK ||
      at.kind != TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_TYPE)
    return false;
  if (!field) return text_is(at.primary, "attribute") && text_is(at.secondary, "embedding");
  if (!text_is(at.primary, "entity") || !text_is(at.secondary, "item") ||
      type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0, 1, &at) != TYPE_BRIDGE_STATUS_OK)
    return false;
  return at.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_FIELD && text_is(at.secondary, "item") &&
         text_is(at.tertiary, "embedding");
}

/* Coke's stored embedding, or none: true when it reads back as `expected`
 * (NULL: absent). */
static bool coke_reads(type_bridge_database_t *database, type_bridge_proxy_connection_t *proxy,
                       type_bridge_plan_builder_t *p, const float *expected) {
  const bool direct = database != NULL;
  bool matches = false;
  tb_step_t step;
  shop_item_handle_t coke;
  const shop_item_plan_view_t *item;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  CHECK(shop_item_get(p, "Coke", &coke));
  CHECK(shop_item_rows(p, coke, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ONE));
  CHECK(shop_item_at(rows, 0, 0, &item, &diagnostics));
  matches = expected == NULL ? !item->has_embedding
                             : item->has_embedding && same_bits(item->embedding, expected);
cleanup:
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return matches;
}

/* An embedding value owns a copy of its floats and lends them back. */
static int embedding_value(const type_bridge_schema_package_t *package) {
  int failed = 1;
  shop_embedding *value = NULL;
  shop_item_values_t item;
  type_bridge_record_json_t *record = NULL;
  type_bridge_float_view_t read = {NULL, 0u};
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  float copy[4];
  memcpy(copy, COKE, sizeof(copy));
  CHECK(shop_item_values_from_json(package, view("{\"name\":\"Coke\",\"embedding\":[0.9,0.1,0,0]}"),
                                   &item, &record, &diagnostics));
  EXPECT(item.has_embedding && same_bits(item.embedding, COKE));
  CHECK(type_bridge_record_json_close(&record));
  CHECK(shop_embedding_open(package, floats(copy, 4u), &value, &diagnostics));
  memset(copy, 0, sizeof(copy));
  CHECK(shop_embedding_value(value, &read, &diagnostics));
  EXPECT(same_bits(read, COKE));
  CHECK(shop_embedding_close(&value));
  for (size_t i = 0; i < sizeof(REFUSED) / sizeof(REFUSED[0]); ++i) {
    EXPECT(shop_embedding_open(package, REFUSED[i].vector, &value, &diagnostics) ==
           TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(value == NULL && refused_at(diagnostics, REFUSED[i].code, false));
    type_bridge_execution_diagnostics_close(&diagnostics);
  }
  /* 1e40 is a JSON number that overflows float32. */
  const char *invalid_json[] = {
      "{\"name\":\"Coke\",\"embedding\":[]}",
      "{\"name\":\"Coke\",\"embedding\":[1e40,0,0,0]}",
      "{\"name\":\"Coke\",\"embedding\":[1,0,0]}",
  };
  for (size_t i = 0; i < sizeof(invalid_json) / sizeof(invalid_json[0]); ++i) {
    EXPECT(shop_item_values_from_json(package, view(invalid_json[i]), &item, &record, &diagnostics) ==
           TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(record == NULL && refused_at(diagnostics, "json_value_invalid", true));
    type_bridge_execution_diagnostics_close(&diagnostics);
  }
  failed = 0;
cleanup:
  type_bridge_record_json_close(&record);
  shop_embedding_close(&value);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

static int embedding_story(type_bridge_database_t *database, type_bridge_proxy_connection_t *proxy,
                           type_bridge_plan_builder_t **plan) {
  int failed = 1;
  const bool direct = database != NULL;
  type_bridge_plan_builder_t *p = *plan;
  tb_step_t step;
  shop_item_handle_t item;
  size_t count;
  type_bridge_float_view_t column = {NULL, 0u};
  type_bridge_byte_view_t text = {NULL, 0u};
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_canonical_bytes_t *explanation = NULL;

  /* Coke is written with its embedding, Pen without one. */
  const shop_item_values_t shelf[] = {
      {.name = "Coke", .has_embedding = true, .embedding = {COKE, 4u}},
      {.name = "Pen"},
  };
  CHECK(shop_item_insert_many(p, shelf, 2u, &step));
  CHECK(WRITE(TYPE_BRIDGE_PLAN_STEP_ROWS));
  type_bridge_rows_result_free(&rows);
  EXPECT(coke_reads(database, proxy, p, COKE));

  /* Replacing it sends the vector as it is: TypeDB takes none in a `let`. */
  CHECK(shop_item_get(p, "Coke", &item));
  CHECK(shop_item_set(p, item, &(shop_item_set_t){.embedding = tb_vector(floats(DRINK, 4u))}, &step));
  CHECK(type_bridge_plan_step_explain(p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &explanation,
                                      &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(explanation, &text));
  EXPECT(contains(text, "update $item has embedding == $embedding;"));
  CHECK(WRITE(TYPE_BRIDGE_PLAN_STEP_ROWS));
  type_bridge_rows_result_free(&rows);
  EXPECT(coke_reads(database, proxy, p, DRINK));

  /* A vector compares by equality: only Coke holds this one, and its
   * value column lends the same floats. */
  uint32_t value;
  const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE};
  CHECK(shop_item_all(p, &item));
  CHECK(shop_item_where(p, &item, tb_vector_eq(shop_item_plan_embedding(p, item),
                                               tb_vector(floats(DRINK, 4u)))));
  CHECK(type_bridge_plan_vector_step_value(p, shop_item_plan_embedding(p, item), &value));
  CHECK(type_bridge_plan_step_select(p, kinds, &value, 1u, &step));
  CHECK(READ(TYPE_BRIDGE_PLAN_STEP_ROWS));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 1u);
  CHECK(type_bridge_rows_result_vector(rows, 0, 0, &column, &diagnostics));
  EXPECT(same_bits(column, DRINK));
  type_bridge_rows_result_free(&rows);

  /* A refused write stays on its plan. Start each attempt on a fresh plan. */
  type_bridge_canonical_bytes_close(&explanation);
  for (size_t i = 0; i < sizeof(REFUSED) / sizeof(REFUSED[0]); ++i) {
    const shop_item_values_t pepsi = {
        .name = "Pepsi", .has_embedding = true, .embedding = REFUSED[i].vector};
    CHECK(shop_item_insert_many(p, &pepsi, 1u, &step));
    EXPECT(type_bridge_plan_step_explain(p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &explanation,
                                         &diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(explanation == NULL && refused_at(diagnostics, REFUSED[i].code, true));
    type_bridge_execution_diagnostics_close(&diagnostics);
    type_bridge_plan_builder_free(plan);
    CHECK(shop_plan_open(NULL, plan, &diagnostics));
    p = *plan;
    CHECK(shop_item_get(p, "Coke", &item));
    CHECK(shop_item_set(p, item, &(shop_item_set_t){.embedding = tb_vector(REFUSED[i].vector)}, &step));
    EXPECT(WRITE(TYPE_BRIDGE_PLAN_STEP_ROWS) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(rows == NULL && refused_at(diagnostics, REFUSED[i].code, true));
    type_bridge_execution_diagnostics_close(&diagnostics);
    type_bridge_plan_builder_free(plan);
    CHECK(shop_plan_open(NULL, plan, &diagnostics));
    p = *plan;
  }
  EXPECT(coke_reads(database, proxy, p, DRINK));

  /* Clearing it leaves Coke without an embedding. */
  CHECK(shop_item_get(p, "Coke", &item));
  CHECK(shop_item_set(p, item, &(shop_item_set_t){.embedding = tb_vector_none()}, &step));
  CHECK(WRITE(TYPE_BRIDGE_PLAN_STEP_ROWS));
  type_bridge_rows_result_free(&rows);
  EXPECT(coke_reads(database, proxy, p, NULL));
  failed = 0;
cleanup:
  type_bridge_canonical_bytes_close(&explanation);
  type_bridge_rows_result_free(&rows);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

int main(int argc, char **argv) {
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
  failed = embedding_value(package) || embedding_story(database, proxy, &p);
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
