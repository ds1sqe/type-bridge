/* The reads C step values cannot spell yet. c_legacy.c runs them on the
 * legacy session; it is compiled with TYPE_BRIDGE_C_LEGACY_V2, which selects
 * the generated legacy layers instead of the step layer. */
#ifndef TB_COMPLEX_C_LEGACY_H
#define TB_COMPLEX_C_LEGACY_H
#include <stdint.h>
#include <typebridge/type_bridge.h>

/* The number of distinct persons in the joined (person, employment) rows at
 * `width`, and whether there is one: no step counts the distinct models of
 * one column of a tuple read yet. */
void legacy_count_by_person(type_bridge_database_t *db,
                            type_bridge_schema_package_t *package,
                            unsigned width, uint64_t *count, uint8_t *exists);

/* For each abstract model (party, association), groups the relations that
 * link its things by that model, and pages those relations with their
 * players collected: no step groups by a model, or collects the players of
 * a row's relation, yet. Each answers `model_count` entries. */
void legacy_abstract_groups_and_collections(
    type_bridge_database_t *db, type_bridge_schema_package_t *package,
    uint64_t model_count);
#endif
