/* The legacy authoring layers until this producer moves to steps (12.7). */
#define TYPE_BRIDGE_C_LEGACY_V2 1
#include <manager/models.h>

type_bridge_status_t manager_wrong_owner_compile_negative(
    const manager_robot_query_exact_binding *robot,
    manager_person_foo_zubar_query_field **field,
    type_bridge_execution_diagnostics_t **diagnostics) {
  return manager_person_foo_zubar_query_field_from_exact(robot, field,
                                                         diagnostics);
}
