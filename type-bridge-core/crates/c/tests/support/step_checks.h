#ifndef TYPE_BRIDGE_TEST_STEP_CHECKS_H
#define TYPE_BRIDGE_TEST_STEP_CHECKS_H
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <typebridge/type_bridge.h>

#define CHECK(call)                                                        \
  do {                                                                     \
    type_bridge_status_t status_ = (call);                                 \
    if (status_ != TYPE_BRIDGE_STATUS_OK) {                                \
      fprintf(stderr, "line %d: %s returned %d\n", __LINE__, #call,        \
              (int)status_);                                               \
      report(diagnostics);                                                 \
      goto cleanup;                                                        \
    }                                                                      \
  } while (0)
#define EXPECT(condition)                                                  \
  do {                                                                     \
    if (!(condition)) {                                                    \
      fprintf(stderr, "line %d: expected %s\n", __LINE__, #condition);    \
      goto cleanup;                                                        \
    }                                                                      \
  } while (0)

static type_bridge_byte_view_t view(const char *text) {
  type_bridge_byte_view_t value = {(const uint8_t *)text, strlen(text)};
  return value;
}

static void report(type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t item;
  if (diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &item) ==
          TYPE_BRIDGE_STATUS_OK)
    fprintf(stderr, "%.*s: %.*s\n", (int)item.code.length,
            (const char *)item.code.data, (int)item.message.length,
            (const char *)item.message.data);
}

static inline int has_code(type_bridge_execution_diagnostics_t *diagnostics, const char *code) {
  type_bridge_execution_diagnostic_view_v1_t item;
  return diagnostics != NULL &&
         type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &item) == TYPE_BRIDGE_STATUS_OK &&
         item.code.length == strlen(code) && memcmp(item.code.data, code, item.code.length) == 0;
}

#endif
