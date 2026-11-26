//! Typed-query terminals explained instead of executed.

use super::*;
use crate::plan::ExecutionProgramExplanation;

impl<S: Schema, Target: QueryTarget> QuerySession<'_, S, Target> {
    /// The program this session's executor would run, from captured policy only.
    fn explain_validated(
        &self,
        validated: &ValidatedMatchRequest,
    ) -> Result<ExecutionProgramExplanation> {
        let target = match &self.execution {
            QueryExecution::Local(database) => OrmQueryTarget::Database(database.inner_orm()),
            QueryExecution::Borrowed(transaction) => OrmQueryTarget::Transaction(transaction),
            QueryExecution::Remote(remote) => {
                return remote.explain_match(&self.registry, validated, self.resources);
            }
            // The commit's provider is unknown while staging.
            QueryExecution::Staged { .. } | QueryExecution::Decode(_) => {
                return type_bridge_orm::execution_program::explain_staged_match(
                    &self.registry,
                    validated,
                    self.resources,
                )
                .map_err(crate::remote::target_error);
            }
        };
        target
            .explain_match(&self.registry, validated, self.resources)
            .map_err(crate::remote::target_error)
    }
}

/// The terminals of one [`Query`], explained instead of executed.
///
/// Each method takes its terminal's arguments and returns the ordered
/// program that terminal would send on the query's target. It performs no
/// provider I/O; a staged query returns its explanation immediately.
pub struct QueryExplain<'q, 's, 'db, S: Schema, Shape: SelectedShape<S>, Target: QueryTarget> {
    query: &'q Query<'s, 'db, S, Shape, Target>,
}

impl<'s, 'db, S: Schema, Shape: SelectedShape<S>, Target: QueryTarget>
    Query<'s, 'db, S, Shape, Target>
{
    /// Explain this query's terminals: `q.explain().rows(100)?`.
    #[must_use]
    pub fn explain(&self) -> QueryExplain<'_, 's, 'db, S, Shape, Target> {
        QueryExplain { query: self }
    }

    // Same refusals in the terminal's order: the session (closed, cancelled,
    // expired), the arguments, then the query (a staged terminal queues
    // without checking it again).
    fn explain_request(
        &self,
        request: impl FnOnce() -> Result<ValidatedMatchRequest>,
    ) -> Result<ExecutionProgramExplanation> {
        let deadline = self.session.begin_invocation()?;
        let request = request()?;
        if !Target::STAGED {
            self.ensure_open(ModelValidationPhase::Input)?;
            self.session
                .check_invocation(deadline, ModelValidationPhase::Input)?;
        }
        self.session.explain_validated(&request)
    }
}

impl<S, Shape, Target: QueryTarget> QueryExplain<'_, '_, '_, S, Shape, Target>
where
    S: Schema,
    Shape: SingularSelectedShape<S>,
{
    /// Explain [`Query::one`].
    pub fn one(&self) -> Result<ExecutionProgramExplanation> {
        self.query.explain_request(|| self.query.validated_one())
    }

    /// Explain [`Query::rows`].
    pub fn rows(&self, options: impl Into<RowsOptions>) -> Result<ExecutionProgramExplanation> {
        self.query
            .explain_request(|| self.query.rows_request(options.into()))
    }

    /// Explain [`Query::first`].
    pub fn first(&self) -> Result<ExecutionProgramExplanation> {
        self.query.explain_request(|| self.query.first_request())
    }
}

impl<S: Schema, Shape: SelectedShape<S>, Target: QueryTarget>
    QueryExplain<'_, '_, '_, S, Shape, Target>
{
    /// Explain [`Query::page_by`].
    pub fn page_by<R: Selectable<S>>(
        &self,
        root: R,
        options: impl Into<PageOptions>,
    ) -> Result<ExecutionProgramExplanation> {
        self.query
            .explain_request(|| self.query.page_request(root, options.into()))
    }

    /// Explain [`Query::count_by`].
    pub fn count_by<R: Selectable<S>>(&self, root: R) -> Result<ExecutionProgramExplanation> {
        self.query
            .explain_request(|| self.query.validated_count_by(root))
    }

    /// Explain [`Query::exists_by`].
    pub fn exists_by<R: Selectable<S>>(&self, root: R) -> Result<ExecutionProgramExplanation> {
        self.query
            .explain_request(|| self.query.validated_exists_by(root))
    }
}

impl<S: Schema, B: Selectable<S>, Target: QueryTarget> QueryExplain<'_, '_, '_, S, B, Target> {
    /// Explain [`Query::count`].
    pub fn count(&self) -> Result<ExecutionProgramExplanation> {
        self.count_by(self.query.selection)
    }

    /// Explain [`Query::exists`].
    pub fn exists(&self) -> Result<ExecutionProgramExplanation> {
        self.exists_by(self.query.selection)
    }

    /// Explain [`Query::reduce`].
    pub fn reduce<T: crate::aggregate::AggregateTuple<S>>(
        &self,
        terms: T,
    ) -> Result<ExecutionProgramExplanation> {
        let term_list = terms.terms();
        self.query.explain_request(|| {
            self.query
                .validated_reduce(None, &terms.count_roots(), &term_list)
        })
    }
}

/// The terminal of one [`GroupedQuery`], explained instead of executed.
pub struct GroupedQueryExplain<
    'g,
    's,
    'db,
    S: Schema,
    B: Selectable<S>,
    K: GroupKey<S>,
    Target: QueryTarget,
> {
    grouped: &'g GroupedQuery<'s, 'db, S, B, K, Target>,
}

impl<'s, 'db, S: Schema, B: Selectable<S>, K: GroupKey<S>, Target: QueryTarget>
    GroupedQuery<'s, 'db, S, B, K, Target>
{
    /// Explain this grouped query's terminal: `g.explain().reduce(terms)?`.
    #[must_use]
    pub fn explain(&self) -> GroupedQueryExplain<'_, 's, 'db, S, B, K, Target> {
        GroupedQueryExplain { grouped: self }
    }
}

impl<S: Schema, B: Selectable<S>, K: GroupKey<S>, Target: QueryTarget>
    GroupedQueryExplain<'_, '_, '_, S, B, K, Target>
{
    /// Explain [`GroupedQuery::reduce`].
    pub fn reduce<T: crate::aggregate::AggregateTuple<S>>(
        &self,
        terms: T,
    ) -> Result<ExecutionProgramExplanation> {
        let term_list = terms.terms();
        let query = &self.grouped.query;
        query.explain_request(|| {
            self.grouped
                .key
                .__validated(query, &terms.count_roots(), &term_list)
        })
    }
}
