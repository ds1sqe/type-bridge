/* The shop's Coke from a supplier feed's JSON to a stored item and back,
 * through the generated C step layer. The feed is what TypeDB's
 * fetch { $x.* } prints for the item, without the many-valued tag the
 * other SDKs' stories carry: C's values struct holds single values only.
 * Coke was sold at 01:30 in London's fall-back hour, the first of the two
 * 01:30s, so the offset beside the zone must survive the round trip. Its
 * read view also encodes as its canonical snapshot record. */
#include <shop/models.h>
#include "step_checks.h"

static const char FEED[] =
    "{\"in-stock\":true,\"made-on\":\"2026-12-09\",\"name\":\"Coke\",\"price\":\"1.25dec\","
    "\"shelf-life\":\"P1Y2M3DT4H5M6.789000000S\",\"size\":\"small\","
    "\"sold-at\":\"2026-10-25T01:30:00+01:00[Europe/London]\",\"stock\":19,"
    "\"stocked-at\":\"2026-12-09T10:15:30.123456789\",\"weight\":0.5}";
static const char LOWERCASE_FEED[] =
    "{\"in-stock\":true,\"made-on\":\"2026-12-09\",\"name\":\"coke\",\"price\":\"1.25dec\","
    "\"shelf-life\":\"P1Y2M3DT4H5M6.789000000S\",\"size\":\"small\","
    "\"sold-at\":\"2026-10-25T01:30:00+01:00[Europe/London]\",\"stock\":19,"
    "\"stocked-at\":\"2026-12-09T10:15:30.123456789\",\"weight\":0.5}";

int main(int argc, char **argv) {
  int failed = 1;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_record_json_t *record = NULL;
  type_bridge_rows_result_t *stored = NULL, *again = NULL, *reread = NULL;
  type_bridge_canonical_bytes_t *printed = NULL, *restored = NULL;
  type_bridge_canonical_bytes_t *snapshot = NULL, *reencoded = NULL;
  type_bridge_projected_thing_t *decoded = NULL;
  type_bridge_projected_value_t *stock = NULL;
  type_bridge_byte_view_t snapshot_bytes, reencoded_bytes, decoded_iid;
  int64_t decoded_stock = 0;
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  shop_item_values_t coke;
  shop_item_handle_t item;
  tb_step_t step;
  const shop_item_plan_view_t *coke_read = NULL, *answered = NULL;
  type_bridge_byte_view_t text, restored_text;
  if (argc != 4) return 2;

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = 1u;
  runtime_config.worker_threads = 1u;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(shop_schema_package_open(&package, &diagnostics));
  memset(&config, 0, sizeof(config));
  config.struct_size = sizeof(config);
  config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  config.address = view(argv[1]);
  config.database = view(argv[3]);
  config.username = view("admin");
  config.password = view("password");
  config.http_port = (uint32_t)strtoul(argv[2], NULL, 10);
  config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  CHECK(type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics));
  CHECK(shop_plan_open(NULL, &p, &diagnostics));

  /* The feed becomes a values struct and is put. The struct's strings borrow
     the record, which put copies, so the record closes right after. */
  CHECK(shop_item_values_from_json(package, view(FEED), &coke, &record, &diagnostics));
  EXPECT(strcmp(coke.name, "Coke") == 0 && coke.stock == 19 && coke.has_weight && coke.weight == 0.5);
  EXPECT(coke.has_sold_at && strcmp(coke.sold_at, "2026-10-25T01:30:00+01:00[Europe/London]") == 0);
  CHECK(shop_item_put(p, &coke, &step, NULL));
  type_bridge_record_json_close(&record);
  CHECK(type_bridge_database_write(database, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &again,
                                   &diagnostics));
  type_bridge_rows_result_free(&again);

  /* Read back and printed from its view, it is the feed again. */
  CHECK(shop_item_get(p, "Coke", &item));
  CHECK(shop_item_rows(p, item, &step));
  CHECK(type_bridge_database_read(database, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ONE, &stored,
                                  &diagnostics));
  CHECK(shop_item_at(stored, 0, 0, &coke_read, &diagnostics));
  EXPECT(coke_read->stock == 19);
  CHECK(shop_item_view_to_json(stored, coke_read, &printed, &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(printed, &text));
  if (text.length != strlen(FEED) || memcmp(text.data, FEED, text.length) != 0)
    fprintf(stderr, "printed %.*s\n", (int)text.length, (const char *)text.data);
  EXPECT(text.length == strlen(FEED) && memcmp(text.data, FEED, text.length) == 0);

  /* The same view encodes as Coke's canonical snapshot record. The projected
     codec reads those bytes as an item with the view's IID and stock, and
     encodes that thing to the same bytes. */
  CHECK(type_bridge_rows_result_view_snapshot(stored, &shop_item_model, coke_read, &snapshot,
                                              &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(snapshot, &snapshot_bytes));
  CHECK(type_bridge_canonical_record_decode_snapshot_v1(package, snapshot_bytes, &shop_item_model,
                                                        NULL, &decoded, &diagnostics));
  CHECK(type_bridge_projected_thing_iid(decoded, &decoded_iid));
  EXPECT(decoded_iid.length == strlen(coke_read->iid) &&
         memcmp(decoded_iid.data, coke_read->iid, decoded_iid.length) == 0);
  CHECK(type_bridge_projected_thing_scalar_field_value(decoded, &shop_item_stock_field, &stock,
                                                       &diagnostics));
  CHECK(type_bridge_projected_value_integer_64(stock, &decoded_stock));
  EXPECT(decoded_stock == 19);
  CHECK(type_bridge_canonical_record_encode_snapshot_v1(decoded, NULL, &reencoded, &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(reencoded, &reencoded_bytes));
  EXPECT(reencoded_bytes.length == snapshot_bytes.length &&
         memcmp(reencoded_bytes.data, snapshot_bytes.data, snapshot_bytes.length) == 0);

  /* Coke is taken off the shelf. Its printed read view loads again and is
     put back without naming a field, and the new Coke prints as the feed:
     the put wrote every field. */
  CHECK(shop_item_get(p, "Coke", &item));
  CHECK(shop_item_delete(p, item, &step));
  CHECK(type_bridge_database_write(database, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_COUNT, &again,
                                   &diagnostics));
  type_bridge_rows_result_free(&again);
  CHECK(shop_item_values_from_json(package, text, &coke, &record, &diagnostics));
  CHECK(shop_item_put(p, &coke, &step, NULL));
  type_bridge_record_json_close(&record);
  CHECK(type_bridge_database_write(database, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ROWS, &again,
                                   &diagnostics));
  CHECK(shop_item_at(again, 0, 0, &answered, &diagnostics));
  EXPECT(strcmp(answered->iid, coke_read->iid) != 0);
  CHECK(shop_item_get(p, "Coke", &item));
  CHECK(shop_item_rows(p, item, &step));
  CHECK(type_bridge_database_read(database, p, &step, 1u, TYPE_BRIDGE_PLAN_STEP_ONE, &reread,
                                  &diagnostics));
  CHECK(shop_item_at(reread, 0, 0, &coke_read, &diagnostics));
  CHECK(shop_item_view_to_json(reread, coke_read, &restored, &diagnostics));
  /* The printed bytes are the caller's: they outlive the rows they came from. */
  type_bridge_rows_result_free(&reread);
  CHECK(type_bridge_canonical_bytes_view(restored, &restored_text));
  EXPECT(restored_text.length == strlen(FEED) &&
         memcmp(restored_text.data, FEED, restored_text.length) == 0);

  /* A feed that writes the name in lowercase breaks the schema's regex: it
     is refused while loading, with the core's code, and no record is left. */
  EXPECT(shop_item_values_from_json(package, view(LOWERCASE_FEED), &coke, &record,
                                    &diagnostics) != TYPE_BRIDGE_STATUS_OK);
  if (!has_code(diagnostics, "regex_constraint_violation")) report(diagnostics);
  EXPECT(has_code(diagnostics, "regex_constraint_violation") && record == NULL);
  type_bridge_execution_diagnostics_close(&diagnostics);
  failed = 0;
cleanup:
  type_bridge_record_json_close(&record);
  type_bridge_canonical_bytes_close(&printed);
  type_bridge_canonical_bytes_close(&restored);
  type_bridge_canonical_bytes_close(&snapshot);
  type_bridge_canonical_bytes_close(&reencoded);
  type_bridge_projected_value_close(&stock);
  type_bridge_projected_thing_close(&decoded);
  type_bridge_rows_result_free(&stored);
  type_bridge_rows_result_free(&again);
  type_bridge_rows_result_free(&reread);
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  if (database && type_bridge_database_close(&database, &diagnostics) != TYPE_BRIDGE_STATUS_OK)
    failed = 1;
  type_bridge_execution_diagnostics_close(&diagnostics);
  type_bridge_schema_package_close(&package);
  if (runtime && type_bridge_runtime_close(&runtime, &diagnostics) != TYPE_BRIDGE_STATUS_OK) failed = 1;
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}
