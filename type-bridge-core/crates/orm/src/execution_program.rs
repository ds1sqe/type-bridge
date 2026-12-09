//! Ordered provider programs shared by execution and inspection.
//!
//! Given payloads are omitted from inspection. Embedded literal operands retain
//! their existing rendering and fingerprints, including caller data in literal plans.
//!
//! A result-dependent step retains its trusted plan template and typed input
//! references. Inspection never opens a transaction or invents provider answers.

use serde::{Deserialize, Serialize};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::fingerprint::{CanonicalizationVersion, Fingerprint, FingerprintDomain};
use type_bridge_contract::query_plan::QueryPlan;
use type_bridge_contract::query_remote::{StagedPlan, StagedResultRef};
use type_bridge_contract::schema::DeclaredSchema;

use crate::plan_explain::PlanExplanation;

/// Ordered trusted plans, with invocation dependencies retained until execution.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum ExecutionProgram<'a> {
    /// Plans whose complete invocation inputs are already bound.
    Bound(&'a [QueryPlan]),
    /// Plans whose invocation inputs may refer to preceding answers.
    Staged {
        /// Ordered plan templates and their invocation rows/references.
        entries: &'a [StagedPlan],
        /// Schema authority used for input binding and dependency validation.
        schema: &'a DeclaredSchema,
    },
}

/// What a lowering may spell for its server: whether inputs travel as
/// `given` rows, and the form of optional variables (write blocks, reads,
/// presence checks). Built where the server version is known;
/// [`Self::offline`] when none is at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LowerOptions {
    pub(crate) given: bool,
    pub(crate) optional_form: type_bridge_core_lib::__internal::OptionalForm,
}

impl LowerOptions {
    pub(crate) fn for_server(
        given: bool,
        server: Option<&type_bridge_core_lib::version::Version>,
    ) -> Self {
        Self {
            given,
            optional_form: type_bridge_core_lib::__internal::OptionalForm::for_server(server),
        }
    }

    /// No server at hand (offline lowering, explanation, documentation):
    /// the newest line's spelling.
    pub(crate) const fn offline(given: bool) -> Self {
        Self {
            given,
            optional_form: type_bridge_core_lib::__internal::OptionalForm::IsSet,
        }
    }
}

#[derive(Clone)]
pub(crate) enum PlanInspector {
    Transport {
        options: LowerOptions,
    },
    Native {
        supports_given: bool,
        version: Option<type_bridge_core_lib::version::Version>,
    },
}

impl PlanInspector {
    pub(crate) const GIVEN: Self = Self::Transport {
        options: LowerOptions::offline(true),
    };

    pub(crate) fn check(&self, plan: &QueryPlan) -> Result<(), Diagnostic> {
        if let Self::Native { version, .. } = self {
            crate::query_plan_exec::check_provider(plan, version.clone())?;
        }
        Ok(())
    }

    pub(crate) fn query(
        &self,
        plan: &QueryPlan,
    ) -> Result<crate::session::staged::StagedQuery, Diagnostic> {
        self.prepare_query(plan, false)
    }

    pub(crate) fn prepare_query(
        &self,
        plan: &QueryPlan,
        record_lowering: bool,
    ) -> Result<crate::session::staged::StagedQuery, Diagnostic> {
        self.check(plan)?;
        self.render_query(plan, record_lowering)
    }

    pub(crate) fn render_query(
        &self,
        plan: &QueryPlan,
        record_lowering: bool,
    ) -> Result<crate::session::staged::StagedQuery, Diagnostic> {
        crate::query_plan_exec::prepare_statement(plan, self.options(), record_lowering)
    }

    pub(crate) fn options(&self) -> LowerOptions {
        match self {
            Self::Transport { options } => *options,
            Self::Native {
                supports_given,
                version,
            } => LowerOptions::for_server(*supports_given, version.as_ref()),
        }
    }
}

// All direct, staged, proxy and CRUD dispatch adapters enter this owner before
// the shared plan AST renderer. Inspection skips dispatch tracing/capture only.
pub(crate) fn lower_statement(
    plan: &QueryPlan,
    options: LowerOptions,
    source: Option<&crate::session::staged::PlanSource>,
    inline_inputs: bool,
) -> Result<crate::session::staged::StagedQuery, Diagnostic> {
    let _performance =
        tracing::info_span!(target: "type_bridge_orm::query_plan_exec", "tb.query.compile")
            .entered();
    let span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.lower", fingerprint = tracing::field::Empty, stages = plan.pipeline().len(), writes = plan.writes(), statements = tracing::field::Empty, outcome = tracing::field::Empty, refusal = tracing::field::Empty);
    let fingerprint = if span.is_disabled() {
        None
    } else {
        let fingerprint = plan.shape_fingerprint()?.digest().to_hex();
        span.record("fingerprint", &fingerprint);
        Some(fingerprint)
    };
    let _entered = span.enter();
    let result = crate::query_plan_exec::staged_query_inner(
        plan,
        options,
        fingerprint,
        source,
        inline_inputs,
    );
    if result.is_ok() {
        // As the proxy route records, whether or not a subscriber listens.
        #[cfg(type_bridge_test_plan_capture)]
        crate::debug::plan_capture::record(plan, None);
        span.record(
            "statements",
            plan.statement_counts().0 + plan.statement_counts().1,
        );
    }
    span.record("outcome", if result.is_ok() { "ok" } else { "error" });
    if let Err(error) = &result {
        span.record("refusal", error.code().as_str());
    }
    result
}

/// Versioned program description that omits Given payload values.
/// Embedded literal operands retain their existing rendering contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExecutionProgramExplanation {
    /// Exact discriminator: `typebridge.execution-program-explanation/v1`.
    #[serde(deserialize_with = "deserialize_program_format")]
    pub format: String,
    /// Present when proxy server policy has not been negotiated; no provider I/O is implied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provisional: Option<ProvisionalProgram>,
    /// Ordered plan/control-flow layout, retaining row shape and embedded literals.
    pub fingerprint: Fingerprint,
    /// Explicit statement ceiling that only a conditional branch could exceed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub possible_statement_limit_refusal: Option<u32>,
    /// Provider steps in execution order; a plan can include a snapshot statement.
    pub steps: Vec<ExplainedStep>,
    /// Read statements in the declared program, including snapshot reads.
    pub read_statements: StatementCountRange,
    /// Write statements in the declared program.
    pub write_statements: StatementCountRange,
    /// The statement's lints, whatever their level; absent when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lints: Vec<ExplainedLint>,
}

/// One lint of an explained statement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExplainedLint {
    /// The lint's code, a row of the error table.
    pub code: String,
    /// The index of the stage of the statement's plan it was found at.
    pub stage: usize,
    /// What the lint reports.
    pub message: String,
}

impl From<&type_bridge_contract::query_plan::lint::Lint> for ExplainedLint {
    fn from(lint: &type_bridge_contract::query_plan::lint::Lint) -> Self {
        Self {
            code: lint.code().as_str().to_owned(),
            stage: lint.stage(),
            message: lint.message().to_owned(),
        }
    }
}

/// Limits assumed by inspection before a proxy advertisement has been cached.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ProvisionalProgram {
    /// Requested policy by `QueryLimits::FIELDS` name; execution may apply a stricter server ceiling.
    pub assumed_query_limits: std::collections::BTreeMap<String, usize>,
}

fn deserialize_program_format<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let format = String::deserialize(deserializer)?;
    if format != "typebridge.execution-program-explanation/v1" {
        return Err(serde::de::Error::custom(
            "unsupported execution program explanation format",
        ));
    }
    Ok(format)
}

/// A bound step or a template that needs preceding provider evidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExplainedStep {
    /// An exact rendered provider program, with existing input redaction.
    Bound {
        /// Existing per-plan explanation; its public shape is unchanged.
        plan: PlanExplanation,
        /// Physical kinds corresponding one for one with `plan.statements`.
        statement_kinds: Vec<ProviderStatementKind>,
        /// Given input names whose wire literals are redacted in statement text.
        inlined_inputs: Vec<String>,
    },
    /// One physical dispatch from a plan whose snapshot/mutation phases are separated.
    ProviderStatement {
        /// Physical provider operation, independent of the source plan's terminal.
        statement_kind: ProviderStatementKind,
        /// Given input names whose wire literals are redacted in statement text.
        inlined_inputs: Vec<String>,
        /// Source-plan metadata with exactly this dispatch's text and input sizes.
        plan: PlanExplanation,
    },
    /// An uninstantiated plan, not a claim about concrete runtime statements.
    ResultTemplate {
        /// Plan shape without Given rows; embedded literal operands remain.
        plan: serde_json::Value,
        /// Shape fingerprint of the plan before binding provider answers.
        fingerprint: Fingerprint,
        /// Typed preceding-answer inputs; binding follows `StagedPlan` semantics.
        result_refs: Vec<StagedResultRef>,
        /// Runtime transport sizes are unknown until the source answer arrives.
        given: TemplateGiven,
        /// Additional dependency owned by a native conditional write program.
        dependency: Option<serde_json::Value>,
        /// Statements in one instantiation of this template.
        read_statements: usize,
        /// Write statements in one instantiation of this template.
        write_statements: usize,
    },
    /// A dispatched guard whose evidence must validate before the next step.
    Guard {
        /// Value-free evidence requirement; failure refuses subsequent dispatch.
        condition: serde_json::Value,
        /// Null means the provider evidence is statically unknown.
        known: Option<bool>,
        /// The exact statement or dependent template supplying the evidence.
        step: Box<ExplainedStep>,
    },
    /// A nested program with local zero-based result-slot identities.
    Scope {
        /// Steps in this dependency scope.
        steps: Vec<ExplainedStep>,
    },
    /// Provider evidence chooses one branch; it is not known during inspection.
    Conditional {
        /// Value-free condition and source-slot identities.
        condition: serde_json::Value,
        /// Null means the condition cannot be evaluated without provider I/O.
        known: Option<bool>,
        /// Steps that may execute when the condition holds.
        when_true: Vec<ExplainedStep>,
        /// Steps that may execute when the condition does not hold.
        when_false: Vec<ExplainedStep>,
    },
    /// A native builder must consume lookup evidence before constructing plans.
    DeferredProgram {
        /// Value-free builder shape and typed source-slot mapping, not dummy SQL.
        template: serde_json::Value,
        /// Conservative read bounds until lookup evidence permits construction.
        read_statements: StatementCountRange,
        /// Conservative write bounds until lookup evidence permits construction.
        write_statements: StatementCountRange,
    },
}

/// The operation of one physical provider dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProviderStatementKind {
    /// A read-only capture or query.
    Read,
    /// A mutation pipeline.
    Write,
}

/// Statement bounds for successful calls through the declared control flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StatementCountRange {
    /// Minimum over the statically possible branches.
    pub min: usize,
    /// Maximum over the branches; null means not statically bounded.
    pub max: Option<usize>,
}

impl StatementCountRange {
    pub(crate) fn exact(count: usize) -> Self {
        Self {
            min: count,
            max: Some(count),
        }
    }
    pub(crate) fn add(self, other: Self) -> Self {
        Self {
            min: self.min.saturating_add(other.min),
            max: self.max.zip(other.max).and_then(|(a, b)| a.checked_add(b)),
        }
    }
    fn either(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.zip(other.max).map(|(a, b)| a.max(b)),
        }
    }
}

fn counts(steps: &[ExplainedStep]) -> (StatementCountRange, StatementCountRange) {
    steps.iter().map(ExplainedStep::counts).fold(
        (StatementCountRange::exact(0), StatementCountRange::exact(0)),
        |(ar, aw), (br, bw)| (ar.add(br), aw.add(bw)),
    )
}

impl ExplainedStep {
    fn counts(&self) -> (StatementCountRange, StatementCountRange) {
        match self {
            Self::Bound { plan, .. } | Self::ProviderStatement { plan, .. } => (
                StatementCountRange::exact(plan.read_statements),
                StatementCountRange::exact(plan.write_statements),
            ),
            Self::ResultTemplate {
                read_statements,
                write_statements,
                ..
            } => (
                StatementCountRange::exact(*read_statements),
                StatementCountRange::exact(*write_statements),
            ),
            Self::Guard { step, .. } => step.counts(),
            Self::Scope { steps } => counts(steps),
            Self::Conditional {
                known,
                when_true,
                when_false,
                ..
            } => {
                let yes = counts(when_true);
                let no = counts(when_false);
                match known {
                    Some(true) => yes,
                    Some(false) => no,
                    None => (yes.0.either(no.0), yes.1.either(no.1)),
                }
            }
            Self::DeferredProgram {
                read_statements,
                write_statements,
                ..
            } => (*read_statements, *write_statements),
        }
    }
    fn shape(&self) -> serde_json::Value {
        match self {
            Self::Bound {
                plan,
                statement_kinds,
                ..
            } => {
                serde_json::json!({"kind":"bound", "plan":plan.fingerprint,"statement_kinds":statement_kinds})
            }
            Self::ProviderStatement {
                statement_kind,
                plan,
                ..
            } => {
                serde_json::json!({"kind":"provider_statement","statement_kind":statement_kind,"plan":plan.fingerprint})
            }
            Self::ResultTemplate {
                fingerprint,
                result_refs,
                dependency,
                ..
            } => {
                serde_json::json!({"kind":"result_template", "plan":fingerprint,"result_refs":result_refs,"dependency":dependency})
            }
            Self::Guard {
                condition,
                known,
                step,
            } => {
                serde_json::json!({"kind":"guard","condition":condition,"known":known,"step":step.shape()})
            }
            Self::Scope { steps } => {
                serde_json::json!({"kind":"scope", "steps":steps.iter().map(Self::shape).collect::<Vec<_>>()})
            }
            Self::Conditional {
                condition,
                known,
                when_true,
                when_false,
            } => {
                serde_json::json!({"kind":"conditional","condition":condition,"known":known,"when_true":when_true.iter().map(Self::shape).collect::<Vec<_>>(),"when_false":when_false.iter().map(Self::shape).collect::<Vec<_>>()})
            }
            Self::DeferredProgram { template, .. } if template["kind"] == "iid_hydration" => {
                serde_json::json!({
                    "kind": "iid_hydration",
                    "source_plan": template["source_plan"],
                    "source_column": template["source_column"],
                    "plan": template["plan_fingerprint"],
                })
            }
            Self::DeferredProgram { template, .. } => {
                serde_json::json!({"kind":"deferred_program", "template":template})
            }
        }
    }
    pub(crate) fn bound_for(
        plan: &QueryPlan,
        inspector: PlanInspector,
    ) -> Result<Self, Diagnostic> {
        let query = inspector.query(plan)?;
        Self::prepared(plan, &query)
    }

    pub(crate) fn prepared(
        plan: &QueryPlan,
        query: &crate::session::staged::StagedQuery,
    ) -> Result<Self, Diagnostic> {
        let plan = crate::plan_explain::describe_query(plan, query)?;
        let inlined_inputs = query.value_bearing_inputs.iter().cloned().collect();
        let statement_kinds =
            std::iter::repeat_n(ProviderStatementKind::Read, plan.read_statements)
                .chain(std::iter::repeat_n(
                    ProviderStatementKind::Write,
                    plan.write_statements,
                ))
                .collect();
        Ok(Self::Bound {
            plan,
            statement_kinds,
            inlined_inputs,
        })
    }
    pub(crate) fn rendered(
        plan: &QueryPlan,
        query: &crate::session::staged::StagedQuery,
    ) -> Result<Self, Diagnostic> {
        debug_assert!(query.snapshot.is_none(), "one physical statement");
        let mut description = crate::plan_explain::describe_query(plan, query)?;
        description.read_statements = usize::from(!query.writes);
        description.write_statements = usize::from(query.writes);
        Ok(Self::ProviderStatement {
            inlined_inputs: query.value_bearing_inputs.iter().cloned().collect(),
            statement_kind: if query.writes {
                ProviderStatementKind::Write
            } else {
                ProviderStatementKind::Read
            },
            plan: description,
        })
    }

    pub(crate) fn native_template(
        plan: &QueryPlan,
        schema: &DeclaredSchema,
        dependency: serde_json::Value,
        inspector: PlanInspector,
    ) -> Result<Self, Diagnostic> {
        let template = plan.derive_with_parameters(
            type_bridge_contract::query_plan::PlanSpec {
                bindings: plan.bindings().to_vec(),
                inputs: plan.inputs().to_vec(),
                given_rows: None,
                operation: plan.operation(),
                pipeline: plan.pipeline().to_vec(),
                output: plan.output().clone(),
                managed_semantics: plan.managed_semantics().clone(),
                functions: plan.functions().to_vec(),
            },
            schema,
            None,
        )?;
        inspector.check(&template)?;
        let (read_statements, write_statements) = template.statement_counts();
        Ok(Self::ResultTemplate {
            plan: serde_json::from_slice(&plan.inspection_shape_bytes()?).map_err(|_| {
                Diagnostic::new(
                    ErrorCode::EXECUTION_PROGRAM_TEMPLATE_ENCODING,
                    "trusted plan template could not be encoded",
                )
            })?,
            fingerprint: plan.shape_fingerprint()?,
            result_refs: vec![],
            given: TemplateGiven {
                template_rows: plan.given_rows().map_or(0, |rows| rows.len()),
                row_count: None,
                canonical_bytes: None,
            },
            dependency: Some(dependency),
            read_statements,
            write_statements,
        })
    }
}

/// Unknown runtime transport sizes are distinct from an empty invocation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TemplateGiven {
    /// Number of authored invocation template rows, excluding future expansion.
    pub template_rows: usize,
    /// Unknown until result binding; represented as JSON null.
    pub row_count: Option<usize>,
    /// Unknown until result binding; represented as JSON null.
    pub canonical_bytes: Option<usize>,
}

impl ExecutionProgramExplanation {
    pub(crate) fn with_statement_limit(mut self, ceiling: Option<u32>) -> Self {
        let total = self.read_statements.add(self.write_statements);
        // An unset ceiling expands to fit the adapter's actual work.
        self.possible_statement_limit_refusal = ceiling.filter(|limit| {
            let limit = *limit as usize;
            total.min <= limit && total.max.is_none_or(|max| limit < max)
        });
        self
    }

    /// Encode using the same bounded canonical codec as per-plan explanations.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, Diagnostic> {
        type_bridge_contract::codec::to_canonical_json(self)
    }

    /// Every provider statement in dispatch order, separated by a blank
    /// line, as the steps render it, inlined literals redacted. A hydration
    /// prints its template, whose `{hydration_iids}` line stands for the
    /// IIDs it binds; a plan bound from an earlier answer prints a `#` line
    /// naming its shape, and a guard or branch a `#` line before its steps.
    #[must_use]
    pub fn text(&self) -> String {
        fn push(steps: &[ExplainedStep], blocks: &mut Vec<String>) {
            for step in steps {
                match step {
                    ExplainedStep::Bound { plan, .. }
                    | ExplainedStep::ProviderStatement { plan, .. } => {
                        blocks.extend(plan.statements.iter().cloned());
                    }
                    ExplainedStep::DeferredProgram { template, .. } => {
                        blocks.push(template["typeql"].as_str().map_or_else(
                            || format!("# deferred {}", template["kind"]),
                            str::to_owned,
                        ));
                    }
                    ExplainedStep::ResultTemplate { fingerprint, .. } => {
                        blocks.push(format!(
                            "# bound from an earlier answer: {}",
                            fingerprint.digest().to_hex()
                        ));
                    }
                    ExplainedStep::Guard {
                        condition, step, ..
                    } => commented(
                        format!("# guard {condition}"),
                        std::slice::from_ref(step.as_ref()),
                        blocks,
                    ),
                    ExplainedStep::Scope { steps } => push(steps, blocks),
                    ExplainedStep::Conditional {
                        condition,
                        when_true,
                        when_false,
                        ..
                    } => {
                        commented(format!("# if {condition}"), when_true, blocks);
                        if !when_false.is_empty() {
                            commented("# else".to_owned(), when_false, blocks);
                        }
                    }
                }
            }
        }
        // The comment line heads its steps' first statement.
        fn commented(comment: String, steps: &[ExplainedStep], blocks: &mut Vec<String>) {
            let mut inner = Vec::new();
            push(steps, &mut inner);
            match inner.first_mut() {
                Some(first) => *first = format!("{comment}\n{first}"),
                None => inner.push(comment),
            }
            blocks.extend(inner);
        }
        let mut blocks = Vec::new();
        push(&self.steps, &mut blocks);
        blocks.extend(self.lints.iter().map(|lint| {
            format!(
                "# lint {} at stage {}: {}",
                lint.code, lint.stage, lint.message
            )
        }));
        blocks.join("\n\n")
    }
}

impl ExecutionProgram<'_> {
    /// Inspect without provider I/O, using execution's renderer and input binder.
    pub fn explain(self) -> Result<ExecutionProgramExplanation, Diagnostic> {
        self.explain_for(PlanInspector::GIVEN)
    }

    pub(crate) fn explain_for(
        self,
        inspector: PlanInspector,
    ) -> Result<ExecutionProgramExplanation, Diagnostic> {
        self.validate_dependencies()?;
        self.prepare_with(inspector, false, || Ok(()), |error| error)?
            .describe()
    }
}

impl crate::query_plan_exec::PreparedPlanStack<'_> {
    pub(crate) fn describe(&self) -> Result<ExecutionProgramExplanation, Diagnostic> {
        let mut steps = Vec::new();
        let mut lints = Vec::new();
        match self {
            Self::Bound { plans, queries } => {
                for (plan, query) in plans.as_slice().iter().zip(queries.as_slice()) {
                    lints.extend(plan.lints().iter().map(Into::into));
                    steps.push(ExplainedStep::prepared(plan, query)?);
                }
            }
            Self::Staged {
                entries, prepared, ..
            } => {
                for (entry, prepared) in entries.as_slice().iter().zip(prepared.as_slice()) {
                    lints.extend(entry.plan().lints().iter().map(Into::into));
                    if let Some(dependency) = entry.hydration() {
                        let template = crate::iid_hydration::template(entry.plan())?;
                        steps.push(ExplainedStep::DeferredProgram {
                            template: serde_json::json!({
                                "kind": "iid_hydration",
                                "source_plan": dependency.source_plan,
                                "source_column": dependency.source_column,
                                "typeql": template,
                                "inlined_inputs": ["hydration_iids"],
                                "plan_fingerprint": entry.plan().shape_fingerprint()?,
                            }),
                            read_statements: StatementCountRange { min: 0, max: None },
                            write_statements: StatementCountRange::exact(0),
                        });
                    } else if let Some((plan, query)) = prepared {
                        steps.push(ExplainedStep::prepared(plan, query)?);
                    } else {
                        let plan = serde_json::from_slice(&entry.plan().inspection_shape_bytes()?)
                            .map_err(|_| {
                                Diagnostic::new(
                                    ErrorCode::EXECUTION_PROGRAM_TEMPLATE_ENCODING,
                                    "trusted plan template could not be encoded",
                                )
                            })?;
                        steps.push(ExplainedStep::ResultTemplate {
                            plan,
                            fingerprint: entry.plan().shape_fingerprint()?,
                            result_refs: entry.result_refs().to_vec(),
                            dependency: None,
                            read_statements: entry.plan().statement_counts().0,
                            write_statements: entry.plan().statement_counts().1,
                            given: TemplateGiven {
                                template_rows: entry.rows().len(),
                                row_count: None,
                                canonical_bytes: None,
                            },
                        });
                    }
                }
            }
        }
        let mut explanation = ExecutionProgramExplanation::from_steps(steps)?;
        explanation.lints = lints;
        Ok(explanation)
    }
}

impl ExecutionProgramExplanation {
    pub(crate) fn from_steps(steps: Vec<ExplainedStep>) -> Result<Self, Diagnostic> {
        let format = "typebridge.execution-program-explanation/v1".to_owned();
        let shapes = steps.iter().map(ExplainedStep::shape).collect::<Vec<_>>();
        let fingerprint = Fingerprint::compute(
            FingerprintDomain::new("typebridge.execution-program-shape")?,
            CanonicalizationVersion::new("typebridge.canonical-json/v1")?,
            None,
            &type_bridge_contract::codec::to_canonical_json(&(format.as_str(), shapes))?,
        );
        let (read_statements, write_statements) = counts(&steps);
        Ok(Self {
            format,
            provisional: None,
            possible_statement_limit_refusal: None,
            fingerprint,
            steps,
            read_statements,
            write_statements,
            lints: Vec::new(),
        })
    }
}

/// Detach the capture query while retaining the returning mutation in place.
/// Capture evidence is validated by the existing returning owner before mutation.
pub(crate) fn detach_returning_delete_capture(
    mutation: &mut crate::session::staged::StagedQuery,
) -> crate::session::staged::StagedQuery {
    let (source, _, capture_inputs) = *mutation
        .snapshot
        .take()
        .expect("returning deletion snapshot");
    let mutation_inputs = std::mem::take(&mut mutation.value_bearing_inputs);
    mutation.returning_delete_phase = true;
    let mut capture = mutation.clone();
    mutation.value_bearing_inputs = mutation_inputs;
    capture.value_bearing_inputs = capture_inputs;
    capture.typeql = source;
    capture.writes = false;
    capture.redacted_typeql = mutation.redacted_snapshot.take();
    capture
}

/// Inspect returning deletion's capture-all, validate, then mutate-all schedule.
///
/// This differs from independently executing each snapshot/mutation plan pair.
/// The existing returning executor and this entry use the same phase splitter.
#[cfg(test)]
fn explain_returning_deletes(
    plans: &[QueryPlan],
    inspector: PlanInspector,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    let chunks = plans
        .iter()
        .map(|plan| {
            let mut query = inspector.query(plan)?;
            if query.snapshot.is_none() {
                return Err(Diagnostic::new(
                    ErrorCode::EXECUTION_PROGRAM_DELETE_SNAPSHOT,
                    "returning deletion requires a snapshot plan",
                ));
            }
            let capture = detach_returning_delete_capture(&mut query);
            Ok((plan, capture, query))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    explain_returning_chunks(
        chunks
            .iter()
            .map(|(plan, capture, mutation)| (*plan, capture, mutation)),
    )
}

pub(crate) fn explain_returning_chunks<'a>(
    chunks: impl IntoIterator<
        Item = (
            &'a QueryPlan,
            &'a crate::session::staged::StagedQuery,
            &'a crate::session::staged::StagedQuery,
        ),
    >,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    let chunks = chunks.into_iter().collect::<Vec<_>>();
    let mut steps = Vec::with_capacity(chunks.len().saturating_mul(2));
    for (plan, capture, _) in &chunks {
        steps.push(ExplainedStep::rendered(plan, capture)?);
    }
    for (plan, _, mutation) in &chunks {
        steps.push(ExplainedStep::rendered(plan, mutation)?);
    }
    ExecutionProgramExplanation::from_steps(steps)
}

pub(crate) fn trace_returning_chunks<'a>(
    chunks: impl IntoIterator<
        Item = (
            &'a QueryPlan,
            &'a crate::session::staged::StagedQuery,
            &'a crate::session::staged::StagedQuery,
        ),
    >,
) {
    trace_program(|| {
        explain_returning_chunks(chunks).map_err(|error| error.code().as_str().to_owned())
    });
}

/// Prepare trace bytes without emitting an admitted-program event.
pub(crate) fn prepare_program_trace(
    explain: impl FnOnce() -> Result<ExecutionProgramExplanation, String>,
) -> Option<Result<Vec<u8>, String>> {
    tracing::enabled!(target: "type_bridge.plan", tracing::Level::TRACE).then(|| {
        explain().and_then(|program| {
            program
                .canonical_bytes()
                .map_err(|error| error.code().as_str().to_owned())
        })
    })
}

pub(crate) fn emit_program_trace(prepared: Option<Result<Vec<u8>, String>>) {
    match prepared {
        Some(Ok(bytes)) => {
            tracing::trace!(target: "type_bridge.plan", program = %String::from_utf8_lossy(&bytes), "type_bridge.plan.program")
        }
        Some(Err(error)) => {
            tracing::trace!(target: "type_bridge.plan", refusal = error.as_str(), "type_bridge.plan.program")
        }
        None => {}
    }
}

/// Apply `levels` to a statement's `lints` before any I/O: a `deny`
/// refuses it with the lint's code, a `warn` emits one coded `tracing`
/// warning on the `type_bridge.plan` target, an `allow` nothing.
///
/// # Errors
///
/// Returns the first lint at `deny`.
pub(crate) fn apply_lints(
    lints: &[type_bridge_contract::query_plan::lint::Lint],
    levels: &type_bridge_contract::query_plan::lint::LintLevels,
) -> Result<(), Diagnostic> {
    use type_bridge_contract::query_plan::lint::LintLevel;
    if let Some(lint) = lints
        .iter()
        .find(|lint| levels.level(lint.code()) == LintLevel::Deny)
    {
        return Err(lint.diagnostic());
    }
    for lint in lints {
        if levels.level(lint.code()) == LintLevel::Warn {
            tracing::warn!(
                target: "type_bridge.plan",
                code = lint.code().as_str(),
                stage = lint.stage(),
                reason = lint.message(),
                "type_bridge.plan.lint"
            );
        }
    }
    Ok(())
}

/// Build a program only when its whole-call trace is enabled.
pub(crate) fn trace_program(explain: impl FnOnce() -> Result<ExecutionProgramExplanation, String>) {
    emit_program_trace(prepare_program_trace(explain));
}

pub(crate) fn explain_mutation_program(
    target: crate::QueryTarget<'_>,
    plan: &crate::plan_builders::BuiltPlan,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    let query = target.captured_plan_inspector().query(plan.local())?;
    describe_mutation_program(plan, &query)
}

pub(crate) fn describe_mutation_program(
    plan: &crate::plan_builders::BuiltPlan,
    query: &crate::session::staged::StagedQuery,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    ExecutionProgramExplanation::from_steps(vec![ExplainedStep::prepared(plan.local(), query)?])
}

/// Inspect every model selection/hydration plan in execution order.
pub fn explain_stack(
    stack: &crate::match_request::PlanFetchStack,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    ExecutionProgram::Bound(stack.plans()).explain()
}

/// Inspect a validated typed terminal through execution's match adapter.
pub fn explain_match(
    registry: &crate::_registry::DescriptorRegistry,
    request: &crate::match_request::ValidatedMatchRequest,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    explain_match_for(registry, request, PlanInspector::GIVEN, true)
}

/// Inspect a typed terminal staged for a later commit, whose provider is not
/// known yet: GIVEN inspector, with execution's request checks and refusals
/// under the staged `resources`.
pub fn explain_staged_match(
    registry: &crate::_registry::DescriptorRegistry,
    request: &crate::match_request::ValidatedMatchRequest,
    resources: crate::QueryExecutionResourceLimits,
) -> Result<ExecutionProgramExplanation, crate::QueryTargetError> {
    use crate::match_request::selected_result_executor as executor;
    executor::preflight_inspection(registry, request, resources, None)?;
    let program = explain_match(registry, request).map_err(|error| {
        crate::QueryTargetError::Direct(executor::adapter_match_error(error).into())
    })?;
    Ok(executor::explain_statement_budget(program, resources)?)
}

pub(crate) fn explain_match_for(
    registry: &crate::_registry::DescriptorRegistry,
    request: &crate::match_request::ValidatedMatchRequest,
    inspector: PlanInspector,
    supports_hydration: bool,
) -> Result<ExecutionProgramExplanation, Diagnostic> {
    let adapted = crate::match_request::plan_adapter::adapt_match_request(registry, request)?;
    if supports_hydration
        && let Some(prepared) = adapted.prepare_hydration(
            registry,
            crate::QueryExecutionResourceLimits::default().bytes,
        )?
    {
        return prepared.program().explain_for(inspector);
    }
    ExecutionProgram::Bound(&adapted.plans).explain_for(inspector)
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_heads_a_branch_or_guard_statement_with_its_comment() {
        let deferred = |typeql: &str| ExplainedStep::DeferredProgram {
            template: serde_json::json!({"kind": "probe", "typeql": typeql}),
            read_statements: StatementCountRange::exact(1),
            write_statements: StatementCountRange::exact(0),
        };
        let condition = |name: &str| serde_json::json!(name);
        let explained = ExecutionProgramExplanation::from_steps(vec![
            ExplainedStep::Conditional {
                condition: condition("found"),
                known: None,
                when_true: vec![deferred("A")],
                when_false: vec![],
            },
            ExplainedStep::Guard {
                condition: condition("one"),
                known: None,
                step: Box::new(deferred("B")),
            },
            ExplainedStep::Conditional {
                condition: condition("empty"),
                known: None,
                when_true: vec![],
                when_false: vec![deferred("C")],
            },
        ])
        .unwrap();
        assert_eq!(
            explained.text(),
            "# if \"found\"\nA\n\n# guard \"one\"\nB\n\n# if \"empty\"\n\n# else\nC"
        );
    }

    use super::*;
    use crate::query_plan_exec::{race, staged_query};

    #[test]
    fn native_stack_checks_all_provider_capabilities_before_rendering() {
        let template = race::purchase_template();
        let unsupported = race::scoped_given_iid("0x10", true, false);
        let inspector = PlanInspector::Native {
            version: None,
            supports_given: true,
        };
        let first_error = inspector.query(&template).unwrap_err();
        assert_eq!(first_error.code().as_str(), "query_plan_given_rows_missing");
        let plans = [template, unsupported];
        let error = ExecutionProgram::Bound(&plans)
            .explain_for(inspector)
            .unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "query_plan_negated_given_iid_unsupported"
        );
    }

    #[test]
    fn native_inspection_checks_the_dispatch_provider_capability() {
        use type_bridge_core_lib::version::Version;
        let plan = race::scoped_given_iid("0x10", true, false);
        // The capability gate predates the 3.13 admission floor; a declared
        // or mocked older version still refuses.
        for version in [
            None,
            Some(Version::new(3, 12, 3)),
            Some(Version::new(3, 16, 0)),
        ] {
            let result = ExecutionProgram::Bound(std::slice::from_ref(&plan)).explain_for(
                PlanInspector::Native {
                    supports_given: true,
                    version: version.clone(),
                },
            );
            if version == Some(Version::new(3, 16, 0)) {
                assert!(result.is_ok());
            } else {
                assert_eq!(
                    result.unwrap_err().code().as_str(),
                    "query_plan_negated_given_iid_unsupported"
                );
            }
        }
    }

    #[test]
    fn returning_physical_metadata_tracks_actual_inlining_in_each_transport() {
        use type_bridge_contract::query_plan::{DeleteItem, PlanSpec, Stage, ThingDocument};
        for negative in [false, true] {
            let base = race::scoped_given_iid("0x10", negative, false);
            let returning = race::delete_doctors_returning();
            let root = base.bindings()[0].id();
            let mut pipeline = base.pipeline().to_vec();
            pipeline.push(Stage::Fetch(ThingDocument::new(root, vec![])));
            pipeline.push(Stage::Delete {
                items: vec![DeleteItem::Thing {
                    optional: false,
                    binding: root,
                }],
            });
            let plan = QueryPlan::new(
                PlanSpec {
                    bindings: base.bindings().to_vec(),
                    inputs: base.inputs().to_vec(),
                    given_rows: base.given_rows().map(<[_]>::to_vec),
                    pipeline,
                    operation: returning.operation(),
                    output: returning.output().clone(),
                    managed_semantics: base.managed_semantics().clone(),
                    functions: base.functions().to_vec(),
                },
                &race::schema(),
            )
            .unwrap();
            for given in [true, false] {
                let mut mutation = crate::query_plan_exec::prepare_statement(
                    &plan,
                    LowerOptions::offline(given),
                    false,
                )
                .unwrap();
                let mut expected = Vec::new();
                if !given {
                    expected.push("wanted_iid".to_owned());
                }
                if !negative {
                    expected.push("wanted_iid_iid_0".to_owned());
                }
                assert_eq!(mutation.typeql.contains("0x10"), !negative || !given);
                assert_eq!(
                    mutation.snapshot.as_ref().unwrap().0.contains("0x10"),
                    !negative || !given
                );
                let capture = detach_returning_delete_capture(&mut mutation);
                for query in [capture, mutation] {
                    assert_eq!(
                        query
                            .value_bearing_inputs
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>(),
                        expected
                    );
                    let ExplainedStep::ProviderStatement {
                        inlined_inputs,
                        plan: description,
                        ..
                    } = ExplainedStep::rendered(&plan, &query).unwrap()
                    else {
                        panic!("physical statement");
                    };
                    assert_eq!(inlined_inputs, expected);
                    assert!(!description.statements[0].contains("0x10"));
                }
            }
        }
    }

    #[test]
    fn deserialize_refuses_an_unknown_program_format() {
        let program = ExecutionProgramExplanation::from_steps(vec![]).unwrap();
        let mut value = serde_json::to_value(&program).unwrap();
        assert_eq!(
            serde_json::from_value::<ExecutionProgramExplanation>(value.clone()).unwrap(),
            program
        );
        value["format"] = serde_json::json!("typebridge.execution-program-explanation/v99");
        assert!(serde_json::from_value::<ExecutionProgramExplanation>(value).is_err());
    }

    #[test]
    fn inlined_input_names_preserve_redaction_without_entering_the_shape_fingerprint() {
        let plan = race::scoped_given_iid("0x10", false, false);
        let query =
            crate::query_plan_exec::prepare_statement(&plan, LowerOptions::offline(true), false)
                .unwrap();
        let program = ExecutionProgram::Bound(std::slice::from_ref(&plan))
            .explain()
            .unwrap();
        let ExplainedStep::Bound {
            inlined_inputs,
            plan: explanation,
            ..
        } = &program.steps[0]
        else {
            panic!("bound")
        };
        assert_eq!(inlined_inputs, &["wanted_iid_iid_0"]);
        assert!(query.typeql.contains("0x10"));
        assert!(!explanation.statements[0].contains("0x10"));
        assert_eq!(explanation.statements, vec![query.redacted_typeql.unwrap()]);
        let mut steps = program.steps.clone();
        let ExplainedStep::Bound { inlined_inputs, .. } = &mut steps[0] else {
            unreachable!()
        };
        inlined_inputs.clear();
        assert_eq!(
            ExecutionProgramExplanation::from_steps(steps)
                .unwrap()
                .fingerprint,
            program.fingerprint
        );
    }

    #[test]
    fn authored_literal_iids_retain_instance_specific_plan_and_program_shapes() {
        let build = |iid| {
            let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
            let root = builder.exact(
                type_bridge_contract::id::TypeId::new(
                    type_bridge_contract::id::TypeKind::Entity,
                    "account",
                )
                .unwrap(),
            );
            builder.by_iid(root, iid).fetch(root, vec![]);
            builder
                .build(
                    &race::schema(),
                    race::purchase_template().managed_semantics().clone(),
                )
                .unwrap()
        };
        let first = build("0x10");
        let second = build("0x20");
        let explained = ExecutionProgram::Bound(std::slice::from_ref(&first))
            .explain()
            .unwrap();
        let other = ExecutionProgram::Bound(std::slice::from_ref(&second))
            .explain()
            .unwrap();
        let ExplainedStep::Bound {
            plan,
            inlined_inputs,
            ..
        } = &explained.steps[0]
        else {
            panic!("bound")
        };
        assert!(inlined_inputs.is_empty());
        assert!(plan.statements[0].contains("iid 0x10"));
        assert_eq!(plan, &crate::plan_explain::explain(&first).unwrap());
        assert_ne!(
            first.shape_fingerprint().unwrap(),
            second.shape_fingerprint().unwrap()
        );
        assert_ne!(explained.fingerprint, other.fingerprint);
    }

    #[derive(Default)]
    struct RecordingProvider {
        statements: Vec<(String, Option<crate::session::backend::GivenRowsSpec>)>,
        answers: std::collections::VecDeque<crate::session::backend::QueryResult>,
    }
    impl crate::session::backend::TransactionOps for RecordingProvider {
        fn supports_given_rows(&self) -> bool {
            true
        }
        fn query(
            &mut self,
            text: &str,
        ) -> crate::session::backend::BoxFuture<
            '_,
            Result<crate::session::backend::QueryResult, crate::OrmError>,
        > {
            self.statements.push((text.to_owned(), None));
            let answer = self.answers.pop_front().expect("one answer per statement");
            Box::pin(async move { Ok(answer) })
        }
        fn query_with_rows(
            &mut self,
            text: &str,
            rows: crate::session::backend::GivenRowsSpec,
        ) -> crate::session::backend::BoxFuture<
            '_,
            Result<crate::session::backend::QueryResult, crate::OrmError>,
        > {
            self.statements.push((text.to_owned(), Some(rows)));
            let answer = self.answers.pop_front().expect("one answer per statement");
            Box::pin(async move { Ok(answer) })
        }
        fn commit(
            &mut self,
        ) -> crate::session::backend::BoxFuture<'_, Result<(), crate::OrmError>> {
            panic!("caller owns the transaction")
        }
        fn rollback(
            &mut self,
        ) -> crate::session::backend::BoxFuture<'_, Result<(), crate::OrmError>> {
            panic!("caller owns the transaction")
        }
        fn close(&mut self) -> crate::session::backend::BoxFuture<'_, Result<(), crate::OrmError>> {
            panic!("caller owns the transaction")
        }
    }

    #[tokio::test]
    async fn typed_terminal_explanations_match_recorded_provider_dispatch() {
        use crate::match_request::{
            BindingId, FetchShape, FetchSlot, MatchOperation, MatchRequest, ReduceTerm, Reduction,
            Window, validate_match_request,
        };
        use crate::plan_adapter_tests::{
            fetch_rows_operation, name_field, name_field_for, native_stack_answers, registry,
            representative_plan,
        };
        use crate::query_plan_exec::PlanAnswer;
        use crate::session::backend::QueryResult;
        let registry = registry();
        let root = BindingId::new(0);
        let reducer = ReduceTerm {
            reduction: Reduction::Count,
            input: None,
        };
        let operations = [
            fetch_rows_operation(),
            MatchOperation::PageBy {
                root,
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One { binding: root }],
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: 2,
                },
                include_total: true,
            },
            MatchOperation::CountBy { root },
            MatchOperation::ExistsBy { root },
            MatchOperation::ReduceBy {
                root,
                group: None,
                reducers: vec![reducer.clone()],
            },
            MatchOperation::ReduceBy {
                root,
                group: Some(BindingId::new(1)),
                reducers: vec![reducer.clone()],
            },
            MatchOperation::ReduceByField {
                root,
                group: name_field(),
                reducers: vec![reducer.clone()],
            },
            MatchOperation::ReduceByFields {
                root,
                groups: vec![name_field(), name_field_for(2)],
                reducers: vec![reducer],
            },
        ];
        for operation in operations {
            let mut plan = representative_plan();
            if matches!(operation, MatchOperation::ReduceByFields { .. }) {
                use crate::match_request::{
                    ComparisonOp, DescriptorId, MatchBinding, MatchExpr, MatchMode, ThingKind,
                };
                plan.bindings.push(MatchBinding {
                    id: BindingId::new(2),
                    descriptor: DescriptorId::new("entity:person"),
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Subtypes,
                });
                let MatchExpr::And { expressions } = plan.predicate.as_mut().unwrap() else {
                    panic!("fixture conjunction")
                };
                expressions.push(MatchExpr::FieldComparison {
                    left: name_field(),
                    operator: ComparisonOp::Equal,
                    right: name_field_for(2),
                });
            }
            let request =
                validate_match_request(&registry, MatchRequest::v1(plan, operation)).unwrap();
            let explanation = explain_match(&registry, &request).unwrap();
            let adapted =
                crate::match_request::plan_adapter::adapt_match_request(&registry, &request)
                    .unwrap();
            let answers = native_stack_answers(&adapted)
                .into_iter()
                .map(|answer| match answer {
                    PlanAnswer::Rows(rows) => QueryResult::Rows(rows),
                    PlanAnswer::Documents(documents) => QueryResult::Documents(documents),
                    PlanAnswer::Exists(value) => QueryResult::Rows(if value {
                        vec![serde_json::json!({})]
                    } else {
                        vec![]
                    }),
                    PlanAnswer::Count(value) => QueryResult::Rows(vec![serde_json::json!({
                        "PlanCount": {"category": "value", "value_type": "integer", "value": value}
                    })]),
                    _ => panic!("unexpected fixture answer"),
                })
                .collect();
            let mut provider = RecordingProvider {
                answers,
                ..Default::default()
            };
            let policy = crate::QueryExecutionResourceLimits::default()
                .for_adapter_statements(adapted.plans.len());
            let hydration = adapted.prepare_hydration(&registry, policy.bytes).unwrap();
            let program = hydration
                .as_ref()
                .map_or(ExecutionProgram::Bound(&adapted.plans), |prepared| {
                    prepared.program()
                });
            crate::query_plan_exec::execute_plan_stack_counted::<false>(
                &mut provider,
                LowerOptions::offline(true),
                program,
                policy,
                &crate::session::backend::AnswerCancellation::default(),
                crate::QueryExecutionDeadline::for_limits(policy),
                None,
                None,
            )
            .await
            .unwrap();
            if matches!(
                request.request().operation,
                crate::match_request::MatchOperation::FetchRows { .. }
            ) {
                let join = "links (worker: $person)";
                let predicate = "$person_person_name_2 >= $person_name";
                let mut selections = 0;
                let mut templates = 0;
                for step in &explanation.steps {
                    match step {
                        ExplainedStep::Bound { plan, .. } => {
                            selections += plan
                                .statements
                                .iter()
                                .filter(|statement| {
                                    statement.contains(join)
                                        && statement.contains(predicate)
                                        && statement.contains("limit 5")
                                })
                                .count();
                        }
                        ExplainedStep::DeferredProgram { template, .. } => {
                            let fetch = template["typeql"].as_str().unwrap();
                            templates += 1;
                            assert!(!fetch.contains(predicate));
                            assert!(!fetch.contains(join));
                        }
                        _ => panic!("unexpected hydration step"),
                    }
                }
                assert_eq!(selections, 1);
                assert!(templates > 0);
            }
            let mut dispatched = provider.statements.iter().map(|(text, _)| text.as_str());
            for step in explanation.steps {
                match step {
                    ExplainedStep::Bound { plan, .. } => {
                        for statement in plan.statements {
                            assert_eq!(dispatched.next(), Some(statement.as_str()));
                        }
                    }
                    ExplainedStep::DeferredProgram {
                        template,
                        read_statements,
                        ..
                    } => {
                        assert_eq!(read_statements.min, 0);
                        assert_eq!(
                            template["inlined_inputs"],
                            serde_json::json!(["hydration_iids"])
                        );
                        let base = template["typeql"]
                            .as_str()
                            .unwrap()
                            .strip_prefix("{hydration_iids}")
                            .unwrap();
                        let wire = dispatched.next().unwrap();
                        let anchor = wire.strip_suffix(base).unwrap();
                        assert!(anchor.contains(" iid 0x01") || anchor.contains(" iid 0x02"));
                    }
                    _ => panic!("unexpected terminal step"),
                }
            }
            assert_eq!(dispatched.next(), None);
        }
    }

    #[tokio::test]
    async fn returning_delete_explanation_keeps_all_captures_before_any_mutation() {
        use crate::session::backend::QueryResult;
        let plans = [
            race::delete_named_doctors_returning(&["Ada"]),
            race::delete_named_doctors_returning(&["Bob"]),
        ];
        let explanation = explain_returning_deletes(&plans, PlanInspector::GIVEN).unwrap();
        let kinds = explanation
            .steps
            .iter()
            .map(|step| match step {
                ExplainedStep::ProviderStatement { statement_kind, .. } => *statement_kind,
                _ => panic!("physical statement"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                ProviderStatementKind::Read,
                ProviderStatementKind::Read,
                ProviderStatementKind::Write,
                ProviderStatementKind::Write
            ]
        );
        assert_eq!(explanation.read_statements, StatementCountRange::exact(2));
        assert_eq!(explanation.write_statements, StatementCountRange::exact(2));
        let chunks = plans
            .iter()
            .map(|plan| {
                let mut mutation = staged_query(plan, true).unwrap();
                let capture = detach_returning_delete_capture(&mut mutation);
                (plan, capture, mutation)
            })
            .collect::<Vec<_>>();
        let mut provider = RecordingProvider { answers: [
            QueryResult::Documents(vec![serde_json::json!({"_iid":"0x01","_type":"doctor","attributes":{"name":"Ada","on-call":true}})]),
            QueryResult::Documents(vec![serde_json::json!({"_iid":"0x02","_type":"doctor","attributes":{"name":"Bob","on-call":false}})]),
            QueryResult::Rows(vec![]), QueryResult::Rows(vec![]),
        ].into(), ..Default::default() };
        let policy = crate::QueryExecutionResourceLimits::default();
        let limits = crate::query_plan_exec::plan_answer_limits(
            policy,
            &crate::session::backend::AnswerCancellation::default(),
            crate::QueryExecutionDeadline::for_limits(policy),
        )
        .unwrap();
        for (plan, capture, _) in &chunks {
            let answer = capture
                .execute(&mut provider, limits.clone())
                .await
                .unwrap();
            crate::query_plan_exec::resolve_plan(plan, answer).unwrap();
        }
        for (_, _, mutation) in &chunks {
            mutation
                .execute(&mut provider, limits.clone())
                .await
                .unwrap();
        }
        let expected = explanation
            .steps
            .into_iter()
            .map(|step| match step {
                ExplainedStep::ProviderStatement { plan, .. } => {
                    assert_eq!(plan.statements.len(), 1);
                    plan.statements[0].clone()
                }
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            provider
                .statements
                .iter()
                .map(|(text, _)| text)
                .collect::<Vec<_>>(),
            expected.iter().collect::<Vec<_>>()
        );
        assert!(
            provider.statements[..2]
                .iter()
                .all(|(text, _)| !text.contains("delete"))
        );
        assert!(
            provider.statements[2..]
                .iter()
                .all(|(text, _)| text.contains("delete"))
        );
    }

    #[test]
    fn unknown_branches_report_ranges_instead_of_claiming_both_execute() {
        let explanation = ExecutionProgramExplanation::from_steps(vec![ExplainedStep::Conditional {
            condition: serde_json::json!({"kind":"candidate_intersection_empty","source_steps":[0]}), known:None,
            when_true: vec![ExplainedStep::bound_for(&race::delete_doctors_returning(), PlanInspector::GIVEN).unwrap()],
            when_false: vec![ExplainedStep::bound_for(&race::purchase("private", "item", "account"), PlanInspector::GIVEN).unwrap()],
        }]).unwrap();
        assert_eq!(
            explanation.read_statements,
            StatementCountRange {
                min: 0,
                max: Some(1)
            }
        );
        assert_eq!(explanation.write_statements, StatementCountRange::exact(1));
        let json = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
        assert!(json.contains("\"known\":null"));
        assert!(!json.contains("private"));
    }

    #[test]
    fn bound_program_keeps_snapshot_order_and_existing_plan_bytes() {
        let plans = [
            race::purchase("PRIVATE_ORDER", "PRIVATE_ITEM", "PRIVATE_ACCOUNT"),
            race::delete_doctors_returning(),
        ];
        let bytes = plans
            .iter()
            .map(QueryPlan::canonical_bytes)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let program = ExecutionProgram::Bound(&plans).explain().unwrap();
        assert_eq!(program.steps.len(), 2);
        for (plan, step) in plans.iter().zip(&program.steps) {
            let ExplainedStep::Bound {
                plan: explanation, ..
            } = step
            else {
                panic!("bound step")
            };
            assert_eq!(explanation, &crate::plan_explain::explain(plan).unwrap());
            let query = staged_query(plan, true).unwrap();
            let mut statements = Vec::new();
            for wire in query
                .snapshot
                .into_iter()
                .map(|snapshot| snapshot.0)
                .chain(std::iter::once(query.typeql))
            {
                statements.push(
                    type_bridge_core_lib::__internal::render_remote_inspection(
                        type_bridge_core_lib::__internal::parse(&wire).unwrap(),
                    )
                    .unwrap(),
                );
            }
            assert_eq!(explanation.statements, statements);
        }
        assert_eq!(program.read_statements, StatementCountRange::exact(1));
        assert_eq!(program.write_statements, StatementCountRange::exact(2));
        assert_eq!(
            plans
                .iter()
                .map(QueryPlan::canonical_bytes)
                .collect::<Result<Vec<_>, _>>()
                .unwrap(),
            bytes
        );
        let json = String::from_utf8(program.canonical_bytes().unwrap()).unwrap();
        assert!(!json.contains("PRIVATE_"));
    }

    #[test]
    fn program_shape_is_order_sensitive_but_independent_of_caller_values_and_transport() {
        let first = [race::purchase("one", "item", "buyer"), race::touch()];
        let second = [
            race::purchase("longer-private-value", "other-item", "other-buyer"),
            race::touch(),
        ];
        let explained = ExecutionProgram::Bound(&first).explain().unwrap();
        assert_eq!(
            explained.fingerprint,
            ExecutionProgram::Bound(&second)
                .explain()
                .unwrap()
                .fingerprint
        );
        assert_ne!(
            explained.fingerprint,
            ExecutionProgram::Bound(&[first[1].clone(), first[0].clone()])
                .explain()
                .unwrap()
                .fingerprint
        );
        let schema = race::schema();
        let entries = first
            .iter()
            .map(|plan| {
                StagedPlan::new(
                    plan,
                    plan.given_rows().unwrap_or_default().to_vec(),
                    &schema,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            explained,
            ExecutionProgram::Staged {
                entries: &entries,
                schema: &schema
            }
            .explain()
            .unwrap()
        );
    }

    #[tokio::test]
    async fn unresolved_templates_keep_type_domains_and_do_not_invent_given_rows() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::{InputColumnId, InputRow, PlanBuilder};
        let schema = race::schema();
        let authority = race::purchase_template().managed_semantics().clone();
        let target = race::scoped_given_iid("0x1234", false, false);
        // This fixture's source root is account, matching the IID predicate target.
        let mut source = PlanBuilder::new();
        let root = source.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
        source.returning(vec![root]);
        let source = source.build(&schema, authority).unwrap();
        let entry = StagedPlan::new_with_result_refs(
            &target,
            vec![InputRow::new(vec![None])],
            vec![StagedResultRef {
                input: InputColumnId::new(0),
                source_plan: 0,
                source_column: 0,
                expected_types: vec![TypeId::new(TypeKind::Entity, "account").unwrap()],
            }],
            &schema,
        )
        .unwrap();
        let entries = [StagedPlan::new(&source, vec![], &schema).unwrap(), entry];
        let explanation = ExecutionProgram::Staged {
            entries: &entries,
            schema: &schema,
        }
        .explain()
        .unwrap();
        let ExplainedStep::ResultTemplate {
            plan,
            result_refs,
            given,
            ..
        } = &explanation.steps[1]
        else {
            panic!("result template")
        };
        assert_eq!(result_refs, entries[1].result_refs());
        assert_eq!(given.row_count, None);
        assert_eq!(given.canonical_bytes, None);
        assert!(!serde_json::to_string(plan).unwrap().contains("0x1234"));
        use crate::session::backend::QueryResult;
        use type_bridge_contract::query_remote::{RemoteValue, StagedAnswer};
        let account = TypeId::new(TypeKind::Entity, "account").unwrap();
        let selected = RemoteValue::Thing {
            iid: "0xabcd".to_owned(),
            type_id: account,
        };
        let mut row = serde_json::Map::new();
        row.insert(
            source.bindings()[0].variable().as_str().to_owned(),
            serde_json::to_value(&selected).unwrap(),
        );
        let mut provider = RecordingProvider {
            answers: [
                QueryResult::Rows(vec![serde_json::Value::Object(row)]),
                QueryResult::Rows(vec![]),
            ]
            .into(),
            ..Default::default()
        };
        let policy = crate::QueryExecutionResourceLimits::default();
        crate::query_plan_exec::execute_plan_stack_counted::<false>(
            &mut provider,
            LowerOptions::offline(true),
            ExecutionProgram::Staged {
                entries: &entries,
                schema: &schema,
            },
            policy,
            &crate::session::backend::AnswerCancellation::default(),
            crate::QueryExecutionDeadline::for_limits(policy),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(provider.statements.len(), 2);
        let ExplainedStep::Bound { plan: first, .. } = &explanation.steps[0] else {
            panic!("bound source")
        };
        assert_eq!(provider.statements[0].0, first.statements[0]);
        let branch = "$buyer isa! account; $purchase isa! purchase, links (buyer: $buyer); $buyer iid 0xabcd;";
        let expected = format!(
            "given $wanted_iid: string; match $purchase isa! purchase; {{ {branch} }} or {{ {branch} }}; select $purchase; distinct;"
        );
        use type_bridge_core_lib::__internal as tql;
        assert_eq!(
            provider.statements[1].0,
            tql::render(&tql::parse(&expected).unwrap()).unwrap()
        );
        let rows = provider.statements[1].1.as_ref().unwrap();
        assert_eq!(rows.variables, ["wanted_iid"]);
        assert_eq!(
            rows.rows[0][0],
            crate::session::backend::GivenValue::String("0xabcd".to_owned())
        );
        let mut empty_provider = RecordingProvider {
            answers: [QueryResult::Rows(vec![]), QueryResult::Rows(vec![])].into(),
            ..Default::default()
        };
        let empty_result = crate::query_plan_exec::execute_plan_stack_counted::<false>(
            &mut empty_provider,
            LowerOptions::offline(true),
            ExecutionProgram::Staged {
                entries: &entries,
                schema: &schema,
            },
            policy,
            &crate::session::backend::AnswerCancellation::default(),
            crate::QueryExecutionDeadline::for_limits(policy),
            None,
            None,
        )
        .await
        .unwrap_err();
        let crate::OrmError::Match(error) = empty_result else {
            panic!("binding refusal");
        };
        assert_eq!(error.code().as_str(), "query_stage_result_ref_missing");
        assert_eq!(empty_provider.statements.len(), 1);
        assert_eq!(empty_provider.answers.len(), 1);
        assert_eq!(explanation.read_statements, StatementCountRange::exact(2));
        let wrong = StagedAnswer::Rows {
            rows: vec![vec![RemoteValue::Thing {
                iid: "0xabcd".to_owned(),
                type_id: TypeId::new(TypeKind::Entity, "item").unwrap(),
            }]],
        };
        assert_eq!(
            entries[1]
                .bind_source_result(&wrong, &schema)
                .unwrap_err()
                .code()
                .as_str(),
            "query_stage_result_ref_answer"
        );
    }
}
