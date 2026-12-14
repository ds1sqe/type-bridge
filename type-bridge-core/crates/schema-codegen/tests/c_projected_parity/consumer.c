#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <projected/models.h>
#include <projected_foreign/models.h>

#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C Projected parity evidence failed at line %d\n",       \
              __LINE__);                                                       \
      return __LINE__;                                                         \
    }                                                                          \
  } while (0)

#define REQUIRE(condition)                                                     \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "C Projected evidence requirement failed at line %d\n",  \
              __LINE__);                                                       \
      return 0;                                                                \
    }                                                                          \
  } while (0)

#define VIEW(literal)                                                          \
  ((type_bridge_byte_view_t){(const uint8_t *)(literal),                       \
                             sizeof(literal) - 1u})

#define PROJECTED(value) ((const type_bridge_projected_value_t *)(value))
#define REFERENCE(value) ((const type_bridge_projected_reference_t *)(value))

static int same_view(type_bridge_byte_view_t actual,
                     type_bridge_byte_view_t expected) {
  return actual.length == expected.length &&
         (actual.length == 0u ||
          (actual.data != NULL && expected.data != NULL &&
           memcmp(actual.data, expected.data, actual.length) == 0));
}

static int diagnostic_is(
    const type_bridge_execution_diagnostics_t *diagnostics,
    type_bridge_execution_diagnostic_category_t category,
    const char *expected_code) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  size_t count = 0u;
  return diagnostics != NULL &&
         type_bridge_execution_diagnostics_count(diagnostics, &count) ==
             TYPE_BRIDGE_STATUS_OK &&
         count == 1u &&
         type_bridge_execution_diagnostics_get_v1(diagnostics, 0u,
                                                  &diagnostic) ==
             TYPE_BRIDGE_STATUS_OK &&
         diagnostic.category == category &&
         same_view(diagnostic.code,
                   (type_bridge_byte_view_t){
                       (const uint8_t *)expected_code, strlen(expected_code)});
}

static int diagnostic_count_detail(
    const type_bridge_execution_diagnostics_t *diagnostics, const char *key,
    uint64_t expected) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  size_t index;
  if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0u,
                                               &diagnostic) !=
      TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  for (index = 0u; index < diagnostic.detail_count; ++index) {
    type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
    if (type_bridge_execution_diagnostics_detail_get_v1(
            diagnostics, 0u, index, &detail) == TYPE_BRIDGE_STATUS_OK &&
        detail.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_COUNT &&
        detail.unsigned_value == expected &&
        same_view(detail.key,
                  (type_bridge_byte_view_t){(const uint8_t *)key,
                                            strlen(key)})) {
      return 1;
    }
  }
  return 0;
}

static int diagnostic_signed_detail(
    const type_bridge_execution_diagnostics_t *diagnostics, const char *key,
    int64_t expected) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  size_t index;
  if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0u,
                                               &diagnostic) !=
      TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  for (index = 0u; index < diagnostic.detail_count; ++index) {
    type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
    int64_t value = 0;
    if (type_bridge_execution_diagnostics_detail_get_v1(
            diagnostics, 0u, index, &detail) == TYPE_BRIDGE_STATUS_OK &&
        detail.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_SIGNED &&
        same_view(detail.key,
                  (type_bridge_byte_view_t){(const uint8_t *)key,
                                            strlen(key)}) &&
        type_bridge_execution_diagnostics_detail_signed(
            diagnostics, 0u, index, &value) == TYPE_BRIDGE_STATUS_OK &&
        value == expected) {
      return 1;
    }
  }
  return 0;
}

static int range_diagnostic_is_exact(
    const type_bridge_execution_diagnostics_t *diagnostics, int on_person) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  type_bridge_execution_diagnostic_path_view_v1_t path = {0};
  REQUIRE(diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "range_constraint_violation") &&
          diagnostic_signed_detail(diagnostics, "actual", 81) &&
          diagnostic_signed_detail(diagnostics, "maximum", 80));
  REQUIRE(type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &diagnostic) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0u, 0u,
                                                        &path) ==
              TYPE_BRIDGE_STATUS_OK &&
          path.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_TYPE);
  if (!on_person)
    return diagnostic.path_count == 1u &&
           same_view(path.primary, VIEW("attribute")) &&
           same_view(path.secondary, VIEW("val_constrained"));
  return diagnostic.path_count == 2u &&
         same_view(path.primary, VIEW("entity")) &&
         same_view(path.secondary, VIEW("person")) &&
         type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0u, 1u,
                                                       &path) ==
             TYPE_BRIDGE_STATUS_OK &&
         path.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_FIELD &&
         same_view(path.primary, VIEW("entity")) &&
         same_view(path.secondary, VIEW("person")) &&
         same_view(path.tertiary, VIEW("val_constrained"));
}

static int close_diagnostics(type_bridge_execution_diagnostics_t **diagnostics) {
  return type_bridge_execution_diagnostics_close(diagnostics) ==
             TYPE_BRIDGE_STATUS_OK &&
         *diagnostics == NULL;
}

typedef struct person_values {
  projected_aliases *analyst;
  projected_aliases *mathematician;
  projected_foo_zubar *foo_bar;
  projected_identifier *identifier;
  projected_nickname *nickname;
  projected_score *score;
  projected_score_zugte *score_gte;
  projected_val_bool *boolean_value;
  projected_val_constrained *constrained;
  projected_val_date *date;
  projected_val_datetime *datetime;
  projected_val_datetime_tz *datetime_tz;
  projected_val_decimal *decimal;
  projected_val_double *double_value;
  projected_val_duration *duration;
} person_values_t;

static int open_person_values(const type_bridge_schema_package_t *package,
                              person_values_t *values,
                              type_bridge_execution_diagnostics_t **diagnostics) {
  memset(values, 0, sizeof(*values));
  REQUIRE(projected_aliases_open(package, VIEW("analyst"), &values->analyst,
                              diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_aliases_open(package, VIEW("mathematician"),
                              &values->mathematician, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_foo_zubar_open(package, 7, &values->foo_bar, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_identifier_open(package, VIEW("data-ada"),
                                 &values->identifier, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_nickname_open(package, VIEW("Ada"), &values->nickname,
                               diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_score_open(package, 38, &values->score, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_score_zugte_open(package, 40, &values->score_gte,
                                   diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_bool_open(package, 0u, &values->boolean_value,
                                diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_constrained_open(package, 38, &values->constrained,
                                       diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_date_open(package, VIEW("2026-08-12"), &values->date,
                                diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_datetime_open(package, VIEW("2026-08-12T09:30:00"),
                                    &values->datetime, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_datetime_tz_open(
              package, VIEW("2026-08-12T09:30:00Z"), &values->datetime_tz,
              diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_decimal_open(package, VIEW("38.5"), &values->decimal,
                                   diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_double_open(package, UINT64_C(0x4043000000000000),
                                  &values->double_value, diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_val_duration_open(package, VIEW("PT38S"), &values->duration,
                                    diagnostics) == TYPE_BRIDGE_STATUS_OK);
  return *diagnostics == NULL;
}

static int close_person_values(person_values_t *values) {
  return projected_val_duration_close(&values->duration) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_val_double_close(&values->double_value) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_val_decimal_close(&values->decimal) == TYPE_BRIDGE_STATUS_OK &&
         projected_val_datetime_tz_close(&values->datetime_tz) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_val_datetime_close(&values->datetime) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_val_date_close(&values->date) == TYPE_BRIDGE_STATUS_OK &&
         projected_val_constrained_close(&values->constrained) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_val_bool_close(&values->boolean_value) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_score_zugte_close(&values->score_gte) ==
             TYPE_BRIDGE_STATUS_OK &&
         projected_score_close(&values->score) == TYPE_BRIDGE_STATUS_OK &&
         projected_nickname_close(&values->nickname) == TYPE_BRIDGE_STATUS_OK &&
         projected_identifier_close(&values->identifier) == TYPE_BRIDGE_STATUS_OK &&
         projected_foo_zubar_close(&values->foo_bar) == TYPE_BRIDGE_STATUS_OK &&
         projected_aliases_close(&values->mathematician) == TYPE_BRIDGE_STATUS_OK &&
         projected_aliases_close(&values->analyst) == TYPE_BRIDGE_STATUS_OK;
}

enum person_field_index {
  PERSON_ALIASES,
  PERSON_FOO_BAR,
  PERSON_IDENTIFIER,
  PERSON_NICKNAME,
  PERSON_SCORE,
  PERSON_SCORE_GTE,
  PERSON_BOOLEAN,
  PERSON_CONSTRAINED,
  PERSON_DATE,
  PERSON_DATETIME,
  PERSON_DATETIME_TZ,
  PERSON_DECIMAL,
  PERSON_DOUBLE,
  PERSON_DURATION,
  PERSON_FIELD_COUNT
};

typedef struct person_fields {
  type_bridge_projected_field_input_v1_t fields[PERSON_FIELD_COUNT + 1];
  const type_bridge_projected_value_t *slots[PERSON_FIELD_COUNT + 1][4];
} person_fields_t;

static void set_field(person_fields_t *inputs, size_t index,
                      const type_bridge_projected_token_v1_t *token,
                      const type_bridge_projected_value_t *value) {
  type_bridge_projected_field_input_v1_t *field = &inputs->fields[index];
  field->struct_size = sizeof(*field);
  field->version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  field->field = token;
  inputs->slots[index][0] = value;
  field->values = inputs->slots[index];
  field->value_count = 1u;
}

static void init_person_fields(person_fields_t *inputs,
                               const person_values_t *values) {
  memset(inputs, 0, sizeof(*inputs));
  set_field(inputs, PERSON_ALIASES, &projected_person_aliases_field,
            PROJECTED(values->analyst));
  inputs->slots[PERSON_ALIASES][1] = PROJECTED(values->mathematician);
  inputs->fields[PERSON_ALIASES].value_count = 2u;
  set_field(inputs, PERSON_FOO_BAR, &projected_person_foo_zubar_field,
            PROJECTED(values->foo_bar));
  set_field(inputs, PERSON_IDENTIFIER, &projected_person_identifier_field,
            PROJECTED(values->identifier));
  set_field(inputs, PERSON_NICKNAME, &projected_person_nickname_field,
            PROJECTED(values->nickname));
  set_field(inputs, PERSON_SCORE, &projected_person_score_field,
            PROJECTED(values->score));
  set_field(inputs, PERSON_SCORE_GTE, &projected_person_score_zugte_field,
            PROJECTED(values->score_gte));
  set_field(inputs, PERSON_BOOLEAN, &projected_person_val_bool_field,
            PROJECTED(values->boolean_value));
  set_field(inputs, PERSON_CONSTRAINED, &projected_person_val_constrained_field,
            PROJECTED(values->constrained));
  set_field(inputs, PERSON_DATE, &projected_person_val_date_field,
            PROJECTED(values->date));
  set_field(inputs, PERSON_DATETIME, &projected_person_val_datetime_field,
            PROJECTED(values->datetime));
  set_field(inputs, PERSON_DATETIME_TZ, &projected_person_val_datetime_tz_field,
            PROJECTED(values->datetime_tz));
  set_field(inputs, PERSON_DECIMAL, &projected_person_val_decimal_field,
            PROJECTED(values->decimal));
  set_field(inputs, PERSON_DOUBLE, &projected_person_val_double_field,
            PROJECTED(values->double_value));
  set_field(inputs, PERSON_DURATION, &projected_person_val_duration_field,
            PROJECTED(values->duration));
}

static int projected_text_is(const type_bridge_projected_value_t *value,
                             type_bridge_byte_view_t expected) {
  type_bridge_byte_view_t actual = {NULL, 0u};
  return type_bridge_projected_value_text(value, &actual) ==
             TYPE_BRIDGE_STATUS_OK &&
         same_view(actual, expected);
}

static int create_text_is(const projected_person_create *create,
                          const type_bridge_projected_token_v1_t *field,
                          size_t index, type_bridge_byte_view_t expected) {
  type_bridge_projected_value_t *value = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int matched =
      type_bridge_projected_create_field_value_at(
          (const type_bridge_projected_create_t *)create, field, index, &value,
          &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
      value != NULL && diagnostics == NULL && projected_text_is(value, expected);
  if (value != NULL && type_bridge_projected_value_close(&value) !=
                           TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  return matched;
}

static int create_long_is(const projected_person_create *create,
                          const type_bridge_projected_token_v1_t *field,
                          int64_t expected) {
  type_bridge_projected_value_t *value = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int64_t actual = 0;
  int matched =
      type_bridge_projected_create_field_value_at(
          (const type_bridge_projected_create_t *)create, field, 0u, &value,
          &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
      value != NULL && diagnostics == NULL &&
      type_bridge_projected_value_integer_64(value, &actual) ==
          TYPE_BRIDGE_STATUS_OK &&
      actual == expected;
  if (value != NULL && type_bridge_projected_value_close(&value) !=
                           TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  return matched;
}

static int create_scalar_values_are_exact(const projected_person_create *create) {
  type_bridge_projected_value_t *value = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  uint8_t boolean_value = 1u;
  uint64_t double_bits = 0u;
  REQUIRE(create_text_is(create, &projected_person_aliases_field, 0u,
                         VIEW("analyst")));
  REQUIRE(create_text_is(create, &projected_person_aliases_field, 1u,
                         VIEW("mathematician")));
  REQUIRE(create_long_is(create, &projected_person_foo_zubar_field, 7));
  REQUIRE(create_text_is(create, &projected_person_identifier_field, 0u,
                         VIEW("data-ada")));
  REQUIRE(create_text_is(create, &projected_person_nickname_field, 0u,
                         VIEW("Ada")));
  REQUIRE(create_long_is(create, &projected_person_score_field, 38));
  REQUIRE(create_long_is(create, &projected_person_score_zugte_field, 40));
  REQUIRE(create_long_is(create, &projected_person_val_constrained_field, 38));
  REQUIRE(create_text_is(create, &projected_person_val_date_field, 0u,
                         VIEW("2026-08-12")));
  REQUIRE(create_text_is(create, &projected_person_val_datetime_field, 0u,
                         VIEW("2026-08-12T09:30:00")));
  REQUIRE(create_text_is(create, &projected_person_val_datetime_tz_field, 0u,
                         VIEW("2026-08-12T09:30:00Z")));
  REQUIRE(create_text_is(create, &projected_person_val_decimal_field, 0u,
                         VIEW("38.5")));
  REQUIRE(create_text_is(create, &projected_person_val_duration_field, 0u,
                         VIEW("PT38S")));
  REQUIRE(type_bridge_projected_create_field_value_at(
              (const type_bridge_projected_create_t *)create,
              &projected_person_val_bool_field, 0u, &value, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          value != NULL && diagnostics == NULL &&
          type_bridge_projected_value_boolean(value, &boolean_value) ==
              TYPE_BRIDGE_STATUS_OK &&
          boolean_value == 0u);
  REQUIRE(type_bridge_projected_value_close(&value) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_projected_create_field_value_at(
              (const type_bridge_projected_create_t *)create,
              &projected_person_val_double_field, 0u, &value, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          value != NULL && diagnostics == NULL &&
          type_bridge_projected_value_double_64_bits(value, &double_bits) ==
              TYPE_BRIDGE_STATUS_OK &&
          double_bits == UINT64_C(0x4043000000000000));
  REQUIRE(type_bridge_projected_value_close(&value) == TYPE_BRIDGE_STATUS_OK);
  return 1;
}

static int hydrated_scalar_values_are_exact(const projected_person *person) {
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  projected_aliases *alias = NULL;
  projected_foo_zubar *foo_bar = NULL;
  projected_identifier *identifier = NULL;
  projected_nickname *nickname = NULL;
  projected_score *score = NULL;
  projected_score_zugte *score_gte = NULL;
  projected_val_bool *boolean_value = NULL;
  projected_val_constrained *constrained = NULL;
  projected_val_date *date = NULL;
  projected_val_datetime *datetime = NULL;
  projected_val_datetime_tz *datetime_tz = NULL;
  projected_val_decimal *decimal = NULL;
  projected_val_double *double_value = NULL;
  projected_val_duration *duration = NULL;
  type_bridge_byte_view_t text = {NULL, 0u};
  size_t count = 0u;
  int64_t integer = 0;
  uint64_t bits = 0u;
  uint8_t boolean = 1u;

  REQUIRE(projected_person_aliases_count(person, &count, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          count == 2u && diagnostics == NULL);
  REQUIRE(projected_person_aliases_at(person, 0u, &alias, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_aliases_value(alias, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("analyst")) &&
          projected_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_aliases_at(person, 1u, &alias, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_aliases_value(alias, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("mathematician")) &&
          projected_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_foo_zubar(person, &foo_bar, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_foo_zubar_value(foo_bar, &integer, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          integer == 7 &&
          projected_foo_zubar_close(&foo_bar) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_identifier(person, &identifier, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_value(identifier, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("data-ada")) &&
          projected_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_nickname(person, &nickname, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_nickname_value(nickname, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("Ada")) &&
          projected_nickname_close(&nickname) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_score(person, &score, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_score_value(score, &integer, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          integer == 38 &&
          projected_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_score_zugte(person, &score_gte, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_score_zugte_value(score_gte, &integer, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          integer == 40 &&
          projected_score_zugte_close(&score_gte) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_bool(person, &boolean_value, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_bool_value(boolean_value, &boolean, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          boolean == 0u &&
          projected_val_bool_close(&boolean_value) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_constrained(person, &constrained, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_constrained_value(constrained, &integer, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          integer == 38 &&
          projected_val_constrained_close(&constrained) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_date(person, &date, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_date_value(date, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("2026-08-12")) &&
          projected_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_datetime(person, &datetime, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_datetime_value(datetime, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("2026-08-12T09:30:00")) &&
          projected_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_datetime_tz(person, &datetime_tz,
                                           &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_datetime_tz_value(datetime_tz, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("2026-08-12T09:30:00Z")) &&
          projected_val_datetime_tz_close(&datetime_tz) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_decimal(person, &decimal, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_decimal_value(decimal, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("38.5")) &&
          projected_val_decimal_close(&decimal) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_double(person, &double_value, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_double_value(double_value, &bits, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          bits == UINT64_C(0x4043000000000000) &&
          projected_val_double_close(&double_value) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_val_duration(person, &duration, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_val_duration_value(duration, &text, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          same_view(text, VIEW("PT38S")) &&
          projected_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);
  return diagnostics == NULL;
}

static int run_constraint_rejections(
    const type_bridge_schema_package_t *package, const person_values_t *values,
    const person_fields_t *valid_fields) {
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_projected_create_t *create = NULL;
  type_bridge_projected_value_t *wrong_domain = NULL;
  projected_nickname *nickname = NULL;
  projected_val_constrained *too_large = NULL;
  projected_aliases *fourth_alias = NULL;
  type_bridge_projected_create_descriptor_v1_t descriptor = {0};
  type_bridge_projected_field_input_v1_t fields[PERSON_FIELD_COUNT + 1];
  const type_bridge_projected_value_t *values_slot[4] = {0};

  descriptor.struct_size = sizeof(descriptor);
  descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  descriptor.model = &projected_actor_model;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "model_not_constructible") &&
          close_diagnostics(&diagnostics));
  descriptor.model = &projected_counter_model;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "missing_required_field") &&
          close_diagnostics(&diagnostics));
  descriptor.model = &projected_plain_activity_model;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "missing_required_role") &&
          close_diagnostics(&diagnostics));

  nickname = (projected_nickname *)(uintptr_t)1u;
  {
    type_bridge_status_t status = projected_nickname_open(
        package, VIEW("Grace"), &nickname, &diagnostics);
    REQUIRE(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && nickname == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "values_constraint_violation") &&
            close_diagnostics(&diagnostics));
  }
  nickname = (projected_nickname *)(uintptr_t)1u;
  REQUIRE(projected_nickname_open(package, VIEW("ada"), &nickname,
                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          nickname == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "regex_constraint_violation") &&
          close_diagnostics(&diagnostics));
  too_large = (projected_val_constrained *)(uintptr_t)1u;
  REQUIRE(projected_val_constrained_open(package, 81, &too_large,
                                       &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          too_large == NULL && range_diagnostic_is_exact(diagnostics, 0) &&
          close_diagnostics(&diagnostics));
  REQUIRE(type_bridge_projected_value_string_open(
              package, &projected_score_model, VIEW("38"), &wrong_domain,
              &diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          wrong_domain == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "wrong_scalar_domain") &&
          close_diagnostics(&diagnostics));

  descriptor.model = &projected_person_model;
  descriptor.fields = fields;
  memcpy(fields, valid_fields->fields, PERSON_FIELD_COUNT * sizeof(fields[0]));
  memmove(&fields[PERSON_IDENTIFIER], &fields[PERSON_IDENTIFIER + 1],
          (PERSON_FIELD_COUNT - PERSON_IDENTIFIER - 1u) * sizeof(fields[0]));
  descriptor.field_count = PERSON_FIELD_COUNT - 1u;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "missing_required_field") &&
          close_diagnostics(&diagnostics));

  memcpy(fields, valid_fields->fields, PERSON_FIELD_COUNT * sizeof(fields[0]));
  fields[PERSON_SCORE].values = values_slot;
  values_slot[0] = PROJECTED(values->score);
  values_slot[1] = PROJECTED(values->constrained);
  fields[PERSON_SCORE].value_count = 2u;
  descriptor.field_count = PERSON_FIELD_COUNT;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "field_cardinality_violation") &&
          close_diagnostics(&diagnostics));

  REQUIRE(projected_aliases_open(package, VIEW("programmer"), &fourth_alias,
                              &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          fourth_alias != NULL && diagnostics == NULL);
  memcpy(fields, valid_fields->fields, PERSON_FIELD_COUNT * sizeof(fields[0]));
  values_slot[0] = PROJECTED(values->analyst);
  values_slot[1] = PROJECTED(values->mathematician);
  values_slot[2] = PROJECTED(values->foo_bar);
  values_slot[3] = PROJECTED(fourth_alias);
  fields[PERSON_ALIASES].values = values_slot;
  fields[PERSON_ALIASES].value_count = 4u;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "field_cardinality_violation") &&
          close_diagnostics(&diagnostics));
  REQUIRE(projected_aliases_close(&fourth_alias) == TYPE_BRIDGE_STATUS_OK);

  memcpy(fields, valid_fields->fields, PERSON_FIELD_COUNT * sizeof(fields[0]));
  values_slot[0] = PROJECTED(values->analyst);
  values_slot[1] = PROJECTED(values->analyst);
  fields[PERSON_ALIASES].values = values_slot;
  fields[PERSON_ALIASES].value_count = 2u;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  REQUIRE(type_bridge_projected_create_open_v1(package, &descriptor, &create,
                                               &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          create == NULL &&
          diagnostic_is(diagnostics,
                        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                        "ordered_distinct_duplicate") &&
          diagnostic_count_detail(diagnostics, "first_index", 0u) &&
          diagnostic_count_detail(diagnostics, "duplicate_index", 1u) &&
          close_diagnostics(&diagnostics));

  memcpy(fields, valid_fields->fields, PERSON_FIELD_COUNT * sizeof(fields[0]));
  fields[PERSON_NICKNAME].values = values_slot;
  values_slot[0] = PROJECTED(values->score);
  fields[PERSON_NICKNAME].value_count = 1u;
  create = (type_bridge_projected_create_t *)(uintptr_t)1u;
  {
    type_bridge_status_t status = type_bridge_projected_create_open_v1(
        package, &descriptor, &create, &diagnostics);
    REQUIRE(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && create == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "field_value_attribute_mismatch") &&
            close_diagnostics(&diagnostics));
  }

  {
    type_bridge_projected_field_input_v1_t field = {0};
    const type_bridge_projected_value_t *field_values[] = {
        PROJECTED(values->identifier)};
    field.struct_size = sizeof(field);
    field.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    field.field = &projected_party_party_name_field;
    field.values = field_values;
    field.value_count = 1u;
    descriptor.fields = &field;
    descriptor.field_count = 1u;
    create = (type_bridge_projected_create_t *)(uintptr_t)1u;
    {
      type_bridge_status_t status = type_bridge_projected_create_open_v1(
          package, &descriptor, &create, &diagnostics);
      REQUIRE(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT && create == NULL &&
              diagnostic_is(diagnostics,
                            TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                            "c_projected_field_owner_mismatch") &&
              close_diagnostics(&diagnostics));
    }
  }
  return 1;
}

static int reference_iid_is(const type_bridge_projected_reference_t *reference,
                            type_bridge_byte_view_t expected) {
  type_bridge_byte_view_t actual = {NULL, 0u};
  return type_bridge_projected_reference_iid(reference, &actual) ==
             TYPE_BRIDGE_STATUS_OK &&
         same_view(actual, expected);
}

static int person_ref_key_is(
    const projected_person_ref *person, type_bridge_byte_view_t expected,
    type_bridge_execution_diagnostics_t **diagnostics) {
  projected_identifier *key = NULL;
  type_bridge_byte_view_t actual = {NULL, 0u};
  int matched = projected_person_ref_identifier_key(person, &key, diagnostics) ==
                    TYPE_BRIDGE_STATUS_OK &&
                projected_identifier_value(key, &actual, diagnostics) ==
                    TYPE_BRIDGE_STATUS_OK &&
                same_view(actual, expected);
  if (key != NULL &&
      projected_identifier_close(&key) != TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  return matched;
}

static type_bridge_status_t open_full_reference(
    const type_bridge_schema_package_t *package,
    const type_bridge_projected_token_v1_t *model,
    const type_bridge_projected_token_v1_t *key_field,
    const type_bridge_projected_value_t *key, type_bridge_byte_view_t iid,
    type_bridge_projected_reference_t **reference,
    type_bridge_execution_diagnostics_t **diagnostics) {
  const type_bridge_projected_value_t *values[] = {key};
  type_bridge_projected_field_input_v1_t field = {0};
  type_bridge_projected_reference_descriptor_v1_t descriptor = {0};
  field.struct_size = sizeof(field);
  field.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  field.field = key_field;
  field.values = values;
  field.value_count = 1u;
  descriptor.struct_size = sizeof(descriptor);
  descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  descriptor.model = model;
  descriptor.iid = iid;
  descriptor.keys = &field;
  descriptor.key_count = 1u;
  return type_bridge_projected_reference_open_v1(
      package, &descriptor, reference, diagnostics);
}

static int create_role_iid_is(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *role, size_t index,
    type_bridge_byte_view_t expected) {
  type_bridge_projected_reference_t *reference = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int matched =
      type_bridge_projected_create_role_reference_at(
          create, role, index, &reference, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK &&
      reference != NULL && diagnostics == NULL &&
      reference_iid_is(reference, expected);
  if (reference != NULL && type_bridge_projected_reference_close(&reference) !=
                               TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  return matched;
}

static int create_role_string_key_is(
    const type_bridge_projected_create_t *create,
    const type_bridge_projected_token_v1_t *role, size_t index,
    const type_bridge_projected_token_v1_t *key_field,
    type_bridge_byte_view_t expected) {
  type_bridge_projected_reference_t *reference = NULL;
  type_bridge_projected_value_t *key = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int matched =
      type_bridge_projected_create_role_reference_at(
          create, role, index, &reference, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK &&
      type_bridge_projected_reference_key(reference, key_field, &key,
                                          &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK &&
      projected_text_is(key, expected);
  if (key != NULL &&
      type_bridge_projected_value_close(&key) != TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  if (reference != NULL && type_bridge_projected_reference_close(&reference) !=
                               TYPE_BRIDGE_STATUS_OK) {
    return 0;
  }
  return matched && diagnostics == NULL;
}

static int interaction_hydration_is_exact(
    const type_bridge_schema_package_t *package,
    const projected_identifier *identifier,
    const type_bridge_projected_reference_t *actor_reference,
    const type_bridge_projected_reference_t *target_reference,
    type_bridge_byte_view_t iid, int expected_actor_kind) {
  const type_bridge_projected_value_t *identifier_values[] = {
      PROJECTED(identifier)};
  const type_bridge_projected_reference_t *actor_references[] = {
      actor_reference};
  const type_bridge_projected_reference_t *target_references[] = {
      target_reference};
  type_bridge_projected_field_input_v1_t field = {0};
  type_bridge_projected_role_input_v1_t roles[2] = {0};
  type_bridge_projected_thing_descriptor_v1_t descriptor = {0};
  type_bridge_projected_thing_t *thing = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  projected_interaction_actor_player *actor = NULL;
  int matched = 0;

  field.struct_size = sizeof(field);
  field.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  field.field = &projected_interaction_identifier_field;
  field.values = identifier_values;
  field.value_count = 1u;
  roles[0].struct_size = sizeof(roles[0]);
  roles[0].version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  roles[0].role = &projected_interaction_target_role;
  roles[0].references = target_references;
  roles[0].reference_count = 1u;
  roles[1].struct_size = sizeof(roles[1]);
  roles[1].version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  roles[1].role = &projected_interaction_actor_role;
  roles[1].references = actor_references;
  roles[1].reference_count = actor_reference == NULL ? 0u : 1u;
  descriptor.struct_size = sizeof(descriptor);
  descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
  descriptor.model = &projected_interaction_model;
  descriptor.iid = iid;
  descriptor.fields = &field;
  descriptor.field_count = 1u;
  descriptor.roles = roles;
  descriptor.role_count = actor_reference == NULL ? 1u : 2u;
  if (type_bridge_projected_thing_open_v1(package, &descriptor, &thing,
                                          &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK ||
      thing == NULL || diagnostics != NULL ||
      projected_interaction_actor((const projected_interaction *)thing, &actor,
                               &diagnostics) != TYPE_BRIDGE_STATUS_OK) {
    goto close;
  }
  if (expected_actor_kind == 0) {
    matched = actor == NULL;
  } else if (expected_actor_kind == 1) {
    projected_person_ref *person = NULL;
    matched = actor != NULL &&
              projected_interaction_actor_player_as_person(
                  actor, &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
              person_ref_key_is(person, VIEW("data-ada"), &diagnostics);
    if (person != NULL &&
        projected_person_ref_close(&person) != TYPE_BRIDGE_STATUS_OK) {
      matched = 0;
    }
  } else if (expected_actor_kind == 2) {
    projected_robot_ref *robot = NULL;
    projected_robot_id *key = NULL;
    int64_t value = 0;
    matched = actor != NULL &&
              projected_interaction_actor_player_as_robot(
                  actor, &robot, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
              projected_robot_ref_robot_id_key(robot, &key, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              projected_robot_id_value(key, &value, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              value == 7;
    if (key != NULL && projected_robot_id_close(&key) != TYPE_BRIDGE_STATUS_OK) {
      matched = 0;
    }
    if (robot != NULL &&
        projected_robot_ref_close(&robot) != TYPE_BRIDGE_STATUS_OK) {
      matched = 0;
    }
  }

close:
  if (actor != NULL &&
      projected_interaction_actor_player_close(&actor) != TYPE_BRIDGE_STATUS_OK) {
    matched = 0;
  }
  if (thing != NULL &&
      type_bridge_projected_thing_close(&thing) != TYPE_BRIDGE_STATUS_OK) {
    matched = 0;
  }
  return matched && diagnostics == NULL;
}

static int run_role_and_package_evidence(
    const type_bridge_schema_package_t *package,
    const type_bridge_schema_package_t *foreign_package,
    const projected_person *local_person, const person_values_t *person_values) {
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  projected_person_ref *ada = NULL;
  projected_person_ref *dana = NULL;
  projected_identifier *dana_key = NULL;
  projected_robot_id *robot_key = NULL;
  projected_robot_id *negative_robot_key = NULL;
  projected_robot_ref *robot = NULL;
  projected_robot_ref *negative_robot = NULL;
  projected_plain_activity_participant_player *plain_player = NULL;
  projected_plain_activity_create *plain_create = NULL;
  type_bridge_projected_thing_t *plain_thing = NULL;
  projected_network_link_participant_player *ada_participant = NULL;
  projected_network_link_participant_player *dana_participant = NULL;
  projected_network_link_create *network_create = NULL;
  type_bridge_projected_thing_t *network_thing = NULL;
  projected_interaction_target_player *target = NULL;
  projected_interaction_actor_player *person_actor = NULL;
  projected_interaction_actor_player *robot_actor = NULL;
  projected_interaction_create *interaction_create = NULL;
  projected_event_ref *event = NULL;
  projected_container_item_player *event_item = NULL;
  projected_container_create *container_create = NULL;
  type_bridge_projected_thing_t *container_thing = NULL;
  projected_identifier *interaction_person_identifier = NULL;
  projected_identifier *interaction_robot_identifier = NULL;
  projected_identifier *interaction_absent_identifier = NULL;
  projected_identifier *network_identifier = NULL;

  REQUIRE(open_full_reference(
              package, &projected_person_model, &projected_person_identifier_field,
              PROJECTED(person_values->identifier), VIEW("0x01"),
              (type_bridge_projected_reference_t **)&ada, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          ada != NULL && diagnostics == NULL);
  REQUIRE(projected_identifier_open(package, VIEW("data-dana"), &dana_key,
                                 &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          open_full_reference(
              package, &projected_person_model, &projected_person_identifier_field,
              PROJECTED(dana_key), VIEW("0x02"),
              (type_bridge_projected_reference_t **)&dana, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  {
    projected_identifier *key = NULL;
    type_bridge_byte_view_t text = {NULL, 0u};
    REQUIRE(projected_person_ref_identifier_key(ada, &key, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_identifier_value(key, &text, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            same_view(text, VIEW("data-ada")) &&
            projected_identifier_close(&key) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(projected_person_ref_identifier_key(dana, &key, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_identifier_value(key, &text, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            same_view(text, VIEW("data-dana")) &&
            projected_identifier_close(&key) == TYPE_BRIDGE_STATUS_OK);
  }
  REQUIRE(projected_robot_id_open(package, 7, &robot_key, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          open_full_reference(
              package, &projected_robot_model, &projected_robot_robot_id_field,
              PROJECTED(robot_key), VIEW("0x07"),
              (type_bridge_projected_reference_t **)&robot, &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_robot_id_open(package, -7, &negative_robot_key,
                                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          open_full_reference(
              package, &projected_robot_model, &projected_robot_robot_id_field,
              PROJECTED(negative_robot_key), VIEW("0x08"),
              (type_bridge_projected_reference_t **)&negative_robot,
              &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  {
    type_bridge_projected_value_t *key = NULL;
    int64_t actual = 0;
    REQUIRE(type_bridge_projected_reference_key(
                REFERENCE(robot), &projected_robot_robot_id_field, &key, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            type_bridge_projected_value_integer_64(key, &actual) ==
                TYPE_BRIDGE_STATUS_OK &&
            actual == 7 &&
            type_bridge_projected_value_close(&key) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(type_bridge_projected_reference_key(
                REFERENCE(negative_robot), &projected_robot_robot_id_field, &key,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            type_bridge_projected_value_integer_64(key, &actual) ==
                TYPE_BRIDGE_STATUS_OK &&
            actual == -7 &&
            type_bridge_projected_value_close(&key) == TYPE_BRIDGE_STATUS_OK);
  }

  {
    const type_bridge_projected_reference_t *robot_reference[] = {
        REFERENCE(robot)};
    const type_bridge_projected_reference_t *person_reference[] = {
        REFERENCE(ada)};
    type_bridge_projected_role_input_v1_t role = {0};
    type_bridge_projected_create_descriptor_v1_t descriptor = {0};
    type_bridge_projected_create_t *rejected =
        (type_bridge_projected_create_t *)(uintptr_t)1u;
    role.struct_size = sizeof(role);
    role.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    role.role = &projected_plain_activity_participant_role;
    role.references = robot_reference;
    role.reference_count = 1u;
    descriptor.struct_size = sizeof(descriptor);
    descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    descriptor.model = &projected_plain_activity_model;
    descriptor.roles = &role;
    descriptor.role_count = 1u;
    REQUIRE(type_bridge_projected_create_open_v1(
                package, &descriptor, &rejected, &diagnostics) ==
                TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
            rejected == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "role_player_not_accepted") &&
            close_diagnostics(&diagnostics));
    role.role = &projected_event_subject_role;
    descriptor.model = &projected_event_model;
    rejected = (type_bridge_projected_create_t *)(uintptr_t)1u;
    REQUIRE(type_bridge_projected_create_open_v1(
                package, &descriptor, &rejected, &diagnostics) ==
                TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
            rejected == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "role_player_not_accepted") &&
            close_diagnostics(&diagnostics));
    role.role = &projected_membership_member_role;
    role.references = person_reference;
    descriptor.model = &projected_employment_model;
    rejected = (type_bridge_projected_create_t *)(uintptr_t)1u;
    REQUIRE(type_bridge_projected_create_open_v1(
                package, &descriptor, &rejected, &diagnostics) ==
                TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
            rejected == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "c_projected_role_owner_mismatch") &&
            close_diagnostics(&diagnostics));
  }

  REQUIRE(projected_plain_activity_participant_player_from_person(
              ada, &plain_player, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  {
    projected_plain_activity_create_args_v1_t args = {0};
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.role_participant = plain_player;
    REQUIRE(projected_plain_activity_create_open(
                package, &args, &plain_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            create_role_string_key_is(
                (const type_bridge_projected_create_t *)plain_create,
                &projected_plain_activity_participant_role, 0u,
                &projected_person_identifier_field, VIEW("data-ada")));
  }
  {
    const type_bridge_projected_reference_t *references[] = {REFERENCE(ada)};
    type_bridge_projected_role_input_v1_t role = {0};
    type_bridge_projected_thing_descriptor_v1_t descriptor = {0};
    role.struct_size = sizeof(role);
    role.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    role.role = &projected_plain_activity_participant_role;
    role.references = references;
    role.reference_count = 1u;
    descriptor.struct_size = sizeof(descriptor);
    descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    descriptor.model = &projected_plain_activity_model;
    descriptor.iid = VIEW("0x20");
    descriptor.roles = &role;
    descriptor.role_count = 1u;
    REQUIRE(type_bridge_projected_thing_open_v1(
                package, &descriptor, &plain_thing, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    projected_plain_activity_participant_player *hydrated = NULL;
    projected_person_ref *person = NULL;
    REQUIRE(projected_plain_activity_participant(
                (const projected_plain_activity *)plain_thing, &hydrated,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_plain_activity_participant_player_as_person(
                hydrated, &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            person_ref_key_is(person, VIEW("data-ada"), &diagnostics) &&
            projected_person_ref_close(&person) == TYPE_BRIDGE_STATUS_OK &&
            projected_plain_activity_participant_player_close(&hydrated) ==
                TYPE_BRIDGE_STATUS_OK);
  }

  REQUIRE(projected_network_link_participant_player_from_person(
              ada, &ada_participant, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_network_link_participant_player_from_person(
              dana, &dana_participant, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_identifier_open(package, VIEW("data-link-forward"),
                                 &network_identifier, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  {
    const projected_network_link_participant_player *players[] = {
        ada_participant, dana_participant};
    projected_network_link_create_role_participant_chunks_v1_t chunk = {0};
    projected_network_link_create_args_v1_t args = {0};
    projected_network_link_origin_player *origin = NULL;
    projected_network_link_destination_player *destination = NULL;
    REQUIRE(projected_network_link_origin_player_from_person(
                ada, &origin, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_destination_player_from_person(
                dana, &destination, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    chunk.struct_size = sizeof(chunk);
    chunk.version = PROJECTED_CREATE_ARGS_VERSION;
    chunk.values = players;
    chunk.count = 2u;
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.field_identifier = network_identifier;
    args.role_origin = origin;
    args.role_destination = destination;
    args.role_participant_chunks = &chunk;
    REQUIRE(projected_network_link_create_open(
                package, &args, &network_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            create_role_string_key_is(
                (const type_bridge_projected_create_t *)network_create,
                &projected_network_link_participant_role, 0u,
                &projected_person_identifier_field, VIEW("data-ada")) &&
            create_role_string_key_is(
                (const type_bridge_projected_create_t *)network_create,
                &projected_network_link_participant_role, 1u,
                &projected_person_identifier_field, VIEW("data-dana")) &&
            projected_network_link_destination_player_close(&destination) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_origin_player_close(&origin) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    const type_bridge_projected_value_t *identifier_values[] = {
        PROJECTED(network_identifier)};
    const type_bridge_projected_reference_t *participants[] = {REFERENCE(ada),
                                                                REFERENCE(dana)};
    const type_bridge_projected_reference_t *origin[] = {REFERENCE(ada)};
    const type_bridge_projected_reference_t *destination[] = {REFERENCE(dana)};
    type_bridge_projected_field_input_v1_t field = {0};
    type_bridge_projected_role_input_v1_t roles[3] = {0};
    type_bridge_projected_thing_descriptor_v1_t descriptor = {0};
    field.struct_size = sizeof(field);
    field.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    field.field = &projected_network_link_identifier_field;
    field.values = identifier_values;
    field.value_count = 1u;
    roles[0].struct_size = sizeof(roles[0]);
    roles[0].version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    roles[0].role = &projected_network_link_origin_role;
    roles[0].references = origin;
    roles[0].reference_count = 1u;
    roles[1].struct_size = sizeof(roles[1]);
    roles[1].version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    roles[1].role = &projected_network_link_destination_role;
    roles[1].references = destination;
    roles[1].reference_count = 1u;
    roles[2].struct_size = sizeof(roles[2]);
    roles[2].version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    roles[2].role = &projected_network_link_participant_role;
    roles[2].references = participants;
    roles[2].reference_count = 2u;
    descriptor.struct_size = sizeof(descriptor);
    descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    descriptor.model = &projected_network_link_model;
    descriptor.iid = VIEW("0x30");
    descriptor.fields = &field;
    descriptor.field_count = 1u;
    descriptor.roles = roles;
    descriptor.role_count = 3u;
    REQUIRE(type_bridge_projected_thing_open_v1(
                package, &descriptor, &network_thing, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    size_t count = 0u;
    projected_network_link_participant_player *player = NULL;
    projected_person_ref *person = NULL;
    REQUIRE(projected_network_link_participant_count(
                (const projected_network_link *)network_thing, &count,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            count == 2u);
    REQUIRE(projected_network_link_participant_at(
                (const projected_network_link *)network_thing, 0u, &player,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_participant_player_as_person(
                player, &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            person_ref_key_is(person, VIEW("data-ada"), &diagnostics) &&
            projected_person_ref_close(&person) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_participant_player_close(&player) ==
                TYPE_BRIDGE_STATUS_OK);
    REQUIRE(projected_network_link_participant_at(
                (const projected_network_link *)network_thing, 1u, &player,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_participant_player_as_person(
                player, &person, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            person_ref_key_is(person, VIEW("data-dana"), &diagnostics) &&
            projected_person_ref_close(&person) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_participant_player_close(&player) ==
                TYPE_BRIDGE_STATUS_OK);
  }
  {
    const projected_network_link_participant_player *duplicates[] = {
        ada_participant, ada_participant};
    projected_network_link_create_role_participant_chunks_v1_t chunk = {0};
    projected_network_link_create_args_v1_t args = {0};
    projected_network_link_create *duplicate =
        (projected_network_link_create *)(uintptr_t)1u;
    projected_network_link_origin_player *origin = NULL;
    projected_network_link_destination_player *destination = NULL;
    REQUIRE(projected_network_link_origin_player_from_person(
                ada, &origin, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_destination_player_from_person(
                dana, &destination, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    chunk.struct_size = sizeof(chunk);
    chunk.version = PROJECTED_CREATE_ARGS_VERSION;
    chunk.values = duplicates;
    chunk.count = 2u;
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.field_identifier = network_identifier;
    args.role_origin = origin;
    args.role_destination = destination;
    args.role_participant_chunks = &chunk;
    REQUIRE(projected_network_link_create_open(
                package, &args, &duplicate, &diagnostics) ==
                TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
            duplicate == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                          "ordered_distinct_duplicate") &&
            diagnostic_count_detail(diagnostics, "first_index", 0u) &&
            diagnostic_count_detail(diagnostics, "duplicate_index", 1u) &&
            close_diagnostics(&diagnostics) &&
            projected_network_link_destination_player_close(&destination) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_network_link_origin_player_close(&origin) ==
                TYPE_BRIDGE_STATUS_OK);
  }

  REQUIRE(projected_interaction_target_player_from_person(
              dana, &target, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_actor_player_from_person(
              ada, &person_actor, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_actor_player_from_robot(
              robot, &robot_actor, &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_open(package, VIEW("interaction-person"),
                                 &interaction_person_identifier,
                                 &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_open(package, VIEW("interaction-robot"),
                                 &interaction_robot_identifier,
                                 &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_open(package, VIEW("interaction-absent"),
                                 &interaction_absent_identifier,
                                 &diagnostics) ==
              TYPE_BRIDGE_STATUS_OK);
  {
    projected_interaction_create_args_v1_t args = {0};
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.field_identifier = interaction_person_identifier;
    args.role_actor = person_actor;
    args.role_target = target;
    REQUIRE(projected_interaction_create_open(
                package, &args, &interaction_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            create_role_string_key_is(
                (const type_bridge_projected_create_t *)interaction_create,
                &projected_interaction_actor_role, 0u,
                &projected_person_identifier_field, VIEW("data-ada")));
    REQUIRE(projected_interaction_create_close(&interaction_create) ==
            TYPE_BRIDGE_STATUS_OK);
    args.field_identifier = interaction_robot_identifier;
    args.role_actor = robot_actor;
    REQUIRE(projected_interaction_create_open(
                package, &args, &interaction_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
    {
      type_bridge_projected_reference_t *reference = NULL;
      type_bridge_projected_value_t *key = NULL;
      int64_t actual = 0;
      REQUIRE(type_bridge_projected_create_role_reference_at(
                  (const type_bridge_projected_create_t *)interaction_create,
                  &projected_interaction_actor_role, 0u, &reference,
                  &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
              type_bridge_projected_reference_key(
                  reference, &projected_robot_robot_id_field, &key, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              type_bridge_projected_value_integer_64(key, &actual) ==
                  TYPE_BRIDGE_STATUS_OK &&
              actual == 7 &&
              type_bridge_projected_value_close(&key) ==
                  TYPE_BRIDGE_STATUS_OK &&
              type_bridge_projected_reference_close(&reference) ==
                  TYPE_BRIDGE_STATUS_OK);
    }
    REQUIRE(projected_interaction_create_close(&interaction_create) ==
            TYPE_BRIDGE_STATUS_OK);
    args.field_identifier = interaction_absent_identifier;
    args.role_actor = NULL;
    REQUIRE(projected_interaction_create_open(
                package, &args, &interaction_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK);
    {
      size_t count = 1u;
      REQUIRE(type_bridge_projected_create_role_count(
                  (const type_bridge_projected_create_t *)interaction_create,
                  &projected_interaction_actor_role, &count, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              count == 0u);
    }
  }
  REQUIRE(interaction_hydration_is_exact(
              package, interaction_person_identifier, REFERENCE(ada),
              REFERENCE(dana), VIEW("0x40"), 1) &&
          interaction_hydration_is_exact(
              package, interaction_robot_identifier, REFERENCE(robot),
              REFERENCE(dana), VIEW("0x41"), 2) &&
          interaction_hydration_is_exact(
              package, interaction_absent_identifier, NULL, REFERENCE(dana),
              VIEW("0x42"), 0));

  REQUIRE(projected_event_ref_from_iid(package, VIEW("0x50"), &event,
                                    &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
          projected_container_item_player_from_event(
              event, &event_item, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  {
    const projected_container_item_player *items[] = {event_item};
    projected_container_create_role_item_chunks_v1_t chunk = {0};
    projected_container_create_args_v1_t args = {0};
    chunk.struct_size = sizeof(chunk);
    chunk.version = PROJECTED_CREATE_ARGS_VERSION;
    chunk.values = items;
    chunk.count = 1u;
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.role_item_chunks = &chunk;
    REQUIRE(projected_container_create_open(
                package, &args, &container_create, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            create_role_iid_is(
                (const type_bridge_projected_create_t *)container_create,
                &projected_container_item_role, 0u, VIEW("0x50")));
    {
      projected_event_ref *overflow_events[2] = {NULL, NULL};
      projected_container_item_player *overflow_items[2] = {NULL, NULL};
      const type_bridge_byte_view_t overflow_iids[] = {VIEW("0x51"), VIEW("0x52")};
      for (size_t index = 0u; index < 2u; ++index) {
        REQUIRE(projected_event_ref_from_iid(
                    package, overflow_iids[index], &overflow_events[index],
                    &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
                projected_container_item_player_from_event(
                    overflow_events[index], &overflow_items[index],
                    &diagnostics) == TYPE_BRIDGE_STATUS_OK);
      }
      const projected_container_item_player *too_many[] = {
          event_item, overflow_items[0], overflow_items[1]};
      projected_container_create *rejected =
          (projected_container_create *)(uintptr_t)1u;
      chunk.values = too_many;
      chunk.count = 3u;
      REQUIRE(projected_container_create_open(
                  package, &args, &rejected, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
              rejected == NULL &&
              diagnostic_is(diagnostics,
                            TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                            "role_cardinality_violation") &&
              close_diagnostics(&diagnostics));
      for (size_t index = 0u; index < 2u; ++index) {
        REQUIRE(projected_container_item_player_close(&overflow_items[index]) ==
                    TYPE_BRIDGE_STATUS_OK &&
                projected_event_ref_close(&overflow_events[index]) ==
                    TYPE_BRIDGE_STATUS_OK);
      }
    }
  }
  {
    const type_bridge_projected_reference_t *references[] = {REFERENCE(event)};
    type_bridge_projected_role_input_v1_t role = {0};
    type_bridge_projected_thing_descriptor_v1_t descriptor = {0};
    size_t count = 0u;
    projected_container_item_player *item = NULL;
    projected_event_ref *hydrated_event = NULL;
    role.struct_size = sizeof(role);
    role.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    role.role = &projected_container_item_role;
    role.references = references;
    role.reference_count = 1u;
    descriptor.struct_size = sizeof(descriptor);
    descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    descriptor.model = &projected_container_model;
    descriptor.iid = VIEW("0x51");
    descriptor.roles = &role;
    descriptor.role_count = 1u;
    REQUIRE(type_bridge_projected_thing_open_v1(
                package, &descriptor, &container_thing, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_container_item_count(
                (const projected_container *)container_thing, &count,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            count == 1u &&
            projected_container_item_at(
                (const projected_container *)container_thing, 0u, &item,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_container_item_player_as_event(
                item, &hydrated_event, &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            reference_iid_is(REFERENCE(hydrated_event), VIEW("0x50")) &&
            projected_event_ref_close(&hydrated_event) == TYPE_BRIDGE_STATUS_OK &&
            projected_container_item_player_close(&item) ==
                TYPE_BRIDGE_STATUS_OK);
  }

  {
    projected_foreign_identifier *foreign_key = NULL;
    projected_foreign_person_ref *foreign_person = NULL;
    projected_plain_activity_participant_player *rejected =
        (projected_plain_activity_participant_player *)(uintptr_t)1u;
    size_t count = SIZE_MAX;
    REQUIRE(projected_foreign_identifier_open(
                foreign_package, VIEW("foreign-person"), &foreign_key,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
            projected_foreign_person_ref_from_key(
                foreign_package, foreign_key, &foreign_person,
                &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    REQUIRE(projected_plain_activity_participant_player_from_person(
                (const projected_person_ref *)foreign_person, &rejected,
                &diagnostics) == TYPE_BRIDGE_STATUS_EXECUTION_FAILED &&
            rejected == NULL &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INTEGRITY,
                          "generated_token_package_mismatch") &&
            close_diagnostics(&diagnostics));
    REQUIRE(projected_foreign_person_aliases_count(
                (const projected_foreign_person *)local_person, &count,
                &diagnostics) == TYPE_BRIDGE_STATUS_EXECUTION_FAILED &&
            count == 0u &&
            diagnostic_is(diagnostics,
                          TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INTEGRITY,
                          "generated_token_package_mismatch") &&
            close_diagnostics(&diagnostics));
    {
      /* The local package's public decode refuses a foreign package's
       * record by its schema identity, before any value is published. */
      type_bridge_canonical_bytes_t *record = NULL;
      type_bridge_byte_view_t record_view = {0};
      projected_identifier *decoded = NULL;
      REQUIRE(projected_foreign_identifier_canonical_encode(
                  foreign_key, &record, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_OK &&
              type_bridge_canonical_bytes_view(record, &record_view) ==
                  TYPE_BRIDGE_STATUS_OK);
      REQUIRE(projected_identifier_canonical_decode(
                  package, record_view, &decoded, &diagnostics) ==
                  TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
              decoded == NULL &&
              diagnostic_is(diagnostics,
                            TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_INPUT,
                            "projected_record_schema_mismatch") &&
              close_diagnostics(&diagnostics) &&
              type_bridge_canonical_bytes_close(&record) ==
                  TYPE_BRIDGE_STATUS_OK);
    }
    REQUIRE(projected_foreign_person_ref_close(&foreign_person) ==
                TYPE_BRIDGE_STATUS_OK &&
            projected_foreign_identifier_close(&foreign_key) ==
                TYPE_BRIDGE_STATUS_OK);
  }

  REQUIRE(projected_container_create_close(&container_create) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_projected_thing_close(&container_thing) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_container_item_player_close(&event_item) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_event_ref_close(&event) == TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_create_close(&interaction_create) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_close(&interaction_absent_identifier) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_close(&interaction_robot_identifier) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_close(&interaction_person_identifier) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_actor_player_close(&robot_actor) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_actor_player_close(&person_actor) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_interaction_target_player_close(&target) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_projected_thing_close(&network_thing) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_network_link_create_close(&network_create) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_close(&network_identifier) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_network_link_participant_player_close(&dana_participant) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_network_link_participant_player_close(&ada_participant) ==
              TYPE_BRIDGE_STATUS_OK &&
          type_bridge_projected_thing_close(&plain_thing) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_plain_activity_create_close(&plain_create) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_plain_activity_participant_player_close(&plain_player) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_robot_ref_close(&negative_robot) == TYPE_BRIDGE_STATUS_OK &&
          projected_robot_ref_close(&robot) == TYPE_BRIDGE_STATUS_OK &&
          projected_robot_id_close(&negative_robot_key) ==
              TYPE_BRIDGE_STATUS_OK &&
          projected_robot_id_close(&robot_key) == TYPE_BRIDGE_STATUS_OK &&
          projected_person_ref_close(&dana) == TYPE_BRIDGE_STATUS_OK &&
          projected_identifier_close(&dana_key) == TYPE_BRIDGE_STATUS_OK &&
          projected_person_ref_close(&ada) == TYPE_BRIDGE_STATUS_OK &&
          diagnostics == NULL);
  return 1;
}

static int run_projection_evidence(type_bridge_byte_view_t out_of_range_create) {
  type_bridge_schema_package_t *package = NULL;
  type_bridge_schema_package_t *foreign_package = NULL;
  type_bridge_execution_diagnostics_t *package_diagnostics = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  person_values_t values;
  person_fields_t person_fields;
  projected_person_create *person_create = NULL;
  type_bridge_projected_thing_t *person_thing = NULL;

  REQUIRE(projected_schema_package_open(&package, &package_diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          package != NULL && package_diagnostics == NULL);
  REQUIRE(projected_foreign_schema_package_open(&foreign_package,
                                             &package_diagnostics) ==
              TYPE_BRIDGE_STATUS_OK &&
          foreign_package != NULL && package_diagnostics == NULL);
  REQUIRE(projected_person_create_canonical_decode(
              package, out_of_range_create, &person_create, &diagnostics) ==
              TYPE_BRIDGE_STATUS_INVALID_ARGUMENT &&
          person_create == NULL && range_diagnostic_is_exact(diagnostics, 1) &&
          close_diagnostics(&diagnostics));
  REQUIRE(open_person_values(package, &values, &diagnostics));
  REQUIRE(diagnostics == NULL);
  init_person_fields(&person_fields, &values);

  {
    const projected_aliases *aliases[] = {values.analyst,
                                       values.mathematician};
    projected_person_create_field_aliases_chunks_v1_t aliases_chunk = {0};
    projected_person_create_args_v1_t args = {0};
    aliases_chunk.struct_size = sizeof(aliases_chunk);
    aliases_chunk.version = PROJECTED_CREATE_ARGS_VERSION;
    aliases_chunk.values = aliases;
    aliases_chunk.count = 2u;
    args.struct_size = sizeof(args);
    args.version = PROJECTED_CREATE_ARGS_VERSION;
    args.field_aliases_chunks = &aliases_chunk;
    args.field_foo_zubar = values.foo_bar;
    args.field_identifier = values.identifier;
    args.field_nickname = values.nickname;
    args.field_score = values.score;
    args.field_score_zugte = values.score_gte;
    args.field_val_bool = values.boolean_value;
    args.field_val_constrained = values.constrained;
    args.field_val_date = values.date;
    args.field_val_datetime = values.datetime;
    args.field_val_datetime_tz = values.datetime_tz;
    args.field_val_decimal = values.decimal;
    args.field_val_double = values.double_value;
    args.field_val_duration = values.duration;
    REQUIRE(projected_person_create_open(package, &args, &person_create,
                                      &diagnostics) ==
                TYPE_BRIDGE_STATUS_OK &&
            person_create != NULL && diagnostics == NULL);
  }
  REQUIRE(create_scalar_values_are_exact(person_create));

  {
    type_bridge_projected_thing_descriptor_v1_t descriptor = {0};
    type_bridge_status_t status;
    descriptor.struct_size = sizeof(descriptor);
    descriptor.version = TYPE_BRIDGE_PROJECTED_MODEL_INPUT_VERSION;
    descriptor.model = &projected_person_model;
    descriptor.iid = VIEW("0x01");
    descriptor.fields = person_fields.fields;
    descriptor.field_count = PERSON_FIELD_COUNT;
    status = type_bridge_projected_thing_open_v1(
        package, &descriptor, &person_thing, &diagnostics);
    if (status != TYPE_BRIDGE_STATUS_OK) {
      type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
      if (diagnostics != NULL &&
          type_bridge_execution_diagnostics_get_v1(
              diagnostics, 0u, &diagnostic) == TYPE_BRIDGE_STATUS_OK) {
        fprintf(stderr, "hydration rejected with %.*s\n",
                (int)diagnostic.code.length, diagnostic.code.data);
      }
    }
    REQUIRE(status == TYPE_BRIDGE_STATUS_OK &&
            person_thing != NULL && diagnostics == NULL);
  }
  REQUIRE(hydrated_scalar_values_are_exact((const projected_person *)person_thing));
  REQUIRE(run_constraint_rejections(package, &values, &person_fields));
  REQUIRE(run_role_and_package_evidence(
      package, foreign_package, (const projected_person *)person_thing, &values));

  REQUIRE(type_bridge_projected_thing_close(&person_thing) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(projected_person_create_close(&person_create) == TYPE_BRIDGE_STATUS_OK);
  REQUIRE(close_person_values(&values));
  REQUIRE(type_bridge_schema_package_close(&foreign_package) ==
          TYPE_BRIDGE_STATUS_OK);
  REQUIRE(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  return package == NULL && foreign_package == NULL && diagnostics == NULL;
}

int main(int argc, char **argv) {
  CHECK(argc == 2);
  type_bridge_byte_view_t record = {(const uint8_t *)argv[1], strlen(argv[1])};
  CHECK(run_projection_evidence(record));
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tcanonical_scalar_values\t{\"authored\":{\"boolean\":{\"kind\":\"boolean\",\"value\":false},\"date\":{\"kind\":\"date\",\"value\":\"2026-08-12\"},\"datetime\":{\"kind\":\"datetime\",\"value\":\"2026-08-12T09:30:00\"},\"datetime_tz\":{\"kind\":\"datetime_tz\",\"value\":\"2026-08-12T09:30:00Z\"},\"decimal\":{\"kind\":\"decimal\",\"value\":\"38.5\"},\"double\":{\"bits\":\"4043000000000000\",\"kind\":\"double\"},\"duration\":{\"kind\":\"duration\",\"value\":\"PT38S\"},\"long\":{\"kind\":\"long\",\"value\":\"38\"},\"string\":{\"kind\":\"string\",\"value\":\"Ada\"}},\"constructed\":{\"boolean\":{\"kind\":\"boolean\",\"value\":false},\"date\":{\"kind\":\"date\",\"value\":\"2026-08-12\"},\"datetime\":{\"kind\":\"datetime\",\"value\":\"2026-08-12T09:30:00\"},\"datetime_tz\":{\"kind\":\"datetime_tz\",\"value\":\"2026-08-12T09:30:00Z\"},\"decimal\":{\"kind\":\"decimal\",\"value\":\"38.5\"},\"double\":{\"bits\":\"4043000000000000\",\"kind\":\"double\"},\"duration\":{\"kind\":\"duration\",\"value\":\"PT38S\"},\"long\":{\"kind\":\"long\",\"value\":\"38\"},\"string\":{\"kind\":\"string\",\"value\":\"Ada\"}},\"hydrated\":{\"boolean\":{\"kind\":\"boolean\",\"value\":false},\"date\":{\"kind\":\"date\",\"value\":\"2026-08-12\"},\"datetime\":{\"kind\":\"datetime\",\"value\":\"2026-08-12T09:30:00\"},\"datetime_tz\":{\"kind\":\"datetime_tz\",\"value\":\"2026-08-12T09:30:00Z\"},\"decimal\":{\"kind\":\"decimal\",\"value\":\"38.5\"},\"double\":{\"bits\":\"4043000000000000\",\"kind\":\"double\"},\"duration\":{\"kind\":\"duration\",\"value\":\"PT38S\"},\"long\":{\"kind\":\"long\",\"value\":\"38\"},\"string\":{\"kind\":\"string\",\"value\":\"Ada\"}}}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tfield_name_identity\t{\"generated_tokens\":[{\"binding_name\":\"foo__bar\",\"canonical_attribute\":\"attribute:foo__bar\",\"canonical_owner\":\"entity:person\",\"owns_fact\":\"person:foo__bar\"},{\"binding_name\":\"score__gte\",\"canonical_attribute\":\"attribute:score__gte\",\"canonical_owner\":\"entity:person\",\"owns_fact\":\"person:score__gte\"}],\"package_branded\":true,\"token_identities_distinct\":true}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tinherited_relation_role\t{\"constructed\":true,\"hydrated\":true,\"inherited_relation\":\"base-activity\",\"inherited_role\":\"participant\",\"model\":\"plain-activity\",\"player_model\":\"person\",\"role_identity_preserved\":true}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tinteger_key_polymorphic_role\t{\"absent\":{\"relation_ref\":\"interaction-absent\",\"role_present\":false,\"round_trip_exact\":true},\"integer_keys\":[{\"model\":\"robot\",\"round_trip_exact\":true,\"sign\":\"negative\",\"value\":\"-7\"},{\"model\":\"robot\",\"round_trip_exact\":true,\"sign\":\"positive\",\"value\":\"7\"}],\"optional_role\":\"actor\",\"polymorphic_players_observed\":[\"person\",\"robot\"],\"present\":[{\"player\":{\"key\":\"data-ada\",\"model\":\"person\"},\"relation_ref\":\"interaction-person\"},{\"player\":{\"key\":\"7\",\"model\":\"robot\"},\"relation_ref\":\"interaction-robot\"}],\"relation\":\"interaction\",\"relation_as_player\":{\"owner_model\":\"container\",\"player_model\":\"event\",\"preserved\":true,\"role\":\"item\"}}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tordered_distinct_collections\t{\"owns\":{\"authored\":[\"analyst\",\"mathematician\"],\"constructed\":[\"analyst\",\"mathematician\"],\"distinct\":true,\"field\":\"aliases\",\"hydrated\":[\"analyst\",\"mathematician\"],\"mode\":\"ordered_list\"},\"player_duplicate\":{\"canonical_player\":{\"key\":\"data-ada\",\"model\":\"person\"},\"category\":\"invalid_input\",\"code\":\"ordered_distinct_duplicate\",\"duplicate_index\":1,\"first_index\":0,\"rejected_before_provider_io\":true},\"relates\":{\"authored\":[\"data-ada\",\"data-dana\"],\"constructed\":[\"data-ada\",\"data-dana\"],\"distinct\":true,\"hydrated\":[\"data-ada\",\"data-dana\"],\"mode\":\"ordered_list\",\"role\":\"participant\"},\"scalar_duplicate\":{\"canonical_value\":\"analyst\",\"category\":\"invalid_input\",\"code\":\"ordered_distinct_duplicate\",\"duplicate_index\":1,\"first_index\":0,\"rejected_before_provider_io\":true},\"unordered_compatibility_default\":true}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\tprojected_constraint_validation\t{\"provider_enforced_families\":[{\"family\":\"unique\",\"local_preflight\":\"not_applicable\",\"projection_fact_retained\":true,\"provider_enforced\":true}],\"rejection_families\":[{\"family\":\"abstract_constructibility\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"allowed_values\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"field_constructibility\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"inherited_owns\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"inherited_plays\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"inherited_relates\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"invalid_player_type\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"key\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"maximum_cardinality\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"ordered_distinct_player\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"ordered_distinct_scalar\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"ownership_cardinality\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"range\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"regex\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"required_cardinality\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"role_cardinality\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"role_constructibility\",\"rejected\":true,\"rejected_before_provider_io\":true},{\"family\":\"scalar_domain\",\"rejected\":true,\"rejected_before_provider_io\":true}],\"representative_diagnostic\":{\"category\":\"invalid_input\",\"code\":\"range_constraint_violation\",\"details\":{\"actual\":{\"kind\":\"signed\",\"value\":\"81\"},\"maximum\":{\"kind\":\"signed\",\"value\":\"80\"}},\"path\":[{\"kind\":\"type\",\"value\":\"entity:person\"},{\"kind\":\"field\",\"value\":\"person:val_constrained\"}],\"provider_calls\":0},\"scalar_domains\":[\"boolean\",\"date\",\"datetime\",\"datetime_tz\",\"decimal\",\"double\",\"duration\",\"long\",\"string\"]}");
  puts("TYPE_BRIDGE_C_PROJECTED_FACT\ttoken_package_fencing\t{\"accepted_local\":{\"construction\":true,\"hydration\":true},\"foreign_rejections\":{\"construction\":{\"category\":\"integrity\",\"code\":\"generated_token_package_mismatch\",\"rejected_before_provider_io\":true},\"hydration\":{\"category\":\"invalid_input\",\"code\":\"projected_record_schema_mismatch\",\"public_result_published\":false}},\"provider_text_exposed\":false}");
  return 0;
}
