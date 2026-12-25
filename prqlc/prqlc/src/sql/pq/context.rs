//! Context for the PQ anchoring stage: tracks table, column, and relation-instance
//! declarations, and generates fresh IDs and names for tables and columns as RQ is
//! lowered towards SQL.
use std::collections::{HashMap, HashSet};
use std::iter::zip;

use enum_as_inner::EnumAsInner;
use serde::Serialize;

use super::ast::{SqlRelation, SqlTransform};
use crate::ir::pl::Ident;
use crate::ir::rq::{
    fold_table, fold_transform, CId, Compute, Relation, RelationColumn, RelationKind,
    RelationalQuery, RqFold, TId, TableDecl, TableRef, Transform,
};
use crate::sql::pq::positional_mapping::PositionalMapper;
use crate::utils::{IdGenerator, NameGenerator};
use crate::{ir::pl::TableExternRef::LocalTable, Result};

/// The AnchorContext struct stores information about tables and columns, and
/// is used to generate new IDs and names.
#[derive(Default, Debug)]
pub struct AnchorContext {
    pub column_decls: HashMap<CId, ColumnDecl>,
    pub column_names: HashMap<CId, String>,

    pub table_decls: HashMap<TId, SqlTableDecl>,

    /// Names that are known to be in `SELECT * FROM table`, including those of
    /// columns that no longer have a name in PRQL.
    pub names_in_star: HashMap<TId, HashSet<String>>,

    /// Whether the dialect can leave columns out of a `*`
    pub can_exclude: bool,

    pub relation_instances: HashMap<RIId, RelationInstance>,

    pub positional_mapping: PositionalMapper,

    pub col_name: NameGenerator,
    pub table_name: NameGenerator,

    pub cid: IdGenerator<CId>,
    pub tid: IdGenerator<TId>,
    pub riid: IdGenerator<RIId>,
}

#[derive(Debug, Clone)]
pub struct SqlTableDecl {
    #[allow(dead_code)]
    pub id: TId,

    /// Name of the table. Sometimes pull-in from RQ name hints (or database table names).
    /// Generated in postprocessing.
    pub name: Option<Ident>,

    /// When set, any references to this decl will be redirected to the set TId.
    pub redirect_to: Option<TId>,

    /// Relation that still needs to be defined (usually as CTE) so it can be referenced by name.
    /// None means that it has already been defined, or was not needed to be defined in the
    /// first place.
    pub relation: RelationStatus,
}

#[derive(Debug, Clone)]
pub enum RelationStatus {
    /// Table or a common table expression. It can be referenced by name.
    Defined,

    /// Relation expression which is yet to be defined.
    NotYetDefined(RelationAdapter),
}

#[derive(Debug)]
pub struct RelationInstance {
    pub table_ref: TableRef,

    /// When a pipeline is split, [CId]s from first pipeline are assigned a new
    /// [CId] in the second pipeline.
    pub cid_redirects: HashMap<CId, CId>,

    /// All of cids pulled in when using a wildcard
    pub original_cids: Vec<CId>,

    /// Columns that the relation contains only because it is sorted by them.
    pub hidden_cids: Vec<CId>,
}

impl RelationStatus {
    /// Analogous to [Option::take]
    pub fn take_to_define(&mut self) -> RelationStatus {
        std::mem::replace(self, RelationStatus::Defined)
    }
}

/// A relation which may have already been preprocessed.
#[derive(Debug, Clone)]
pub enum RelationAdapter {
    Rq(Relation),
    Preprocessed(Vec<SqlTransform>, Vec<RelationColumn>),
    Pq(SqlRelation),
}

impl From<SqlRelation> for RelationAdapter {
    fn from(rel: SqlRelation) -> Self {
        RelationAdapter::Pq(rel)
    }
}

impl From<Relation> for RelationAdapter {
    fn from(rel: Relation) -> Self {
        RelationAdapter::Rq(rel)
    }
}

/// Table instance id
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct RIId(usize);

impl From<usize> for RIId {
    fn from(id: usize) -> Self {
        RIId(id)
    }
}

/// Column declaration.
#[derive(Debug, PartialEq, Clone, strum::AsRefStr, EnumAsInner)]
pub enum ColumnDecl {
    RelationColumn(RIId, CId, RelationColumn),
    Compute(Box<Compute>),
}

impl AnchorContext {
    /// Returns a new AnchorContext object based on a Query object. This method
    /// generates new IDs and names for tables and columns as needed.
    /// `can_exclude` is whether the dialect can leave columns out of a `*`.
    pub fn of(query: RelationalQuery, can_exclude: bool) -> (Self, Relation) {
        let (cid, tid, query) = IdGenerator::load(query);

        let context = AnchorContext {
            cid,
            tid,
            riid: IdGenerator::new(),
            col_name: NameGenerator::new("_expr_"),
            table_name: NameGenerator::new("table_"),
            can_exclude,
            ..Default::default()
        };
        QueryLoader::load(context, query)
    }

    pub fn register_compute(&mut self, compute: Compute) {
        let id = compute.id;
        let decl = ColumnDecl::Compute(Box::new(compute));
        self.column_decls.insert(id, decl);
    }

    /// Creates a new table instance and registers it in the AnchorContext's
    /// table_instances HashMap. Also generates new IDs and names for columns
    /// as needed.
    pub fn create_relation_instance(
        &mut self,
        table_ref: TableRef,
        cid_redirects: HashMap<CId, CId>,
    ) -> RIId {
        let riid = self.riid.gen();

        for (col, cid) in &table_ref.columns {
            let def = ColumnDecl::RelationColumn(riid, *cid, col.clone());
            self.column_decls.insert(*cid, def);
        }

        let original_cids = table_ref.columns.iter().map(|(_, c)| *c).collect();
        let relation_instance = RelationInstance {
            table_ref,
            cid_redirects,
            original_cids,
            hidden_cids: Vec::new(),
        };

        self.relation_instances.insert(riid, relation_instance);
        riid
    }

    /// Returns the name of a column if it has been given a name already, or generates
    /// a new name for it and registers it in the AnchorContext's column_names HashMap.
    pub(crate) fn ensure_column_name(&mut self, cid: CId) -> Option<&String> {
        // don't name wildcards & named RelationColumns
        let decl = &self.column_decls[&cid];
        if let ColumnDecl::RelationColumn(_, _, col) = decl {
            match col {
                RelationColumn::Single(Some(name)) => {
                    let entry = self.column_names.entry(cid);
                    return Some(entry.or_insert_with(|| name.clone()));
                }
                RelationColumn::Wildcard => return None,
                _ => {}
            }
        }

        let entry = self.column_names.entry(cid);
        Some(entry.or_insert_with(|| self.col_name.gen()))
    }

    /// Settles which columns of a SELECT go by a name that several of them have. A
    /// computed column takes the name of a relation's column, which then gets a
    /// generated one, except where it's selected with a `*` and can't be renamed.
    pub(super) fn yield_shadowed_names(&mut self, selected: &[CId]) {
        let computed: HashSet<String> = (selected.iter())
            .filter(|cid| (self.column_decls.get(cid)).is_some_and(|d| d.is_compute()))
            .filter_map(|cid| self.column_names.get(cid).cloned())
            .collect();
        for cid in selected {
            let Some(ColumnDecl::RelationColumn(_, _, RelationColumn::Single(name))) =
                self.column_decls.get(cid)
            else {
                continue;
            };
            let name = self.column_names.get(cid).or(name.as_ref());
            let is_taken = name.is_some_and(|name| computed.contains(name));
            if is_taken && self.name_in_star(cid, selected).is_none() {
                self.column_names.insert(*cid, self.col_name.gen());
            }
        }
    }

    pub(super) fn load_names(
        &mut self,
        pipeline: &[SqlTransform],
        output_cols: Vec<RelationColumn>,
    ) {
        let output_cids = self.determine_select_columns(pipeline);

        assert_eq!(output_cids.len(), output_cols.len());

        for (cid, col) in zip(output_cids.iter(), output_cols) {
            if let RelationColumn::Single(Some(name)) = col {
                let name = self.name_in_star(cid, &output_cids).unwrap_or(name);
                self.column_names.insert(*cid, name);
            }
        }
    }

    /// The name of a column that is selected with the `*` of its relation, and
    /// so can't be given another one.
    pub(super) fn name_in_star(&self, cid: &CId, selected: &[CId]) -> Option<String> {
        let ColumnDecl::RelationColumn(riid, _, col) = self.column_decls.get(cid)? else {
            return None;
        };
        let name = col.as_single()?.clone()?;
        let has_star = selected.iter().any(|c| {
            matches!(self.column_decls.get(c),
                Some(ColumnDecl::RelationColumn(r, _, RelationColumn::Wildcard)) if r == riid)
        });
        has_star.then_some(name)
    }

    /// Names of the columns that come with the wildcards in `selected`, but aren't
    /// themselves selected.
    pub(super) fn names_hidden_in_stars(&self, selected: &[CId]) -> HashSet<String> {
        let mut names = HashSet::new();
        for cid in selected {
            let decl = self.column_decls.get(cid);
            let Some(ColumnDecl::RelationColumn(riid, _, RelationColumn::Wildcard)) = decl else {
                continue;
            };
            let instance = &self.relation_instances[riid];
            let in_star = self.names_in_star.get(&instance.table_ref.source);
            let mut in_star = in_star.cloned().unwrap_or_default();
            for cid in &instance.original_cids {
                let decl = &self.column_decls[cid];
                if let ColumnDecl::RelationColumn(_, _, RelationColumn::Single(Some(name))) = decl {
                    if self.can_exclude || selected.contains(cid) {
                        in_star.remove(name);
                    }
                }
            }
            names.extend(in_star);
        }
        names
    }

    pub(super) fn determine_select_columns(&self, pipeline: &[SqlTransform]) -> Vec<CId> {
        use SqlTransform::Super;

        if let Some((last, remaining)) = pipeline.split_last() {
            match last {
                SqlTransform::From(table) => {
                    let rel = self.relation_instances.get(table).unwrap();
                    rel.table_ref.columns.iter().map(|(_, cid)| *cid).collect()
                }
                SqlTransform::Join { with, .. } => {
                    let mut cols = self.determine_select_columns(remaining);

                    let with = self.relation_instances.get(with).unwrap();
                    let with = &with.table_ref.columns;
                    cols.extend(with.iter().map(|(_, cid)| *cid));
                    cols
                }
                Super(Transform::Select(cols)) => cols.clone(),
                Super(Transform::Aggregate { partition, compute }) => {
                    [partition.clone(), compute.clone()].concat()
                }
                _ => self.determine_select_columns(remaining),
            }
        } else {
            Vec::new()
        }
    }

    pub(super) fn contains_wildcard(&self, cids: &[CId]) -> bool {
        for cid in cids {
            let decl = &self.column_decls[cid];
            if let ColumnDecl::RelationColumn(_, _, RelationColumn::Wildcard) = decl {
                return true;
            }
        }
        false
    }

    pub fn lookup_table_decl(&self, tid: &TId) -> Option<&SqlTableDecl> {
        let mut tid = tid;
        loop {
            let res = self.table_decls.get(tid)?;
            match &res.redirect_to {
                Some(redirect) => tid = redirect,
                None => return Some(res),
            }
        }
    }
}

/// Loads info about [Query] into [AnchorContext]
struct QueryLoader {
    context: AnchorContext,

    /// Names generated for the unnamed output columns of each table, in order.
    unnamed_column_names: HashMap<TId, Vec<String>>,

    /// Names generated for output columns that would otherwise share their name
    /// with a column of the table's own `*`, by the table and the original name.
    shadowing_column_names: HashMap<(TId, String), String>,
}

impl QueryLoader {
    fn load(context: AnchorContext, mut query: RelationalQuery) -> (AnchorContext, Relation) {
        let mut loader = QueryLoader {
            context,
            unnamed_column_names: HashMap::new(),
            shadowing_column_names: HashMap::new(),
        };

        // Unnamed output columns of a table can be referenced from its instances,
        // so they need names. Generate them up front, before any table refs are loaded.
        for t in &mut query.tables {
            loader.name_unnamed_columns(t);
        }
        let query = loader.rename_shadowing_columns(query);

        for t in query.tables {
            loader.load_table(t).unwrap();
        }
        let relation = loader.fold_relation(query.relation).unwrap();
        (loader.context, relation)
    }

    fn load_table(&mut self, table: TableDecl) -> Result<()> {
        let decl = fold_table(self, table)?;
        let mut name = decl.name.clone().map(Ident::from_name);

        // assume name of the LocalTable that the relation is referencing
        if let RelationKind::ExternRef(LocalTable(table)) = &decl.relation.kind {
            name = Some(table.clone());
        }

        let sql_decl = SqlTableDecl {
            id: decl.id,
            name,
            relation: if matches!(decl.relation.kind, RelationKind::ExternRef(_)) {
                // this relation can be materialized by just using table name as a reference
                // ... i.e. it's already defined.
                RelationStatus::Defined
            } else {
                // this relation should be defined when needed
                RelationStatus::NotYetDefined(decl.relation.into())
            },
            redirect_to: None,
        };

        self.context.table_decls.insert(decl.id, sql_decl);
        Ok(())
    }

    fn name_unnamed_columns(&mut self, table: &mut TableDecl) {
        if matches!(table.relation.kind, RelationKind::ExternRef(_)) {
            return;
        }

        // a generated name must not shadow a column the relation already names
        let taken: HashSet<String> = (table.relation.columns.iter())
            .filter_map(|col| col.as_single().cloned().flatten())
            .collect();

        let mut names = Vec::new();
        for col in &mut table.relation.columns {
            if let RelationColumn::Single(None) = col {
                let name = loop {
                    let name = self.context.col_name.gen();
                    if !taken.contains(&name) {
                        break name;
                    }
                };
                *col = RelationColumn::Single(Some(name.clone()));
                names.push(name);
            }
        }
        if !names.is_empty() {
            self.unnamed_column_names.insert(table.id, names);
        }
    }

    /// Renames columns that share their name with a column of their table's `*`.
    ///
    /// `from invoices | derive {total = total * 0}` is written as
    /// `SELECT *, total * 0 AS total`, which has two columns named `total` when
    /// it's a CTE: a reference to `total` is an error in some databases, and the
    /// wrong column in others. Only columns that are referenced by name need this.
    fn rename_shadowing_columns(&mut self, query: RelationalQuery) -> RelationalQuery {
        let mut refs = ColumnRefs::default();
        let mut query = refs.fold_query(query).unwrap();

        // A column that a table passes on with a `*` is referenced if the table's
        // own column is. Tables are declared before they are used.
        let mut referenced: HashSet<(TId, String)> = (refs.referenced.iter())
            .filter_map(|cid| refs.columns.get(cid))
            .map(|col| (col.table, col.name.clone()))
            .collect();
        for t in query.tables.iter().rev() {
            for (cid, name) in named_outputs(&t.relation) {
                // the order carries over to the tables that read from this one
                if refs.sorted_by.contains(&cid) {
                    referenced.insert((t.id, name.clone()));
                }
                if let Some(col) = refs.columns.get(&cid) {
                    if referenced.contains(&(t.id, name)) {
                        referenced.insert((col.table, col.name.clone()));
                    }
                }
            }
        }

        // generated names must not be ones that the query uses
        let taken: HashSet<String> = (query.tables.iter())
            .flat_map(|t| &t.relation.columns)
            .filter_map(|col| col.as_single().cloned().flatten())
            .collect();

        for t in &mut query.tables {
            let selected = selected_columns(&t.relation).to_vec();

            let mut names = HashSet::new();
            for (wildcard, table) in refs.wildcards_in(&selected) {
                let in_star = self.context.names_in_star.get(&table);
                let mut in_star = in_star.cloned().unwrap_or_default();
                if self.context.can_exclude {
                    for (cid, col) in &refs.columns {
                        if col.wildcard == Some(wildcard) && !selected.contains(cid) {
                            in_star.remove(self.name_of(col.table, &col.name));
                        }
                    }
                }
                names.extend(in_star);
            }

            let hidden = names.clone();
            for (index, col) in t.relation.columns.iter_mut().enumerate() {
                let RelationColumn::Single(Some(name)) = col else {
                    continue;
                };
                let cid = selected.get(index);
                let in_star = cid.filter(|cid| refs.is_in_star(cid, &selected));
                let new_name = if let Some(cid) = in_star {
                    // it keeps the name it has in the `*`
                    let col = &refs.columns[cid];
                    self.name_of(col.table, &col.name).clone()
                } else if hidden.contains(name) && referenced.contains(&(t.id, name.clone())) {
                    loop {
                        let name = self.context.col_name.gen();
                        if !taken.contains(&name) {
                            break name;
                        }
                    }
                } else {
                    name.clone()
                };
                names.insert(new_name.clone());
                let name = std::mem::replace(name, new_name.clone());
                // `group` can select both columns, and then the name is the derived one's
                let key = (t.id, name);
                if in_star.is_none() || !self.shadowing_column_names.contains_key(&key) {
                    self.shadowing_column_names.insert(key, new_name);
                }
            }
            self.context.names_in_star.insert(t.id, names);
        }
        query
    }

    /// The name that column `name` of a table has after renaming
    fn name_of<'a>(&'a self, table: TId, name: &'a String) -> &'a String {
        (self.shadowing_column_names)
            .get(&(table, name.clone()))
            .unwrap_or(name)
    }
}

/// The columns that a pipeline outputs. RQ pipelines end with a `Select`.
fn selected_columns(relation: &Relation) -> &[CId] {
    match (relation.kind.as_pipeline()).and_then(|p| p.last()) {
        Some(Transform::Select(cids)) => cids,
        _ => &[],
    }
}

fn named_outputs(relation: &Relation) -> Vec<(CId, String)> {
    zip(selected_columns(relation), &relation.columns)
        .filter_map(|(cid, col)| Some((*cid, col.as_single()?.clone()?)))
        .collect()
}

/// Finds the columns of table instances, and which of them are referenced by name.
#[derive(Default)]
struct ColumnRefs {
    /// Named columns of table instances
    columns: HashMap<CId, InstanceColumn>,

    /// Wildcards of table instances, and the tables they are of
    wildcards: HashMap<CId, TId>,

    /// Columns that are referenced, other than by being selected with a `*`
    referenced: HashSet<CId>,

    /// Columns that a relation is sorted by
    sorted_by: HashSet<CId>,
}

struct InstanceColumn {
    table: TId,
    name: String,
    /// Wildcard of the same instance
    wildcard: Option<CId>,
}

impl ColumnRefs {
    fn wildcards_in<'a>(&'a self, cids: &'a [CId]) -> impl Iterator<Item = (CId, TId)> + 'a {
        (cids.iter()).filter_map(|cid| Some((*cid, *self.wildcards.get(cid)?)))
    }

    fn is_in_star(&self, cid: &CId, selected: &[CId]) -> bool {
        let wildcard = self.columns.get(cid).and_then(|col| col.wildcard);
        wildcard.is_some_and(|w| selected.contains(&w))
    }
}

impl RqFold for ColumnRefs {
    fn fold_table_ref(&mut self, table_ref: TableRef) -> Result<TableRef> {
        let table = table_ref.source;
        let wildcard = (table_ref.columns.iter())
            .find(|(col, _)| matches!(col, RelationColumn::Wildcard))
            .map(|(_, cid)| *cid);

        self.wildcards.extend(wildcard.map(|cid| (cid, table)));
        for (col, cid) in &table_ref.columns {
            if let RelationColumn::Single(Some(name)) = col {
                let name = name.clone();
                let col = InstanceColumn {
                    table,
                    name,
                    wildcard,
                };
                self.columns.insert(*cid, col);
            }
        }
        Ok(table_ref)
    }

    fn fold_transform(&mut self, transform: Transform) -> Result<Transform> {
        if let Transform::Select(cids) = &transform {
            let by_name = cids.iter().filter(|cid| !self.is_in_star(cid, cids));
            let by_name: Vec<_> = by_name.copied().collect();
            self.referenced.extend(by_name);
            return Ok(transform);
        }
        if let Transform::Sort(sorts) = &transform {
            self.sorted_by.extend(sorts.iter().map(|s| s.column));
        }
        fold_transform(self, transform)
    }

    fn fold_cid(&mut self, cid: CId) -> Result<CId> {
        self.referenced.insert(cid);
        Ok(cid)
    }
}

impl RqFold for QueryLoader {
    fn fold_compute(&mut self, compute: Compute) -> Result<Compute> {
        self.context.register_compute(compute.clone());
        Ok(compute)
    }

    fn fold_table_ref(&mut self, mut table_ref: TableRef) -> Result<TableRef> {
        // instances keep every unnamed column of their table, in order
        if let Some(names) = self.unnamed_column_names.get(&table_ref.source) {
            let unnamed = (table_ref.columns.iter_mut())
                .map(|(col, _)| col)
                .filter(|col| matches!(col, RelationColumn::Single(None)));
            for (col, name) in zip(unnamed, names) {
                *col = RelationColumn::Single(Some(name.clone()));
            }
        }
        for (col, _) in &mut table_ref.columns {
            if let RelationColumn::Single(Some(name)) = col {
                *name = self.name_of(table_ref.source, name).clone();
            }
        }
        Ok(table_ref)
    }
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;

    /// A derived column that reuses the name of a column of its table's `*`
    /// used to be referenced by that ambiguous name (#4752).
    #[test]
    fn test_column_shadows_wildcard_column() {
        assert_snapshot!(crate::tests::compile("
        from invoices
        derive {
          total = invoices.total * 0,
          a = invoices.total * 0,
        }
        into data

        from data
        select {
          total,
          data.total,
          a
        }
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 AS _expr_0,
            total * 0 AS a
          FROM
            invoices
        )
        SELECT
          _expr_0 AS total,
          a
        FROM
          data
        ");

        // `total` is referenced through a second table, whose `*` includes it
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | derive {total = total * 0})
        let zeros = (from data | filter total == 0)
        from zeros
        select {id, total}
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 AS _expr_0
          FROM
            invoices
        ),
        zeros AS (
          SELECT
            *
          FROM
            data
          WHERE
            _expr_0 = 0
        )
        SELECT
          id,
          _expr_0 AS total
        FROM
          zeros
        ");

        // the join has two columns named `total`, so neither can be sorted by
        // the name in the projection
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | derive {total = total * 0})
        from data
        join b (==id)
        select {data.total, b.x}
        sort {data.total}
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 AS _expr_0
          FROM
            invoices
        )
        SELECT
          data._expr_0 AS total,
          b.x
        FROM
          data
          INNER JOIN b ON data.id = b.id
        ORDER BY
          data._expr_0
        ");
    }

    #[test]
    fn test_star_of_relation_with_excluded_column() {
        // `r.*` still lists `g`, which no relation declares. The SQL isn't valid
        // yet, but it mustn't panic.
        assert!(crate::tests::compile(
            "
        prql target:sql.duckdb
        from l=d
        join r=(from d | select !{g}) (r.t == l.t + 1)
        select {r.*, l.g}
        "
        )
        .is_ok());
    }

    #[test]
    fn test_column_shadows_wildcard_column_unambiguous() {
        // `total` isn't referenced by name, so it can keep it
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | derive {total = total * 0})
        from data
        take 5
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 AS total
          FROM
            invoices
        )
        SELECT
          *
        FROM
          data
        LIMIT
          5
        ");

        // where the dialect can leave the original out of the `*`, there's only
        // one `total`
        assert_snapshot!(crate::tests::compile("
        prql target:sql.duckdb
        let data = (from invoices | select !{total} | derive {total = 5})
        from data
        filter total > 3
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            * EXCLUDE (total),
            5 AS total
          FROM
            invoices
        )
        SELECT
          *
        FROM
          data
        WHERE
          total > 3
        ");
        assert_snapshot!(crate::tests::compile("
        prql target:sql.postgres
        let data = (from invoices | select !{total} | derive {total = 5})
        from data
        filter total > 3
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            5 AS _expr_0
          FROM
            invoices
        )
        SELECT
          *
        FROM
          data
        WHERE
          _expr_0 > 3
        ");
    }

    #[test]
    fn test_column_shadows_wildcard_column_between_splits() {
        // `take` makes a CTE out of a pipeline whose `*` has the first `total`
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | derive {total = total + 1})
        from data
        filter total < 1000
        derive {total = id}
        take 3
        filter total > 1
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total + 1 AS _expr_0
          FROM
            invoices
        ),
        table_0 AS (
          SELECT
            *,
            id AS _expr_1
          FROM
            data
          WHERE
            _expr_0 < 1000
          LIMIT
            3
        )
        SELECT
          *
        FROM
          table_0
        WHERE
          _expr_1 > 1
        ");
    }

    #[test]
    fn test_column_shadows_wildcard_column_group() {
        // `group` selects the original `total` as well as the derived one
        assert_snapshot!(crate::tests::compile("
        prql target:sql.duckdb
        let data = (from invoices | derive {total = total} | derive {total = total + 1} | group {id, total} (take 1))
        from data
        select {id, total}
        ").unwrap(), @"
        WITH
        data AS (
          SELECT DISTINCT
            ON (id, total + 1) id,
            total + 1 AS _expr_0,
            * EXCLUDE (id)
          FROM
            invoices
        )
        SELECT
          id,
          _expr_0 AS total
        FROM
          data
        ");

        // the split within `last` leaves out the `id` of `data`, so its own `id`
        // can keep its name
        assert_snapshot!(crate::tests::compile("
        prql target:sql.duckdb
        let data = (from invoices | derive {id = id - total} | group {id, total} (take 1))
        let last = (from data | derive {id = total} | filter total > 2 | group {id, total} (take 1))
        from last
        select {id}
        ").unwrap(), @r#"
        WITH
        data AS (
          SELECT DISTINCT
            ON (id - total, total) id - total AS id,
            *
          FROM
            invoices
        ),
        table_0 AS (
          SELECT
            total AS id,
            * EXCLUDE (id)
          FROM
            data
        ),
        "last" AS (
          SELECT DISTINCT
            ON (id, total) *
          FROM
            table_0
          WHERE
            total > 2
        )
        SELECT
          id
        FROM
          "last"
        "#);
    }

    #[test]
    fn test_column_shadows_wildcard_column_sort() {
        // the relation is sorted by the original `total`
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | sort {total} | derive {total = total * 0 - id})
        from data
        take 1
        select {id, total}
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 - id AS _expr_0
          FROM
            invoices
        )
        SELECT
          id,
          _expr_0 AS total
        FROM
          data
        ORDER BY
          data.total
        LIMIT
          1
        ");

        // the relation is sorted by the derived `total`, which isn't
        // referenced otherwise
        assert_snapshot!(crate::tests::compile("
        let data = (from invoices | derive {total = total * 0 - id} | sort {total})
        from data
        take 2
        ").unwrap(), @"
        WITH
        data AS (
          SELECT
            *,
            total * 0 - id AS _expr_0
          FROM
            invoices
        )
        SELECT
          *
        FROM
          data
        ORDER BY
          _expr_0
        LIMIT
          2
        ");
    }
}
