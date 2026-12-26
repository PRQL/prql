//! An AST pass after compilation to PQ.
//!
//! Infers and propagates [SqlTransform::Sort]s through pipelines and assigns
//! human-readable names to CTEs and relation variables.

use std::collections::{HashMap, HashSet, VecDeque};

use itertools::Itertools;

use super::anchor::CidRedirector;
use super::ast::*;
use crate::ir::generic::ColumnSort;
use crate::ir::pl::Ident;
use crate::ir::rq::{CId, ExprKind, RelationColumn, RqFold, TId};
use crate::sql::pq::context::{ColumnDecl, RIId};
use crate::sql::Context;
use crate::Result;

type Sorting = Vec<ColumnSort<CId>>;

pub(super) fn postprocess(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    let query = infer_sorts(query, ctx);

    assign_names(query, ctx)
}

/// Pushes sorts down the pipelines and materializes them only where they are needed.
fn infer_sorts(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    let mut s = SortingInference {
        last_sorting: Vec::new(),
        last_sorting_from_distinct_on: false,
        ctes_sorting: HashMap::new(),
        main_relation: false,
        ctx,
    };

    s.fold_sql_query(query).unwrap()
}

struct SortingInference<'a> {
    last_sorting: Sorting,
    /// True if last_sorting originated from DISTINCT ON (used for row selection).
    ///
    /// Per the PRQL spec, `group` resets the order - any `sort` inside a group
    /// is for internal row selection, not output ordering. This flag tracks such
    /// internal sorting so it doesn't propagate past transforms like `join`.
    last_sorting_from_distinct_on: bool,
    ctes_sorting: HashMap<TId, CteSorting>,
    main_relation: bool,
    ctx: &'a mut Context,
}

impl SortingInference<'_> {
    /// Prepares the last sorting that will be appended to the pipeline of the `SqlQuery` by
    /// `fold_sql_query`. It does so by reverting all columns in the sorting to their very first
    /// form, and then transforming their value in the final select, while applying
    /// renaming/aliasing when possible. This cannot be done directly in `fold_sql_transforms`
    /// because renames are not considered to be SQL transforms.
    fn alias_last_sorting(&mut self, mut last_sorting: Sorting, final_select: &[CId]) -> Sorting {
        log::debug!("unaliasing last sorting: {last_sorting:?}");
        let redirects = self
            .ctx
            .anchor
            .relation_instances
            .iter()
            .map(|(riid, rel_inst)| (riid, &rel_inst.cid_redirects))
            .collect::<HashMap<_, _>>();

        // a map of column -> alias
        let column_aliases = self
            .ctx
            .anchor
            .column_decls
            .values()
            .filter_map(|col| {
                if let ColumnDecl::Compute(compute) = col {
                    if let ExprKind::ColumnRef(referenced_id) = compute.expr.kind {
                        Some((referenced_id, compute.id))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect::<HashMap<_, _>>();
        log::debug!(".. column aliases: {column_aliases:?}");

        // column -> list of tables that did a revert
        let mut reverts: HashMap<CId, VecDeque<RIId>> = HashMap::new();
        log::debug!(".. reverting all columns to their original value");
        last_sorting.iter_mut().for_each(|sort| {
            let mut riids = VecDeque::new();
            let mut changed = true;
            while changed {
                changed = false;
                if let Some(ColumnDecl::RelationColumn(riid, cid, _)) =
                    self.ctx.anchor.column_decls.get(&sort.column)
                {
                    let cid_redirects = redirects[riid];
                    for (source, target) in cid_redirects.iter() {
                        if target == cid {
                            log::debug!(
                                ".. reverting {target:?} back to {source:?} via redirects of {riid:?}"
                            );
                            sort.column = *source;
                            changed = true;
                            riids.push_front(*riid);
                            break;
                        }
                    }
                }
            }
            reverts.insert(sort.column, riids);
        });
        log::debug!(".. done reverting all columns to their original value: {last_sorting:?}");

        log::debug!(".. reverting columns forward and aliasing them");
        // reverting forward
        last_sorting.iter_mut().for_each(|sort| {
            let col_reverts = &reverts[&sort.column];
            for riid in col_reverts {
                if final_select.contains(&sort.column) {
                    log::debug!(
                        ".. sort column {:?} is in the final select columns, skip reverting",
                        sort.column
                    );
                    return;
                }
                // try renaming
                if column_aliases.contains_key(&sort.column) {
                    let alias = column_aliases[&sort.column];
                    log::debug!("..aliasing {:?} as {alias:?}", sort.column);
                    sort.column = alias;
                }
                // try de-reverting with the target table
                let cid_mappings = redirects[riid];
                if cid_mappings.contains_key(&sort.column) {
                    log::debug!(
                        ".. reverting {:?} forward to {:?} via redirects of {riid:?} ({:?})",
                        sort.column,
                        cid_mappings[&sort.column],
                        cid_mappings
                    );
                    sort.column = cid_mappings[&sort.column];
                }
            }
        });

        log::debug!("aliased and reverted last sorting forward: {last_sorting:?}");

        last_sorting
    }
}

#[derive(Debug)]
struct CteSorting {
    sorting: Sorting,
    /// True if the CTE's sorting originated from DISTINCT ON (row selection).
    ///
    /// Per the PRQL spec, `group` resets the order. DISTINCT ON sorting is
    /// internal to the group - it determines which row to keep, not output
    /// ordering. This flag ensures such sorting doesn't leak to outer queries.
    from_distinct_on: bool,
}

impl RqFold for SortingInference<'_> {}

/// Returns the CIds for the last SELECT statement in an AtomicPipeline CTE, or None if no such
/// statement is found.
fn find_last_select_for_cte(cte: &Cte) -> Option<&Vec<CId>> {
    match &cte.kind {
        CteKind::Normal(SqlRelation::AtomicPipeline(pipeline)) => {
            pipeline.iter().rev().find_map(|transform| {
                if let SqlTransform::Select(cids) = transform {
                    Some(cids)
                } else {
                    None
                }
            })
        }
        _ => None,
    }
}

impl PqFold for SortingInference<'_> {
    fn fold_sql_query(&mut self, query: SqlQuery) -> Result<SqlQuery> {
        let mut ctes = Vec::with_capacity(query.ctes.len());

        for cte in query.ctes {
            log::debug!("infer_sorts: {0:?}", cte.tid);

            let last_select_before_fold = find_last_select_for_cte(&cte).cloned();
            let cte = self.fold_cte(cte)?;
            let last_select_after_fold = find_last_select_for_cte(&cte);

            // Checking if CTE folding has added some new columns to the CTE
            match (last_select_before_fold.as_ref(), last_select_after_fold) {
                (Some(before), Some(after)) if before != after => {
                    let new_columns = after
                        .iter()
                        .filter(|cid| !before.contains(cid))
                        .collect::<Vec<_>>();

                    // if new columns are added, the relation instance needs to be updated
                    if !new_columns.is_empty() {
                        let mut cid_redirects_to_add = Vec::new();
                        for old_cid in new_columns {
                            let new_cid = self.ctx.anchor.cid.gen();
                            let name = self.ctx.anchor.ensure_column_name(*old_cid).cloned();
                            if let Some(name) = name.clone() {
                                self.ctx.anchor.column_names.insert(new_cid, name);
                            }

                            let old_def = self.ctx.anchor.column_decls.get(old_cid).unwrap();
                            let col = match old_def {
                                ColumnDecl::RelationColumn(_, _, RelationColumn::Wildcard) => {
                                    RelationColumn::Wildcard
                                }
                                _ => RelationColumn::Single(name),
                            };

                            cid_redirects_to_add.push((*old_cid, new_cid, col));
                        }

                        let (riid, relation_instance) = self
                            .ctx
                            .anchor
                            .relation_instances
                            .iter_mut()
                            .find(|(_riid, rel_inst)| rel_inst.table_ref.source == cte.tid)
                            .unwrap();

                        cid_redirects_to_add
                            .into_iter()
                            .for_each(|(old_cid, new_cid, col)| {
                                let def = ColumnDecl::RelationColumn(*riid, new_cid, col);

                                self.ctx.anchor.column_decls.insert(new_cid, def);
                                log::debug!(
                                    "-- redirecting {old_cid:?} to {new_cid:?} for CTE {cte:?} (RIId: {riid:?})",
                                    cte = cte.tid,
                                    riid = riid
                                );

                                relation_instance.cid_redirects.insert(old_cid, new_cid);
                            });
                    }
                }
                _ => {}
            }

            // store sorting to be used later in From references
            let sorting = std::mem::take(&mut self.last_sorting);
            log::debug!("--- sorting {sorting:?}");
            let sorting = CteSorting {
                sorting,
                from_distinct_on: self.last_sorting_from_distinct_on,
            };
            self.last_sorting_from_distinct_on = false;
            self.ctes_sorting.insert(cte.tid, sorting);

            ctes.push(cte);
        }

        // fold main_relation
        log::debug!("infer_sorts: main relation");
        self.main_relation = true;
        let mut main_relation = self.fold_sql_relation(query.main_relation)?;
        log::debug!("--== last_sorting {0:?}", self.last_sorting);
        let last_sorting = std::mem::take(&mut self.last_sorting);

        // push a sort at the back of the main pipeline
        if let SqlRelation::AtomicPipeline(pipeline) = &mut main_relation {
            let from_id = pipeline
                .iter()
                .find_map(|transform| match transform {
                    SqlTransform::From(rel) => Some(rel.riid),
                    _ => None,
                })
                .unwrap();

            let final_select = pipeline
                .iter()
                .rev()
                .find_map(|transform| match transform {
                    SqlTransform::Select(select) => Some(select),
                    _ => None,
                })
                .unwrap();
            log::debug!("--== final select: {final_select:?}");

            let unaliased_last_sorting = self.alias_last_sorting(last_sorting, final_select);
            log::debug!("--== unaliased last sorting: {unaliased_last_sorting:?}");
            let redirected_last_sorting = CidRedirector::redirect_sorts(
                unaliased_last_sorting,
                &from_id,
                &mut self.ctx.anchor,
            );
            log::debug!("--== redirected last sorting: {redirected_last_sorting:?}");

            pipeline.push(SqlTransform::Sort(redirected_last_sorting));
        }

        Ok(SqlQuery {
            ctes,
            main_relation,
        })
    }
}

impl PqMapper<RelationExpr, RelationExpr, (), ()> for SortingInference<'_> {
    fn fold_rel(&mut self, rel: RelationExpr) -> Result<RelationExpr> {
        Ok(rel)
    }

    fn fold_super(&mut self, sup: ()) -> Result<()> {
        Ok(sup)
    }

    fn fold_sql_transforms(
        &mut self,
        transforms: Vec<SqlTransform<RelationExpr, ()>>,
    ) -> Result<Vec<SqlTransform<RelationExpr, ()>>> {
        let mut sorting = Vec::new();
        // Track whether sorting originated from DISTINCT ON (internal row selection).
        // Per PRQL spec, `group` resets order - internal sorts don't define output order.
        let mut sorting_from_distinct_on = false;

        let mut result = Vec::with_capacity(transforms.len() + 1);

        for mut transform in transforms {
            match transform {
                SqlTransform::From(mut expr) => {
                    match expr.kind {
                        RelationExprKind::Ref(ref tid) => {
                            // infer sorting from referenced pipeline
                            if let Some(cte_sorting) = self.ctes_sorting.get(tid) {
                                sorting.clone_from(&cte_sorting.sorting);
                                sorting_from_distinct_on = cte_sorting.from_distinct_on;
                            } else {
                                sorting.clear();
                                sorting_from_distinct_on = false;
                            };
                        }
                        RelationExprKind::SubQuery(rel) => {
                            let rel = self.fold_sql_relation(rel)?;

                            // infer sorting from sub-query
                            sorting = std::mem::take(&mut self.last_sorting);
                            sorting_from_distinct_on = self.last_sorting_from_distinct_on;

                            expr.kind = RelationExprKind::SubQuery(rel);
                        }
                    }
                    sorting =
                        CidRedirector::redirect_sorts(sorting, &expr.riid, &mut self.ctx.anchor);
                    transform = SqlTransform::From(expr);
                }

                // just store sorting and don't emit Sort
                SqlTransform::Sort(expr) => {
                    sorting.clone_from(&expr);
                    // A new explicit Sort clears the DISTINCT ON flag - this is a
                    // user-requested ordering, not an internal DISTINCT ON sort.
                    sorting_from_distinct_on = false;
                    continue;
                }

                // clear sorting
                SqlTransform::Distinct | SqlTransform::Aggregate { .. } => {
                    sorting.clear();
                    sorting_from_distinct_on = false;
                }

                // Per PRQL spec: `group` resets order, `join` retains left's order.
                // DISTINCT ON sorting is internal to the group (for row selection),
                // so it must not propagate past joins. Explicit user sorts are preserved.
                // See issue #4633.
                SqlTransform::Join { .. } if sorting_from_distinct_on => {
                    sorting.clear();
                    sorting_from_distinct_on = false;
                }

                // emit Sort before Take
                SqlTransform::Take(ref take) => {
                    // For simple takes (no partition), the sort may be embedded in the Take
                    // struct from RQ lowering (sort | take -> Take { sort: [...] }).
                    // Use the embedded sort if present, otherwise use accumulated sorting.
                    //
                    // Invariant: For simple takes, only one of take.sort or sorting should
                    // be non-empty, never both. RQ lowering merges `sort | take` into a
                    // single Take with embedded sort, while explicit SqlTransform::Sort
                    // only appears when sort is not immediately followed by take.
                    let sort_to_emit = if take.partition.is_empty() && !take.sort.is_empty() {
                        take.sort.clone()
                    } else {
                        sorting.clone()
                    };
                    result.push(SqlTransform::Sort(sort_to_emit));
                }

                SqlTransform::DistinctOn(_) => {
                    // DISTINCT ON uses sorting for row selection within the group.
                    // Mark it so this internal sorting doesn't leak to outer queries.
                    // Note: ROW_NUMBER (used for take > 1 or non-Postgres) doesn't have
                    // this issue because its sorting is embedded in the window function.
                    sorting_from_distinct_on = true;
                    result.push(SqlTransform::Sort(sorting.clone()));
                }

                // Rows of the bottom relation have only the columns of the SELECT,
                // so the result cannot be ordered by anything else, nor by the keys
                // after one that is missing.
                _ if transform.is_set_operation() => {
                    let select = result.iter().find_map(|t| t.as_select()).unwrap();
                    let kept = sorting.iter().take_while(|s| select.contains(&s.column));
                    sorting.truncate(kept.count());
                }
                _ => {}
            }
            result.push(transform)
        }
        log::debug!("-- relation sorting {sorting:?}");

        if !self.main_relation {
            // if this is a CTE, make sure that its SELECT includes the
            // columns from the sort
            let select = result.iter_mut().find_map(|x| x.as_select_mut()).unwrap();
            for column_sort in &sorting {
                let cid = column_sort.column;
                let is_selected = select.contains(&cid);
                if !is_selected {
                    log::debug!("adding {cid:?} to {select:?}");
                    select.push(cid);
                }
            }
        }

        // remember sorting for this pipeline
        self.last_sorting = sorting;
        self.last_sorting_from_distinct_on = sorting_from_distinct_on;

        Ok(result)
    }
}

/// Makes sure all relation instances have assigned names. Tries to infer from table references.
fn assign_names(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    // generate CTE names, make sure they don't clash
    let decls = ctx.anchor.table_decls.values_mut();
    let mut names = HashSet::new();
    for decl in decls.sorted_by_key(|d| d.id.get()) {
        while decl.name.is_none() || names.contains(decl.name.as_ref().unwrap()) {
            decl.name = Some(Ident::from_name(ctx.anchor.table_name.gen()));
        }
        names.insert(decl.name.clone().unwrap());
    }

    // generate relation variable names
    RelVarNameAssigner {
        ctx,
        relation_instance_names: Default::default(),
    }
    .fold_sql_query(query)
    .unwrap()
}

struct RelVarNameAssigner<'a> {
    relation_instance_names: HashSet<String>,

    ctx: &'a mut Context,
}

impl RqFold for RelVarNameAssigner<'_> {}

impl PqFold for RelVarNameAssigner<'_> {
    fn fold_sql_relation(&mut self, relation: SqlRelation) -> Result<SqlRelation> {
        // only fold AtomicPipelines
        Ok(match relation {
            SqlRelation::AtomicPipeline(pipeline) => {
                // save outer names, so they are not affected by the inner pipeline
                // (this matters for loop, where you have nested pipelines)
                let outer_names = std::mem::take(&mut self.relation_instance_names);

                let res = self.fold_sql_transforms(pipeline)?;

                self.relation_instance_names = outer_names;
                SqlRelation::AtomicPipeline(res)
            }
            _ => relation,
        })
    }
}

impl PqMapper<RelationExpr, RelationExpr, (), ()> for RelVarNameAssigner<'_> {
    fn fold_rel(&mut self, mut rel: RelationExpr) -> Result<RelationExpr> {
        // normal fold
        rel.kind = match rel.kind {
            RelationExprKind::Ref(tid) => RelationExprKind::Ref(tid),
            RelationExprKind::SubQuery(sub) => {
                RelationExprKind::SubQuery(self.fold_sql_relation(sub)?)
            }
        };

        // make sure that table_ref has a name
        let riid = &rel.riid;
        let instance = self.ctx.anchor.relation_instances.get_mut(riid).unwrap();
        let name = &mut instance.table_ref.name;

        if name.is_none() {
            // it does not

            // infer from table name
            *name = match &rel.kind {
                RelationExprKind::Ref(tid) => {
                    let table_decl = &self.ctx.anchor.table_decls[tid];
                    table_decl.name.as_ref().map(|i| i.name.clone())
                }
                _ => None,
            };
        }

        // make sure it is not already present in current query
        while name
            .as_ref()
            .is_none_or(|n| self.relation_instance_names.contains(n))
        {
            *name = Some(self.ctx.anchor.table_name.gen());
        }

        // mark name as used
        self.relation_instance_names.insert(name.clone().unwrap());

        Ok(rel)
    }

    fn fold_super(&mut self, sup: ()) -> Result<()> {
        Ok(sup)
    }
}
