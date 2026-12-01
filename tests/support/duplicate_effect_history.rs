//! The reviewer's two data-only branches and independently generated joins.
use type_bridge_contract::{
    capability::CapabilitySet,
    codec::FormatVersion,
    id::{AttributeId, TypeId, TypeKind},
    migration::{MigrationId, MigrationStep, MigrationStepId},
    migration_backfill::{AttributeBackfillPlan, BackfillPartition, BackfillReverseProgram},
    migration_data::{DataProgram, DataStep},
    query_plan::TypeMatchMode,
    schema::{DeclaredSchema, DocumentId},
};
use type_bridge_schema::{
    ManagedDeltaContext, SchemaDocumentSet, managed_schema_state, normalize_documents,
};
use type_bridge_schema_migration::{
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    MigrationMergeRequest, SchemaMigrationDraft, build_verified_manifest, generate_merge_migration,
    generate_next_migration,
};

pub const MODEL: &str = "format: typebridge.schema/v2
attributes:
  uid: { value: string }
  old-name: { value: string }
  new-name: { value: string }
  tag: { value: string }
entities:
  person:
    owns: { uid: { key: true }, old-name: {}, new-name: {} }
  trace:
    owns: { tag: {} }
";

pub fn id(name: &str) -> MigrationId {
    MigrationId::new("example", name).unwrap()
}

pub fn history(
    context: &ManagedDeltaContext,
    joins: &[&str],
    [base_seed, company_seed, team_seed]: [&str; 3],
) -> MigrationHistoryGraph {
    let schema = normalize_documents(
        &SchemaDocumentSet::parse([(DocumentId::new("effects.yaml").unwrap(), MODEL)]).unwrap(),
    )
    .unwrap();
    let genesis =
        DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), vec![]).unwrap();
    let empty = MigrationHistoryGraph::from_verified([]).unwrap();
    let MigrationGenerationOutcome::Generated(base) = generate_next_migration(
        &empty,
        &MigrationGenerationRequest {
            app_label: "example",
            base_name: "base",
            genesis_source: &genesis,
            desired: &schema,
            context,
        },
    )
    .unwrap() else {
        panic!("expected base schema")
    };
    let mut steps = base.manifest().steps().to_vec();
    steps.push(seed("base", base_seed));
    let base = build_verified_manifest(
        SchemaMigrationDraft::new(id("0001_base"), vec![], steps).unwrap(),
        (&genesis, context),
    )
    .unwrap();
    let branch = |name, steps| {
        build_verified_manifest(
            SchemaMigrationDraft::new(id(name), vec![base.id().clone()], steps).unwrap(),
            (&schema, context),
        )
        .unwrap()
    };
    let company = branch("0002_company", vec![seed("company", company_seed)]);
    let team = branch(
        "0002_team",
        vec![
            seed("team", team_seed),
            copy_name(&schema, "new-name", context),
        ],
    );
    let heads = [company.id().clone(), team.id().clone()];
    let mut nodes = vec![base, company, team];
    let graph = MigrationHistoryGraph::from_verified(nodes.clone()).unwrap();
    for name in joins {
        let merged = generate_merge_migration(
            &graph,
            &MigrationMergeRequest {
                app_label: "example",
                base_name: name,
                heads: &heads,
                desired: &schema,
                genesis_source: &genesis,
                context,
                accepted_drops: &Default::default(),
            },
        )
        .unwrap();
        nodes.extend(
            merged
                .arms()
                .iter()
                .chain([merged.join()])
                .map(|m| m.manifest().clone()),
        );
    }
    MigrationHistoryGraph::from_verified(nodes).unwrap()
}

pub fn seed(tag: &str, local_id: &str) -> MigrationStep {
    let (insert, delete) = if tag == "base" {
        (
            "insert $p isa person, has uid \"1\", has old-name \"Ada\";".into(),
            "match $p isa person; delete $p;".into(),
        )
    } else {
        (
            format!("insert $t isa trace, has tag \"{tag}\";"),
            format!("match $t isa trace, has tag \"{tag}\"; delete $t;"),
        )
    };
    MigrationStep::Data(
        DataStep::new(
            MigrationStepId::new(local_id).unwrap(),
            DataProgram::Typeql { text: insert },
            Some(DataProgram::Typeql { text: delete }),
        )
        .unwrap(),
    )
}

pub fn copy_name(
    to: &DeclaredSchema,
    destination: &str,
    context: &ManagedDeltaContext,
) -> MigrationStep {
    let plan = AttributeBackfillPlan::new(
        TypeId::new(TypeKind::Entity, "person").unwrap(),
        AttributeId::new("old-name").unwrap(),
        AttributeId::new(destination).unwrap(),
        TypeMatchMode::Isa,
        BackfillPartition::new(1, AttributeId::new("uid").unwrap()).unwrap(),
        managed_schema_state(to, context)
            .unwrap()
            .managed_semantic_schema()
            .clone(),
        Some(BackfillReverseProgram::RemoveEqualCopiedDestination),
    )
    .unwrap();
    MigrationStep::backfill(MigrationStepId::new("fill").unwrap(), plan).unwrap()
}
