use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::iter::zip;

use enum_as_inner::EnumAsInner;
use itertools::Itertools;
use prqlc_parser::generic::{InterpolateItem, Range, SwitchCase};
use prqlc_parser::lexer::lr::Literal;
use semver::{Prerelease, Version};

use crate::compiler_version;
use crate::ir::decl::{self, DeclKind, Module, RootModule, TableExpr};
use crate::ir::generic::{ColumnSort, WindowFrame};
use crate::ir::pl::TableExternRef::LocalTable;
use crate::ir::pl::{self, Ident, Lineage, LineageColumn, PlFold, QueryDef};
use crate::ir::rq::{
    self, CId, RelationColumn, RelationLiteral, RelationalQuery, TId, TableDecl, Transform,
};
use crate::pr::TyTupleField;
use crate::semantic::write_pl;
use crate::utils::{toposort, IdGenerator};
use crate::{Error, Reason, Result, Span, WithErrorInfo};

/// The error for a query whose main pipeline can't be found, worded by
/// whether the query declares anything at all.
pub(crate) fn missing_main_error(
    root_mod: &RootModule,
    main_path: &[String],
    span: Option<Span>,
) -> Error {
    // `from t | filter x | in 5..10` does start with `from`, but its last step
    // applies a non-transform function to the relation and produces a value.
    if let Ok((decl, _)) = root_mod.find_main(main_path) {
        if let DeclKind::Expr(expr) = &decl.kind {
            if applies_function_to_relation(expr) {
                return Error::new_simple(
                    "the main pipeline must produce a relation, but this step produces a value",
                )
                .push_hint(NESTED_PIPELINE_HINT)
                .with_span(expr.span.or(span));
            }
        }
    }

    let user_declared_names: Vec<_> = root_mod
        .module
        .names
        .keys()
        .filter(|name| *name != "std" && *name != "default_db")
        .collect();

    let error = if user_declared_names.is_empty() {
        // No user declarations - empty query or only comments
        // Message is self-explanatory, no hint needed
        Error::new_simple("No PRQL query entered").with_code("E0001")
    } else {
        // Has declarations but no pipeline starting with 'from'
        Error::new_simple("PRQL queries must begin with 'from'")
            .with_code("E0001")
            .push_hint("A query must start with a 'from' statement to define the main pipeline")
    };

    error.with_span(span)
}

/// Orders a relation literal row's fields to match the literal's columns.
///
/// The columns come from the first row. A row with the same field names, in any
/// order, is reordered to match them; a row with no names is matched by
/// position. Rows with missing, extra or partly-named fields are rejected, since
/// matching them by position would silently put values in the wrong columns.
fn align_relation_literal_row(fields: Vec<pl::Expr>, columns: &[String]) -> Result<Vec<pl::Expr>> {
    let names = fields.iter().map(|f| f.alias.clone()).collect_vec();
    let expected = || columns.iter().map(|c| format!("`{c}`")).join(", ");

    if names.iter().all(|n| n.is_none()) {
        if fields.len() != columns.len() {
            return Err(Error::new_simple(format!(
                "relation literal row has {} value{}, but the first row has {} columns ({})",
                fields.len(),
                if fields.len() == 1 { "" } else { "s" },
                columns.len(),
                expected()
            )));
        }
        return Ok(fields);
    }

    let same_names = names.len() == columns.len()
        && names.iter().all(|n| n.is_some())
        && names.iter().flatten().sorted().dedup().count() == columns.len()
        && columns.iter().all(|c| names.contains(&Some(c.clone())));
    if !same_names {
        let found = names
            .iter()
            .map(|n| {
                n.as_ref()
                    .map_or_else(|| "<unnamed>".to_string(), |n| format!("`{n}`"))
            })
            .join(", ");
        return Err(Error::new_simple(format!(
            "relation literal row has fields {found}, but the first row has {}",
            expected()
        )));
    }

    let mut fields = fields.into_iter().map(Some).collect_vec();
    Ok(columns
        .iter()
        .map(|c| {
            let pos = names.iter().position(|n| n.as_ref() == Some(c));
            pos.and_then(|pos| fields[pos].take())
                .expect("each column matches exactly one field")
        })
        .collect())
}

pub(crate) const NESTED_PIPELINE_HINT: &str = "a function that isn't a transform was applied to a relation; a pipeline inside a transform argument requires parentheses, e.g. `filter (x | in 5..10)`";

/// Whether a resolved expression is a function applied to a relation that
/// produces a non-relational value, as `in 5..10` does in
/// `from t | filter x | in 5..10`.
pub(crate) fn applies_function_to_relation(expr: &pl::Expr) -> bool {
    match &expr.kind {
        pl::ExprKind::RqOperator { args, .. } => args
            .iter()
            .any(|arg| arg.lineage.is_some() || applies_function_to_relation(arg)),
        _ => false,
    }
}

/// Convert a resolved expression at path `main_path` relative to `root_mod`
/// into RQ and make sure that:
/// - transforms are not nested,
/// - transforms have correct partition, window and sort set,
/// - make sure there are no unresolved expressions.
///
/// All table references must reside within module at `database_module_path`.
/// They are compiled to table identifiers, using their path relative to the database module.
/// For example, with `database_module_path=my_database`:
/// - `my_database.my_table` will compile to `"my_table"`,
/// - `my_database.my_schema.my_table` will compile to `"my_schema.my_table"`,
/// - `my_table` will error out saying that this table does not reside in current database.
pub fn lower_to_ir(
    root_mod: RootModule,
    main_path: &[String],
    database_module_path: &[String],
) -> Result<(RelationalQuery, RootModule)> {
    // find main
    log::debug!("lookup for main pipeline in {main_path:?}");
    let (_, main_ident) = root_mod
        .find_main_rel(main_path)
        .map_err(|(_hint, span)| missing_main_error(&root_mod, main_path, span))?;

    // find & validate query def
    let def = root_mod.find_query_def(&main_ident);
    let def = def.cloned().unwrap_or_default();
    validate_query_def(&def)?;

    // find all tables in the root module
    let tables = TableExtractor::extract(&root_mod.module);

    // prune and toposort
    let tables = toposort_tables(tables, &main_ident);

    // lower tables
    let mut l = Lowerer::new(root_mod, database_module_path);
    let mut main_relation = None;
    for (fq_ident, (table, declared_at)) in tables {
        let is_main = fq_ident == main_ident;

        l.lower_table_decl(table, fq_ident)
            .map_err(with_span_if_not_exists(|| get_span_of_id(&l, declared_at)))?;

        if is_main {
            let main_table = l.table_buffer.pop().unwrap();
            main_relation = Some(main_table.relation);
        }
    }

    let query = RelationalQuery {
        def,
        tables: l.table_buffer,
        relation: main_relation.unwrap(),
    };
    Ok((query, l.root_mod))
}

fn extern_ref_to_relation(
    mut columns: Vec<TyTupleField>,
    fq_ident: &Ident,
    database_module_path: &[String],
) -> Result<(rq::Relation, Option<String>), Error> {
    let extern_name = if fq_ident.starts_with_path(database_module_path) {
        let relative_to_database: Vec<&String> =
            fq_ident.iter().skip(database_module_path.len()).collect();
        if relative_to_database.is_empty() {
            None
        } else {
            Some(Ident::from_path(relative_to_database))
        }
    } else {
        None
    };

    let Some(extern_name) = extern_name else {
        let database_module = Ident::from_path(database_module_path.to_vec());
        return Err(Error::new_simple("this table is not in the current database")
            .push_hint(format!("If this is a table in the current database, move its declaration into module {database_module}")));
    };

    // put wildcards last
    columns.sort_by_key(|a| matches!(a, TyTupleField::Wildcard(_)));

    let relation = rq::Relation {
        kind: rq::RelationKind::ExternRef(LocalTable(extern_name)),
        columns: tuple_fields_to_relation_columns(columns),
    };
    Ok((relation, None))
}

fn tuple_fields_to_relation_columns(columns: Vec<TyTupleField>) -> Vec<RelationColumn> {
    columns
        .into_iter()
        .map(|field| match field {
            TyTupleField::Single(name, _) => RelationColumn::Single(name),
            TyTupleField::Wildcard(_) => RelationColumn::Wildcard,
        })
        .collect_vec()
}

fn validate_query_def(query_def: &QueryDef) -> Result<()> {
    if let Some(requirement) = &query_def.version {
        let current_version = compiler_version();

        // We need to remove the pre-release part of the version, because
        // otherwise those will fail the match.
        let clean_version = Version {
            pre: Prerelease::EMPTY,
            ..current_version.clone()
        };

        if !requirement.matches(&clean_version) {
            return Err(Error::new_simple(format!(
                "This query requires version {requirement} of PRQL that is not supported by prqlc version {clean_version} (shortened from {current_version}). Please upgrade the compiler."
            )));
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Lowerer {
    cid: IdGenerator<CId>,
    tid: IdGenerator<TId>,

    root_mod: RootModule,
    database_module_path: Vec<String>,

    /// describes what has certain id has been lowered to
    node_mapping: HashMap<usize, LoweredTarget>,

    /// mapping from [Ident] of [crate::pr::TableDef] into [TId]s
    table_mapping: HashMap<Ident, TId>,

    // current window for any new column defs
    window: Option<rq::Window>,

    /// A buffer to be added into current pipeline
    pipeline: Vec<Transform>,

    /// A buffer to be added into query tables
    table_buffer: Vec<TableDecl>,

    /// Ids of the columns of subqueries that became table instances. The
    /// instance keeps one of each repeated column, so several can share a [CId].
    instance_columns: HashSet<usize>,

    /// Columns of a subquery's inputs that its table instance doesn't have
    left_out: HashSet<CId>,
}

#[derive(Clone, EnumAsInner, Debug)]
enum LoweredTarget {
    /// Lowered node was a computed expression.
    Compute(CId),

    /// Lowered node was a pipeline input.
    /// Contains mapping from column names to CIds, along with order in frame.
    Input(HashMap<RelationColumn, (CId, usize)>),
}

impl Lowerer {
    fn new(root_mod: RootModule, database_module_path: &[String]) -> Self {
        Lowerer {
            root_mod,
            database_module_path: database_module_path.to_vec(),

            cid: IdGenerator::new(),
            tid: IdGenerator::new(),

            node_mapping: HashMap::new(),
            table_mapping: HashMap::new(),

            window: None,
            pipeline: Vec::new(),
            table_buffer: Vec::new(),
            instance_columns: HashSet::new(),
            left_out: HashSet::new(),
        }
    }

    fn lower_table_decl(&mut self, table: decl::TableDecl, fq_ident: Ident) -> Result<()> {
        let decl::TableDecl { ty, expr } = table;

        // TODO: can this panic?
        let columns = ty.unwrap().into_relation().unwrap();

        let (relation, name) = match expr {
            TableExpr::RelationVar(expr) => {
                // a CTE
                (self.lower_relation(*expr)?, Some(fq_ident.name.clone()))
            }
            TableExpr::LocalTable => {
                extern_ref_to_relation(columns, &fq_ident, &self.database_module_path)?
            }
            TableExpr::Param(_) => unreachable!(),
            TableExpr::None => return Ok(()),
        };

        let id = *self
            .table_mapping
            .entry(fq_ident)
            .or_insert_with(|| self.tid.gen());

        log::debug!("lowering table {name:?}, columns = {:?}", relation.columns);

        let table = TableDecl { id, name, relation };
        self.table_buffer.push(table);
        Ok(())
    }

    /// Lower an expression into a instance of a table in the query
    fn lower_table_ref(&mut self, expr: pl::Expr) -> Result<rq::TableRef> {
        let mut expr = expr;
        if expr.lineage.is_none() {
            // make sure that type of this expr has been inferred to be a table
            expr.lineage = Some(Lineage::default());
        }

        Ok(match expr.kind {
            pl::ExprKind::Ident(fq_table_name) => {
                // ident that refer to table: create an instance of the table
                let id = expr.id.unwrap();
                let tid = *self
                    .table_mapping
                    .get(&fq_table_name)
                    .ok_or_else(|| Error::new_bug(4474))?;

                log::debug!("lowering an instance of table {fq_table_name} (id={id})...");

                let input_name = expr
                    .lineage
                    .as_ref()
                    .and_then(|f| f.inputs.first())
                    .map(|i| i.name.clone());
                let name = input_name.or(Some(fq_table_name.name));

                self.create_a_table_instance(id, name, tid)
            }
            pl::ExprKind::TransformCall(_) => {
                // pipeline that has to be pulled out into a table
                let id = expr.id.unwrap();

                // create a new table
                let tid = self.tid.gen();

                let frame = expr.lineage.clone().unwrap_or_default();
                let relation = self.lower_relation(expr)?;
                self.instance_columns
                    .extend(frame.columns.iter().filter_map(|c| match c {
                        LineageColumn::Single { target_id, .. } => Some(*target_id),
                        LineageColumn::All { .. } => None,
                    }));

                let last_transform = &relation.kind.as_pipeline().unwrap().last().unwrap();
                let cids = last_transform.as_select().unwrap().clone();

                log::debug!("lowering inline table, columns = {:?}", relation.columns);
                let relation_columns = relation.columns.clone();
                self.table_buffer.push(TableDecl {
                    id: tid,
                    name: None,
                    relation,
                });

                // return an instance of this new table
                let table_ref = self.create_a_table_instance(id, None, tid);

                // The instance drops repeated columns (such as the wildcards of
                // two inputs), so it can be shorter than the relation. Redirect
                // each relation column to the instance column it was kept as:
                // the instance keeps the first of each repeated column, in order.
                let mut instance_cids = table_ref.columns.iter().map(|(_, cid)| *cid);
                let mut kept = HashMap::new();
                let redirects = zip(cids, &relation_columns)
                    .map(|(cid, col)| match col {
                        RelationColumn::Single(None) => (cid, instance_cids.next().unwrap()),
                        _ => (
                            cid,
                            *(kept.entry(col)).or_insert_with(|| instance_cids.next().unwrap()),
                        ),
                    })
                    .collect();
                self.redirect_mappings(redirects);

                // The instance is all that the outer pipeline can read. Where it
                // left out a column of one of the subquery's inputs, refer to its
                // column of the same name. If there is none, only keep the column
                // out of the input's wildcard.
                for input in &frame.inputs {
                    let mapping = self.node_mapping.get_mut(&input.id);
                    let Some(LoweredTarget::Input(mapping)) = mapping else {
                        continue;
                    };
                    for (col, (cid, _)) in mapping {
                        if table_ref.columns.iter().any(|(_, c)| c == cid) {
                            continue;
                        }
                        let is_named = matches!(col, RelationColumn::Single(Some(_)));
                        match (table_ref.columns.iter()).find(|(c, _)| is_named && c == col) {
                            Some((_, same_name)) => *cid = *same_name,
                            None => {
                                self.left_out.insert(*cid);
                            }
                        }
                    }
                }

                table_ref
            }
            pl::ExprKind::SString(items) => {
                let id = expr.id.unwrap();

                // create a new table
                let tid = self.tid.gen();

                // pull columns from the table decl
                let frame = expr.lineage.as_ref().unwrap();
                let input = frame.inputs.first().unwrap();

                let table_decl = self.root_mod.module.get(&input.table).unwrap();
                let table_decl = table_decl.kind.as_table_decl().unwrap();
                let ty = table_decl.ty.as_ref();
                // TODO: can this panic?
                let columns = ty.unwrap().as_relation().unwrap().clone();

                log::debug!("lowering sstring table, columns = {columns:?}");

                // lower the expr
                let items = self.lower_interpolations(items)?;
                let columns = tuple_fields_to_relation_columns(columns);
                let columns = try_extract_sql_columns(columns, &items);

                let relation = rq::Relation {
                    kind: rq::RelationKind::SString(items),
                    columns,
                };

                self.table_buffer.push(TableDecl {
                    id: tid,
                    name: None,
                    relation,
                });

                // return an instance of this new table
                self.create_a_table_instance(id, None, tid)
            }
            pl::ExprKind::RqOperator { name, args } => {
                let id = expr.id.unwrap();

                // create a new table
                let tid = self.tid.gen();

                // pull columns from the table decl
                let frame = expr.lineage.as_ref().unwrap();
                let input = frame.inputs.first().unwrap();

                let table_decl = self.root_mod.module.get(&input.table).unwrap();
                let table_decl = table_decl.kind.as_table_decl().unwrap();
                let ty = table_decl.ty.as_ref();
                // TODO: can this panic?
                let columns = ty.unwrap().as_relation().unwrap().clone();

                log::debug!("lowering function table, columns = {columns:?}");

                // lower the expr
                let args = args.into_iter().map(|a| self.lower_expr(a)).try_collect()?;
                let relation = rq::Relation {
                    kind: rq::RelationKind::BuiltInFunction { name, args },
                    columns: tuple_fields_to_relation_columns(columns),
                };

                self.table_buffer.push(TableDecl {
                    id: tid,
                    name: None,
                    relation,
                });

                // return an instance of this new table
                self.create_a_table_instance(id, None, tid)
            }

            pl::ExprKind::Array(elements) => {
                let id = expr.id.unwrap();

                // create a new table
                let tid = self.tid.gen();

                // pull columns from the table decl
                let lineage = expr.lineage.as_ref().unwrap();
                let columns: Vec<_> = (lineage.columns.iter())
                    .map(|c| match c {
                        LineageColumn::Single { name, .. } => Ok(RelationColumn::Single(
                            name.as_ref().map(|i| i.name.clone()),
                        )),
                        LineageColumn::All { .. } => Err(Error::new_bug(4317)),
                    })
                    .try_collect()?;

                let column_names: Vec<String> = columns
                    .iter()
                    .map(|c| match c {
                        RelationColumn::Single(Some(name)) => Ok(name.clone()),
                        _ => Err(Error::new_simple("relation literal columns require names")
                            .with_span(expr.span)),
                    })
                    .try_collect()?;

                let rows = elements
                    .into_iter()
                    .map(|row| {
                        let span = row.span;
                        let fields =
                            row.try_cast(|x| x.into_tuple(), Some("relation literal"), "tuples")?;
                        let fields = align_relation_literal_row(fields, &column_names)
                            .map_err(|e| e.with_span(span))?;
                        fields
                            .into_iter()
                            .map(|element| {
                                element.try_cast(
                                    |x| x.into_literal(),
                                    Some("relation literal"),
                                    "literals",
                                )
                            })
                            .try_collect()
                    })
                    .try_collect()?;

                let lit = RelationLiteral {
                    columns: column_names,
                    rows,
                };

                log::debug!("lowering literal relation table, columns = {columns:?}");
                let relation = rq::Relation {
                    kind: rq::RelationKind::Literal(lit),
                    columns,
                };

                self.table_buffer.push(TableDecl {
                    id: tid,
                    name: None,
                    relation,
                });

                // return an instance of this new table
                self.create_a_table_instance(id, None, tid)
            }

            _ => {
                let found_str = write_pl(expr.clone());
                let mut error = Error::new(Reason::Expected {
                    who: None,
                    expected: "a pipeline that resolves to a table".to_string(),
                    found: format!("`{}`", found_str),
                });

                // Provide better hints for common mistakes
                if found_str.starts_with("internal std.sub") {
                    // This is likely a negative number or expression that should be wrapped in parentheses
                    error = error.push_hint(
                        "wrap negative numbers in parentheses, e.g. `sort (-column_name)`",
                    );
                } else {
                    error = error.push_hint("`from` statement might be missing?");
                }

                return Err(error.with_span(expr.span));
            }
        })
    }

    fn redirect_mappings(&mut self, redirects: HashMap<CId, CId>) {
        for target in self.node_mapping.values_mut() {
            match target {
                LoweredTarget::Compute(cid) => {
                    if let Some(new) = redirects.get(cid) {
                        *cid = *new;
                    }
                }
                LoweredTarget::Input(mapping) => {
                    for (cid, _) in mapping.values_mut() {
                        if let Some(new) = redirects.get(cid) {
                            *cid = *new;
                        }
                    }
                }
            }
        }
    }

    fn create_a_table_instance(
        &mut self,
        id: usize,
        name: Option<String>,
        tid: TId,
    ) -> rq::TableRef {
        // create instance columns from table columns
        let table = self.table_buffer.iter().find(|t| t.id == tid).unwrap();

        // deduplicate named columns and wildcards, but keep every unnamed
        // column: each is a distinct value, not a repeat of the previous one
        let mut seen = HashSet::new();
        let columns = (table.relation.columns.iter())
            .filter(|col| matches!(col, RelationColumn::Single(None)) || seen.insert(*col))
            .cloned()
            .map(|col| (col, self.cid.gen()))
            .collect_vec();

        log::debug!("... columns = {columns:?}");

        let input_cids: HashMap<_, _> = columns
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, (col, cid))| (col, (cid, index)))
            .collect();
        self.node_mapping
            .insert(id, LoweredTarget::Input(input_cids));
        rq::TableRef {
            source: tid,
            name,
            columns,
            prefer_cte: true,
        }
    }

    /// Whether `name` is a table that the current pipeline reads from or
    /// joins. In SQL such a name refers to the whole row (Postgres reads it as
    /// a composite value), so it is written by name rather than rejected.
    fn is_pipeline_input(&self, name: &str) -> bool {
        self.pipeline.iter().any(|t| match t {
            Transform::From(table_ref)
            | Transform::Join {
                with: table_ref, ..
            } => table_ref.name.as_deref() == Some(name),
            _ => false,
        })
    }

    fn lower_relation(&mut self, expr: pl::Expr) -> Result<rq::Relation> {
        let span = expr.span;
        let lineage = expr.lineage.clone();
        let prev_pipeline = self.pipeline.drain(..).collect_vec();

        self.lower_pipeline(expr, None)?;

        let mut transforms = self.pipeline.drain(..).collect_vec();
        let columns = self.push_select(lineage, &mut transforms).with_span(span)?;

        self.pipeline = prev_pipeline;

        let relation = rq::Relation {
            kind: rq::RelationKind::Pipeline(transforms),
            columns,
        };
        Ok(relation)
    }

    // Result is stored in self.pipeline
    fn lower_pipeline(&mut self, ast: pl::Expr, closure_param: Option<usize>) -> Result<()> {
        let transform_call = match ast.kind {
            pl::ExprKind::TransformCall(transform) => transform,
            pl::ExprKind::Func(closure) => {
                let param = closure.params.first();
                let param = param.and_then(|p| p.name.parse::<usize>().ok());
                return self.lower_pipeline(*closure.body, param);
            }
            _ => {
                if let Some(target) = ast.target_id {
                    if Some(target) == closure_param {
                        // ast is a closure param, so we can skip pushing From
                        return Ok(());
                    }
                }

                let table_ref = self.lower_table_ref(ast)?;
                self.pipeline.push(Transform::From(table_ref));
                return Ok(());
            }
        };

        // lower input table
        self.lower_pipeline(*transform_call.input, closure_param)?;

        // ... and continues with transforms created in this function

        let window = rq::Window {
            frame: WindowFrame {
                kind: transform_call.frame.kind,
                range: self.lower_range(transform_call.frame.range)?,
            },
            partition: if let Some(partition) = transform_call.partition {
                self.declare_as_columns(*partition, false)?
            } else {
                vec![]
            },
            sort: self.lower_sorts(transform_call.sort)?,
        };
        self.window = Some(window);

        match *transform_call.kind {
            pl::TransformKind::Derive { assigns, .. } => {
                self.declare_as_columns(*assigns, false)?;
            }
            pl::TransformKind::Select { assigns, .. } => {
                let cids = self.declare_as_columns(*assigns, false)?;
                self.pipeline.push(Transform::Select(cids));
            }
            pl::TransformKind::Filter { filter, .. } => {
                let filter = self.lower_expr(*filter)?;

                self.pipeline.push(Transform::Filter(filter));
            }
            pl::TransformKind::Aggregate { assigns, .. } => {
                let window = self.window.take();

                let compute = self.declare_as_columns(*assigns, true)?;

                let partition = window.unwrap().partition;
                self.pipeline
                    .push(Transform::Aggregate { partition, compute });
            }
            pl::TransformKind::Sort { by, .. } => {
                let sorts = self.lower_sorts(by)?;
                self.pipeline.push(Transform::Sort(sorts));
            }
            pl::TransformKind::Take { range, .. } => {
                let window = self.window.take().unwrap_or_default();
                let range = self.lower_range(range)?;

                validate_take_range(&range, ast.span)?;

                self.pipeline.push(Transform::Take(rq::Take {
                    range,
                    partition: window.partition,
                    sort: window.sort,
                }));
            }
            pl::TransformKind::Join {
                side, with, filter, ..
            } => {
                let with = self.lower_table_ref(*with)?;

                let transform = Transform::Join {
                    side,
                    with,
                    filter: self.lower_expr(*filter)?,
                };
                self.pipeline.push(transform);
            }
            pl::TransformKind::Append(bottom) => {
                let mut bottom = self.lower_table_ref(*bottom)?;
                bottom.prefer_cte = false;

                self.pipeline.push(Transform::Append(bottom));
            }
            pl::TransformKind::Loop(pipeline) => {
                let relation = self.lower_relation(*pipeline)?;
                let mut pipeline = relation.kind.into_pipeline().unwrap();

                // last select is not needed here
                pipeline.pop();

                self.pipeline.push(Transform::Loop(pipeline));
            }
            pl::TransformKind::Group { .. } | pl::TransformKind::Window { .. } => unreachable!(
                "transform `{}` cannot be lowered.",
                (*transform_call.kind).as_ref()
            ),
        }
        self.window = None;

        // result is stored in self.pipeline
        Ok(())
    }

    fn lower_range(&mut self, range: Range<Box<pl::Expr>>) -> Result<Range<rq::Expr>> {
        Ok(Range {
            start: range.start.map(|x| self.lower_expr(*x)).transpose()?,
            end: range.end.map(|x| self.lower_expr(*x)).transpose()?,
        })
    }

    fn lower_sorts(&mut self, by: Vec<ColumnSort<Box<pl::Expr>>>) -> Result<Vec<ColumnSort<CId>>> {
        by.into_iter()
            .map(|ColumnSort { column, direction }| {
                let column = self.declare_as_column(*column, false)?;
                Ok(ColumnSort { direction, column })
            })
            .try_collect()
    }

    /// Append a Select of final table columns derived from frame
    fn push_select(
        &mut self,
        lineage: Option<Lineage>,
        transforms: &mut Vec<Transform>,
    ) -> Result<Vec<RelationColumn>> {
        let lineage = lineage.unwrap_or_default();

        log::debug!("push_select of a frame: {lineage:?}");

        let mut columns = Vec::new();

        // The frame names a column of a table instance once for each column of
        // the relation that the instance kept it for. Output it once, but keep
        // the repeats that a transform here adds, as in `select {j.*, j.id}`.
        let mut from_inputs = HashSet::new();

        // normal columns
        for col in &lineage.columns {
            match col {
                LineageColumn::Single {
                    target_id,
                    target_name,
                    ..
                } => {
                    let cid = self.lookup_cid(*target_id, target_name.as_ref())?;

                    let is_from_input =
                        target_name.is_some() || self.instance_columns.contains(target_id);
                    if is_from_input && !from_inputs.insert(cid) {
                        continue;
                    }

                    let name = lineage.relation_column_name(col);
                    columns.push((RelationColumn::Single(name), cid));
                }
                LineageColumn::All { input_id, except } => {
                    let Some(input) = lineage.find_input(*input_id) else {
                        return Err(Error::new_simple(
                            "column references a table not accessible in this context",
                        )
                        .push_hint("join is not supported inside group"));
                    };

                    match &self.node_mapping[&input.id] {
                        LoweredTarget::Compute(_cid) => unreachable!(),
                        LoweredTarget::Input(input_cols) => {
                            let mut input_cols = input_cols
                                .iter()
                                .filter(|(c, _)| match c {
                                    RelationColumn::Single(Some(name)) => !except.contains(name),
                                    _ => true,
                                })
                                .collect_vec();
                            input_cols.sort_by_key(|e| e.1 .1);

                            for (col, (cid, _)) in input_cols {
                                if self.left_out.contains(cid) || !from_inputs.insert(*cid) {
                                    continue;
                                }
                                columns.push((col.clone(), *cid));
                            }
                        }
                    }
                }
            }
        }

        let (cols, cids) = columns.into_iter().unzip();

        log::debug!("... cids={cids:?}");
        transforms.push(Transform::Select(cids));

        Ok(cols)
    }

    fn declare_as_columns(&mut self, exprs: pl::Expr, is_aggregation: bool) -> Result<Vec<CId>> {
        // special case: reference to a tuple that is a relational input
        if exprs.ty.as_ref().is_some_and(|x| x.kind.is_tuple()) && exprs.kind.is_ident() {
            // return all contained columns
            let input_id = exprs.target_id.as_ref().unwrap();
            let id_mapping = self.node_mapping.get(input_id).unwrap();
            let input_columns = id_mapping.as_input().unwrap();
            return Ok(input_columns
                .iter()
                .sorted_by_key(|c| c.1 .1)
                .map(|(_, (cid, _))| *cid)
                .filter(|cid| !self.left_out.contains(cid))
                .collect_vec());
        }

        let mut r = Vec::new();

        match exprs.kind {
            pl::ExprKind::All { within, except } => {
                // special case: ExprKind::All
                r.extend(self.find_selected_all(*within, Some(*except))?);
            }
            pl::ExprKind::Tuple(fields) => {
                // tuple unpacking
                for expr in fields {
                    r.extend(self.declare_as_columns(expr, is_aggregation)?);
                }
            }
            _ => {
                // base case
                r.push(self.declare_as_column(exprs, is_aggregation)?);
            }
        }
        Ok(r)
    }

    fn find_selected_all(
        &mut self,
        within: pl::Expr,
        except: Option<pl::Expr>,
    ) -> Result<Vec<CId>> {
        let mut selected = self.declare_as_columns(within, false)?;
        if let Some(except) = except {
            let except: HashSet<_> = self.find_except_ids(except)?;
            selected.retain(|t| !except.contains(t));
        }
        Ok(selected)
    }

    fn find_except_ids(&mut self, except: pl::Expr) -> Result<HashSet<CId>> {
        let pl::ExprKind::Tuple(fields) = except.kind else {
            return Ok(HashSet::new());
        };

        let mut res = HashSet::new();
        for e in fields {
            // The resolver sets `target_id` only on identifiers, so any other
            // expression (`a + 1`, a literal, ...) can't name a column to exclude.
            match (&e.kind, e.target_id) {
                (pl::ExprKind::Ident(_), Some(_))
                    if e.ty.as_ref().is_some_and(|x| x.kind.is_tuple()) =>
                {
                    res.extend(self.find_selected_all(e, None).with_span(except.span)?);
                }
                (pl::ExprKind::Ident(ident), Some(id)) => {
                    res.insert(
                        self.lookup_cid(id, Some(&ident.name))
                            .with_span(except.span)?,
                    );
                }
                // A relation name (`!{u}`) or a nested tuple (`!{ {a, b} }`).
                (pl::ExprKind::Tuple(_), _) => {
                    res.extend(self.find_except_ids(e)?);
                }
                // A nested complement (`!{!{a}}`).
                (pl::ExprKind::All { within, except }, _) => {
                    res.extend(self.find_selected_all(*within.clone(), Some(*except.clone()))?);
                }
                _ => {
                    return Err(
                        Error::new_simple("columns to exclude must be referenced by name")
                            .with_span(e.span),
                    );
                }
            }
        }
        Ok(res)
    }

    fn declare_as_column(
        &mut self,
        mut expr_ast: pl::Expr,
        is_aggregation: bool,
    ) -> Result<rq::CId> {
        // short-circuit if this node has already been lowered
        if let Some(LoweredTarget::Compute(lowered)) = self.node_mapping.get(&expr_ast.id.unwrap())
        {
            return Ok(*lowered);
        }

        // copy metadata before lowering
        let alias = expr_ast.alias.clone();
        let has_alias = alias.is_some();
        let needs_window = expr_ast.needs_window;
        expr_ast.needs_window = false;
        let alias_for = if has_alias {
            expr_ast.kind.as_ident().map(|x| x.name.clone())
        } else {
            None
        };
        let id = expr_ast.id.unwrap();

        // lower
        let expr = self.lower_expr(expr_ast)?;

        // don't create new ColumnDef if expr is just a ColumnRef with no renaming
        if let rq::ExprKind::ColumnRef(cid) = &expr.kind {
            if !needs_window && (!has_alias || alias == alias_for) {
                self.node_mapping.insert(id, LoweredTarget::Compute(*cid));
                return Ok(*cid);
            }
        }

        // determine window
        let window = if needs_window {
            self.window.clone()
        } else {
            None
        };

        // construct ColumnDef
        let cid = self.cid.gen();
        let compute = rq::Compute {
            id: cid,
            expr,
            window,
            is_aggregation,
        };
        self.node_mapping.insert(id, LoweredTarget::Compute(cid));

        self.pipeline.push(Transform::Compute(compute));
        Ok(cid)
    }

    fn lower_expr(&mut self, expr: pl::Expr) -> Result<rq::Expr> {
        let span = expr.span;

        if expr.needs_window {
            let span = expr.span;
            let cid = self.declare_as_column(expr, false)?;

            let kind = rq::ExprKind::ColumnRef(cid);
            return Ok(rq::Expr { kind, span });
        }

        let kind = match expr.kind {
            pl::ExprKind::Ident(ident) => {
                log::debug!("lowering ident {ident} (target {:?})", expr.target_id);

                if expr.ty.as_ref().is_some_and(|x| x.kind.is_tuple()) {
                    // special case: tuple ref
                    let expr = pl::Expr {
                        kind: pl::ExprKind::Ident(ident),
                        ..expr
                    };
                    let selected = self.find_selected_all(expr, None)?;

                    if selected.len() == 1 {
                        rq::ExprKind::ColumnRef(selected[0])
                    } else {
                        return Err(
                            Error::new_simple("This wildcard usage is not yet supported.")
                                .with_span(span),
                        );
                    }
                } else if let Some(id) = expr.target_id {
                    // base case: column ref
                    let cid = self.lookup_cid(id, Some(&ident.name)).with_span(span)?;

                    rq::ExprKind::ColumnRef(cid)
                } else if expr.ty.as_ref().is_some_and(|x| x.is_relation())
                    && !self.is_pipeline_input(&ident.name)
                {
                    return Err(table_variable_as_scalar(span));
                } else {
                    // fallback: unresolved ident
                    // Let's hope that the database engine can resolve it.
                    rq::ExprKind::SString(vec![InterpolateItem::String(ident.name)])
                }
            }
            pl::ExprKind::All { within, except } => {
                let selected = self.find_selected_all(*within, Some(*except))?;

                if selected.len() == 1 {
                    rq::ExprKind::ColumnRef(selected[0])
                } else {
                    return Err(
                        Error::new_simple("This wildcard usage is not yet supported.")
                            .with_span(span),
                    );
                }
            }
            pl::ExprKind::Literal(literal) => rq::ExprKind::Literal(literal),

            pl::ExprKind::SString(items) => {
                rq::ExprKind::SString(self.lower_interpolations(items)?)
            }
            pl::ExprKind::FString(items) => {
                let mut res = None;
                for item in items {
                    let item = Some(match item {
                        pl::InterpolateItem::String(string) => str_lit(string),
                        pl::InterpolateItem::Expr { expr, .. } => self.lower_expr(*expr)?,
                    });

                    res = rq::maybe_binop(res, "std.concat", item);
                }

                res.unwrap_or_else(|| str_lit("".to_string())).kind
            }
            pl::ExprKind::Case(cases) => rq::ExprKind::Case(
                cases
                    .into_iter()
                    .map(|case| -> Result<_> {
                        Ok(SwitchCase {
                            condition: self.lower_expr(*case.condition)?,
                            value: self.lower_expr(*case.value)?,
                        })
                    })
                    .try_collect()?,
            ),
            pl::ExprKind::RqOperator { name, args } => {
                // Check for relation types used as operator arguments
                for arg in &args {
                    if arg.ty.as_ref().is_some_and(|x| x.is_relation()) {
                        return Err(table_variable_as_scalar(arg.span));
                    }
                }

                let args = args.into_iter().map(|x| self.lower_expr(x)).try_collect()?;

                rq::ExprKind::Operator { name, args }
            }
            pl::ExprKind::Param(id) => rq::ExprKind::Param(id),

            pl::ExprKind::Tuple(_) => {
                return Err(
                    Error::new_simple("table instance cannot be referenced directly")
                        .push_hint("column name might be missing?")
                        .with_span(span),
                );
            }

            pl::ExprKind::Array(exprs) => rq::ExprKind::Array(
                exprs
                    .into_iter()
                    .map(|x| self.lower_expr(x))
                    .try_collect()?,
            ),

            pl::ExprKind::FuncCall(_) | pl::ExprKind::Func(_) | pl::ExprKind::TransformCall(_) => {
                log::debug!("cannot lower {expr:?}");
                return Err(Error::new(Reason::Unexpected {
                    found: format!("`{}`", write_pl(expr.clone())),
                })
                .push_hint("this is probably a 'bad type' error (we are working on that)")
                .with_span(expr.span));
            }

            pl::ExprKind::Internal(_) => {
                return Err(Error::new_assert(format!(
                    "Unresolved lowering: {}",
                    write_pl(expr)
                )))
            }
        };

        Ok(rq::Expr { kind, span })
    }

    fn lower_interpolations(
        &mut self,
        items: Vec<InterpolateItem<pl::Expr>>,
    ) -> Result<Vec<InterpolateItem<rq::Expr>>> {
        items
            .into_iter()
            .map(|i| {
                Ok(match i {
                    InterpolateItem::String(s) => InterpolateItem::String(s),
                    // A table variable interpolated into an s-string is
                    // written as its name, for the database to resolve.
                    InterpolateItem::Expr { expr, .. }
                        if expr.kind.is_ident()
                            && expr.target_id.is_none()
                            && expr.ty.as_ref().is_some_and(|x| x.is_relation()) =>
                    {
                        let name = expr.kind.into_ident().unwrap().name;
                        InterpolateItem::Expr {
                            expr: Box::new(rq::Expr {
                                kind: rq::ExprKind::SString(vec![InterpolateItem::String(name)]),
                                span: expr.span,
                            }),
                            format: None,
                        }
                    }
                    InterpolateItem::Expr { expr, .. } => InterpolateItem::Expr {
                        expr: Box::new(self.lower_expr(*expr)?),
                        format: None,
                    },
                })
            })
            .try_collect()
    }

    fn lookup_cid(&mut self, id: usize, name: Option<&String>) -> Result<CId> {
        let cid = match self.node_mapping.get(&id) {
            Some(LoweredTarget::Compute(cid)) => *cid,
            Some(LoweredTarget::Input(input_columns)) => {
                let name = match name {
                    Some(v) => RelationColumn::Single(Some(v.clone())),
                    None => return Err(Error::new_simple(
                        "This table contains unnamed columns that need to be referenced by name",
                    )
                    .with_span(self.root_mod.span_map.get(&id).cloned())
                    .push_hint("the name may have been overridden later in the pipeline.")),
                };
                log::trace!("lookup cid of name={name:?} in input {input_columns:?}");

                if let Some((cid, _)) = input_columns.get(&name) {
                    *cid
                } else {
                    return Err(Error::new_assert(format!(
                        "cannot find cid by id={id} and name={name:?}"
                    )));
                }
            }
            None => {
                return Err(Error::new_bug(3870))?;
            }
        };

        Ok(cid)
    }
}

/// Attempts to extract column names from an S-String to avoid wildcards when possible
fn try_extract_sql_columns(
    columns: Vec<RelationColumn>,
    items: &[InterpolateItem<rq::Expr>],
) -> Vec<RelationColumn> {
    use sqlparser::ast;

    let mut has_wildcard = false;

    let sql_columns = items
        .iter()
        .map(|item| match item {
            InterpolateItem::String(s) => {
                let sql_ast =
                    sqlparser::parser::Parser::parse_sql(&sqlparser::dialect::GenericDialect {}, s)
                        .map_err(|err| format!("could not parse {item:?}: {err:?}"))?;
                if sql_ast.len() != 1 {
                    return Err(format!(
                        "expected exactly one statement, got {}",
                        sql_ast.len()
                    ));
                }

                let statement = sql_ast.into_iter().next().unwrap();

                if let sqlparser::ast::Statement::Query(query) = statement {
                    if let sqlparser::ast::SetExpr::Select(select_stmt) = *query.body {
                        select_stmt
                            .projection
                            .into_iter()
                            .map(|expr| match expr {
                                ast::SelectItem::UnnamedExpr(expr) => {
                                    if let ast::Expr::Identifier(ast::Ident { value, .. }) = expr {
                                        Ok(value)
                                    } else {
                                        Err(format!("Only Idents are supported, got {expr:?}"))
                                    }
                                }
                                ast::SelectItem::ExprWithAlias { alias, .. } => Ok(alias.value), // Store alias
                                ast::SelectItem::ExprWithAliases { .. } => Err(
                                    "Multi-alias projection (`expr AS (a, b)`) is not supported"
                                        .into(),
                                ),
                                ast::SelectItem::QualifiedWildcard(_, _)
                                | ast::SelectItem::Wildcard(_) => {
                                    has_wildcard = true;
                                    Err("columns contain a wildcard".into())
                                }
                            })
                            .collect::<Result<Vec<String>, String>>()
                    } else {
                        Err(format!("not a SELECT statement: {query:?}"))
                    }
                } else {
                    Err(format!("not a Query: {statement:?}"))
                }
            }
            InterpolateItem::Expr { .. } => Err(format!(
                "could not extract columns from item {item:?}: not a string"
            )),
        })
        .collect::<Result<Vec<Vec<String>>, _>>();

    let sql_columns = match sql_columns {
        Ok(sql_columns) => sql_columns,
        Err(cause) => {
            log::warn!("Could not extract SQL columns: {cause}");
            return columns;
        }
    }
    .into_iter()
    .flatten()
    // deduplicate extracted columns, but preserve their order
    .unique()
    .collect_vec();

    if has_wildcard {
        log::debug!("s-string contains a wildcard, skipping column extraction");
        return columns;
    }

    columns
        .into_iter()
        .filter(|column| matches!(column, RelationColumn::Single(_)))
        .chain(
            sql_columns
                .into_iter()
                .map(|col| RelationColumn::Single(Some(col))),
        )
        .collect()
}

fn str_lit(string: String) -> rq::Expr {
    rq::Expr {
        kind: rq::ExprKind::Literal(Literal::String(string)),
        span: None,
    }
}

fn table_variable_as_scalar(span: Option<Span>) -> Error {
    Error::new_simple("table variable cannot be used as a scalar value")
        .push_hint("use a join instead, or inline the subquery")
        .with_span(span)
}

fn validate_take_range(range: &Range<rq::Expr>, span: Option<Span>) -> Result<()> {
    fn bound_as_int(bound: &Option<rq::Expr>) -> Option<Option<&i64>> {
        bound
            .as_ref()
            .map(|e| e.kind.as_literal().and_then(|l| l.as_integer()))
    }

    fn bound_display(bound: Option<Option<&i64>>) -> String {
        bound
            .map(|x| x.map(|l| l.to_string()).unwrap_or_else(|| "?".to_string()))
            .unwrap_or_default()
    }

    let start = bound_as_int(&range.start);
    let end = bound_as_int(&range.end);

    let start_ok = if let Some(start) = start {
        start.map(|s| *s >= 1).unwrap_or(false)
    } else {
        true
    };

    let end_ok = if let Some(end) = end {
        end.map(|e| *e >= 1).unwrap_or(false)
    } else {
        true
    };

    if !start_ok || !end_ok {
        let range_display = format!("{}..{}", bound_display(start), bound_display(end));
        Err(Error::new(Reason::Expected {
            who: Some("take".to_string()),
            expected: "a positive int range".to_string(),
            found: range_display,
        })
        .with_span(span))
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct TableExtractor {
    path: Vec<String>,

    tables: Vec<(Ident, (decl::TableDecl, Option<usize>))>,
}

impl TableExtractor {
    /// Finds table declarations in a module, recursively.
    fn extract(root_module: &Module) -> Vec<(Ident, (decl::TableDecl, Option<usize>))> {
        let mut te = TableExtractor::default();
        te.extract_from_module(root_module);
        te.tables
    }

    /// Finds table declarations in a module, recursively.
    fn extract_from_module(&mut self, namespace: &Module) {
        for (name, entry) in &namespace.names {
            self.path.push(name.clone());

            match &entry.kind {
                DeclKind::Module(ns) => {
                    self.extract_from_module(ns);
                }
                DeclKind::TableDecl(table) => {
                    let fq_ident = Ident::from_path(self.path.clone());
                    self.tables
                        .push((fq_ident, (table.clone(), entry.declared_at)));
                }
                _ => {}
            }
            self.path.pop();
        }
    }
}

/// Does a topological sort of the pipeline definitions and prunes all definitions that
/// are not needed for the main pipeline. To do this, it needs to collect references
/// between pipelines.
fn toposort_tables(
    tables: Vec<(Ident, (decl::TableDecl, Option<usize>))>,
    main_table: &Ident,
) -> Vec<(Ident, (decl::TableDecl, Option<usize>))> {
    let tables: HashMap<_, _, RandomState> = HashMap::from_iter(tables);

    let mut dependencies: Vec<(Ident, Vec<Ident>)> = Vec::new();
    for (ident, table) in &tables {
        let deps = if let TableExpr::RelationVar(e) = &table.0.expr {
            TableDepsCollector::collect(*e.clone())
        } else {
            vec![]
        };

        dependencies.push((ident.clone(), deps));
    }

    // sort just to make sure lowering is stable
    dependencies.sort_by(|a, b| a.0.cmp(&b.0));

    let sort = toposort(&dependencies, Some(main_table)).unwrap();

    let mut tables = tables;
    sort.into_iter()
        .map(|ident| tables.remove_entry(ident).unwrap())
        .collect_vec()
}

#[derive(Default)]
struct TableDepsCollector {
    deps: Vec<Ident>,
}

impl TableDepsCollector {
    fn collect(expr: pl::Expr) -> Vec<Ident> {
        let mut c = TableDepsCollector::default();
        c.fold_expr(expr).unwrap();
        c.deps
    }
}

impl PlFold for TableDepsCollector {
    fn fold_expr(&mut self, mut expr: pl::Expr) -> Result<pl::Expr> {
        expr.kind = match expr.kind {
            pl::ExprKind::Ident(ref ident) => {
                if let Some(ty) = &expr.ty {
                    if ty.is_relation() {
                        self.deps.push(ident.clone());
                    }
                }
                expr.kind
            }
            pl::ExprKind::TransformCall(tc) => {
                pl::ExprKind::TransformCall(self.fold_transform_call(tc)?)
            }
            pl::ExprKind::Func(func) => pl::ExprKind::Func(Box::new(self.fold_func(*func)?)),

            // optimization: don't recurse into anything else than TransformCalls and Func
            _ => expr.kind,
        };
        Ok(expr)
    }
}

fn get_span_of_id(l: &Lowerer, id: Option<usize>) -> Option<Span> {
    id.and_then(|id| l.root_mod.span_map.get(&id)).cloned()
}

fn with_span_if_not_exists<'a, F>(get_span: F) -> impl FnOnce(Error) -> Error + 'a
where
    F: FnOnce() -> Option<Span> + 'a,
{
    move |e| {
        if e.span.is_some() {
            return e;
        }

        e.with_span(get_span())
    }
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;

    #[test]
    fn test_missing_main_path_ignores_default_main() {
        // `main` produces a value, but the requested main path `bar` doesn't
        // exist, so the error shouldn't blame `main`
        let pl = crate::prql_to_pl("let main = (from e | filter a | in 5..10)").unwrap();
        let err = crate::pl_to_rq_tree(pl, &["bar".to_string()], &[]).unwrap_err();
        assert_snapshot!(err.inner[0].reason, @"PRQL queries must begin with 'from'");
    }

    #[test]
    fn test_join_subquery_with_two_wildcards() {
        // #6757: the subquery's two wildcards collapse into one column of its
        // instance, which shifted every later column, so `j.z` resolved to
        // the subquery's inner `b`
        let query = "
        from v
        join j = (from t | join b = u (==id) | select {t.*, b.*, b.z}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.*,
            b.*,
            b.z
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");
    }

    #[test]
    fn test_join_subquery_excludes_one_of_two_same_named_columns() {
        // `j.id` is the `id` of `t`, since the subquery leaves out that of `u`
        let query = "
        from v
        join j = (from t | join u (==id) | select !{u.id}) (v.z == j.z)
        select {v.w, j.id}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.*,
            u.*
          FROM
            t
            INNER JOIN u ON t.id = u.id
        )
        SELECT
          v.w,
          table_0.id
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");

        let query = "
        prql target:sql.duckdb
        from v
        join j = (from t | join u (==id) | select !{u.id}) (v.z == j.z)
        select !{j.id}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.*,
            u.* EXCLUDE (id)
          FROM
            t
            INNER JOIN u ON t.id = u.id
        )
        SELECT
          v.*,
          table_0.* EXCLUDE (id)
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");

        // the subquery `x` has no `id` that `j.id` could refer to
        let query = "
        from j = (from t | join x = (from u | select !{u.id}) (t.id == x.z))
        select !{j.id}
        select {j.c}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *
          FROM
            u
        )
        SELECT
          table_0.c
        FROM
          t
          INNER JOIN table_0 ON t.id = table_0.z
        ");
    }

    #[test]
    fn test_let_with_repeated_wildcards_on_duckdb() {
        // #6766: the instance of `j` keeps one of its repeated columns, but the
        // frame reading it still named each repeat, so DuckDB output `j`'s
        // columns twice
        let query = "
        prql target:sql.duckdb
        let j = (from t | join b = u (==id) | select {t.*, b.*, b.z})
        from j
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        j AS (
          SELECT
            t.*,
            b.*,
            b.z
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          *
        FROM
          j
        ");
    }

    #[test]
    fn test_join_subquery_with_repeated_wildcards_on_duckdb() {
        // #6766
        let query = "
        prql target:sql.duckdb
        from v
        join j = (from t | join b = u (==id) | select {t.*, b.*, b.z}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.*,
            b.*,
            b.z
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");
    }

    #[test]
    fn test_join_subquery_with_column_merged_into_wildcard() {
        // #6766: `t.id` and the `id` of `b.*` are one column of the instance,
        // which the outer select output again before `table_0.*`
        let query = "
        from v
        join j = (from t | join b = u (==id) | select {t.id, b.*}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.id,
            b.*
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");

        let query = "
        from v
        join j = (from t | select {id, a} | join b = u (==id)) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.id,
            t.a,
            b.*
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");
    }

    #[test]
    fn test_merged_column_selected_twice_keeps_its_name() {
        // the resolver leaves the first `z` unnamed, as the second shadows it
        let query = "
        let j = (from t | join b = u (==id) | select {t.*, b.*, b.z})
        from j
        select {z, a, z}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        j AS (
          SELECT
            t.*,
            b.*,
            b.z
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          z,
          a
        FROM
          j
        ");
    }

    #[test]
    fn test_column_after_wildcard_is_kept() {
        // a column repeated by the query itself, not merged by an instance
        let query = "
        from t
        select {t.*, a}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          a
        FROM
          t
        ");
    }

    #[test]
    fn test_let_over_join_of_open_tables_names_column() {
        // naming a column of `j`, whose frame has a wildcard for each of `t`
        // and `u`, mustn't output that column again after the `*`
        let query = "
        let j = (from t | join u (t.id == u.id))
        from j
        filter z > 51
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        j AS (
          SELECT
            t.*,
            u.*
          FROM
            t
            INNER JOIN u ON t.id = u.id
        )
        SELECT
          *
        FROM
          j
        WHERE
          z > 51
        ");
    }

    #[test]
    fn test_repeat_selected_from_instance_is_kept() {
        // `j.id` is a repeat the query asks for, so it stays after `j.*`
        let query = "
        let j = (from t | join u (==id) | select {t.id, u.*})
        from j
        select {j.*, j.id}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        j AS (
          SELECT
            t.id,
            u.*
          FROM
            t
            INNER JOIN u ON t.id = u.id
        )
        SELECT
          *,
          id
        FROM
          j
        ");
    }

    #[test]
    fn test_join_subquery_excluding_column_hides_it() {
        // the subquery leaves out `t.b`, so `j.*` mustn't name it on the inner `t`
        let query = "
        from v
        join j = (from t | select !{t.b}) (v.w > j.id)
        select {j.*}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *
          FROM
            t
        )
        SELECT
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.w > table_0.id
        ");
    }

    #[test]
    fn test_join_subquery_infers_column_from_wildcard() {
        // #6757: `j.z` is inferred from the subquery's wildcards, the first of
        // which might not belong to the subquery's first input
        let query = "
        from v
        join j = (from t | join b = u (==id) | select {t.*, b.*}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.*,
            b.*
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");

        let query = "
        from v
        join j = (from t | join b = u (==id) | select {b.*}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            b.*
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");
    }
    #[test]
    fn test_join_subquery_named_column_before_wildcard() {
        // #6757: `_self` of `b`'s namespace was created by `t.a`, so pointed
        // to `t` while `j.z` was inferred onto `u`
        let query = "
        from v
        join j = (from t | join b = u (==id) | select {t.a, b.*}) (v.z == j.z)
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            t.a,
            b.*
          FROM
            t
            INNER JOIN u AS b ON t.id = b.id
        )
        SELECT
          v.*,
          table_0.*
        FROM
          v
          INNER JOIN table_0 ON v.z = table_0.z
        ");
    }

    #[test]
    fn test_subquery_infers_column_from_last_wildcard() {
        // A namespace with several wildcards charges an inferred column to the
        // last of them
        let query = "
        from j = (from t | join u (t.id == u.id) | filter u.z > 0)
        select {j.z}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          u.z
        FROM
          t
          INNER JOIN u ON t.id = u.id
        WHERE
          u.z > 0
        ");

        let query = "
        from j = (from t | select {id, a} | join u (t.id == u.id) | join v (u.z == v.z) | filter v.w > 0)
        select {j.w}
        ";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          v.w
        FROM
          t
          INNER JOIN u ON t.id = u.id
          INNER JOIN v ON u.z = v.z
        WHERE
          v.w > 0
        ");
    }
}
