use std::collections::HashSet;

use itertools::Itertools;

use super::Resolver;
use crate::ir::decl::{Decl, DeclKind, Module};
use crate::ir::pl::{Expr, ExprKind, PlFold};
use crate::pr::Ident;
use crate::pr::TyKind;
use crate::semantic::{NS_INFER, NS_INFER_MODULE, NS_SELF, NS_SHADOWING_COL, NS_THAT, NS_THIS};
use crate::Error;
use crate::Result;
use crate::WithErrorInfo;

impl Resolver<'_> {
    pub(super) fn resolve_ident(&mut self, ident: &Ident) -> Result<Ident, Error> {
        self.resolve_ident_through_imports(ident, &mut HashSet::new())
    }

    /// Resolves `ident`, following import declarations to their targets.
    /// `imports_seen` holds the imports already followed, so a cycle of imports
    /// is reported as an error instead of recursing forever.
    fn resolve_ident_through_imports(
        &mut self,
        ident: &Ident,
        imports_seen: &mut HashSet<Ident>,
    ) -> Result<Ident, Error> {
        let mut res = if let Some(default_namespace) = self.default_namespace.clone() {
            self.resolve_ident_core(ident, Some(&default_namespace))
        } else {
            // Walk up the module hierarchy: start with the fully-qualified
            // path (current_module_path + ident), then strip the innermost
            // ancestor segment on each retry until the prefix is empty.
            let prefix_len = self.current_module_path.len();
            let mut full = ident.clone().prepend(self.current_module_path.clone());
            let mut res = self.resolve_ident_core(&full, None);
            for i in (0..prefix_len).rev() {
                if res.is_ok() {
                    break;
                }
                full.path.remove(i);
                res = self.resolve_ident_core(&full, None);
            }
            res
        };

        match &res {
            Ok(fq_ident) => {
                let decl = self.root_mod.module.get(fq_ident).unwrap();
                if let DeclKind::Import(target) = &decl.kind {
                    let target = target.clone();
                    if !imports_seen.insert(fq_ident.clone()) {
                        return Err(Error::new_simple(format!(
                            "circular import: `{fq_ident}` refers back to itself"
                        )));
                    }
                    return self.resolve_ident_through_imports(&target, imports_seen);
                }
            }
            Err(e) => {
                log::debug!(
                    "cannot resolve `{ident}`: `{e:?}`, root_mod={:#?}",
                    self.root_mod
                );

                // attach available names
                let mut available_names = Vec::new();
                available_names.extend(self.collect_columns_in_module(NS_THIS));
                available_names.extend(self.collect_columns_in_module(NS_THAT));
                if !available_names.is_empty() {
                    let available_names = available_names.iter().map(Ident::to_string).join(", ");
                    res = res.push_hint(format!("available columns: {available_names}"));
                }
            }
        }
        res
    }

    fn collect_columns_in_module(&mut self, mod_name: &str) -> Vec<Ident> {
        let mut cols = Vec::new();

        let Some(module) = self.root_mod.module.names.get(mod_name) else {
            return cols;
        };

        let DeclKind::Module(this) = &module.kind else {
            return cols;
        };

        for (ident, decl) in this.as_decls().into_iter().sorted_by_key(|x| x.1.order) {
            if let DeclKind::Column(_) = decl.kind {
                // A column shadowing a relation's name is nested under
                // `NS_SHADOWING_COL`; present it under the relation's own name
                // rather than leaking the internal key.
                if ident.name == NS_SHADOWING_COL {
                    if let Some(parent) = ident.pop() {
                        cols.push(parent);
                    }
                } else {
                    cols.push(ident);
                }
            }
        }
        cols
    }

    pub(super) fn resolve_ident_core(
        &mut self,
        ident: &Ident,
        default_namespace: Option<&String>,
    ) -> Result<Ident, Error> {
        // special case: wildcard
        if ident.name == "*" {
            // TODO: we may want to raise an error if someone has passed `download*` in
            // an attempt to query for all `download` columns and expects to be able
            // to select a `download_2020_01_01` column later in the query. But
            // sometimes we want to query for `*.parquet` files, and give them an
            // alias. So we don't raise an error here, but if there's a way of
            // differentiating the cases, we can implement that.
            // if ident.name != "*" {
            //     return Err("Unsupported feature: advanced wildcard column matching".to_string());
            // }

            // For bare `*` (no prefix), prepend the default namespace so it
            // resolves like `this.*` within the current context.
            let wildcard_ident = match (ident.path.is_empty(), default_namespace) {
                (true, Some(ns)) => ident.clone().prepend(vec![ns.clone()]),
                _ => ident.clone(),
            };
            return self.resolve_ident_wildcard(&wildcard_ident);
        }

        // base case: direct lookup
        let decls = self.root_mod.module.lookup(ident);
        match decls.len() {
            // no match: try match *
            0 => {}

            // single match, great!
            1 => return Ok(decls.into_iter().next().unwrap()),

            // ambiguous
            _ => return Err(ambiguous_error(decls, None)),
        }

        let ident = if let Some(default_namespace) = default_namespace {
            let ident = ident.clone().prepend(vec![default_namespace.clone()]);

            let decls = self.root_mod.module.lookup(&ident);
            match decls.len() {
                // no match: try match *
                0 => ident,

                // single match, great!
                1 => return Ok(decls.into_iter().next().unwrap()),

                // ambiguous
                _ => return Err(ambiguous_error(decls, None)),
            }
        } else {
            ident.clone()
        };

        // fallback case: try to match with NS_INFER and infer the declaration
        // from the original ident.
        match self.resolve_ident_fallback(&ident, NS_INFER) {
            // The declaration and all needed parent modules were created
            // -> just return the fq ident
            Ok(inferred_ident) => Ok(inferred_ident),

            // Was not able to infer.
            Err(None) => Err(Error::new_simple(
                format!("Unknown name `{}`", ident).to_string(),
            )),
            Err(Some(msg)) => Err(msg),
        }
    }

    /// Resolves a reference to a whole pipeline input as the column of the same
    /// name, for places that take a scalar: in `from status | sort {status}`,
    /// `status` can only be a column. Any other expression is returned as it is,
    /// as is the reference when no input has such a column, and the input itself
    /// is known not to.
    pub(super) fn column_of_input_ref(&mut self, expr: Expr) -> Result<Expr> {
        // `this.status._self`; a bare `this` has no name to look for
        let input = expr.id.and_then(|id| self.input_refs.get(&id));
        let Some([frame, name]) = input.map(|i| i.path.as_slice()) else {
            return Ok(expr);
        };
        let column = Ident::from_path(vec![frame.clone(), name.clone()]);

        // Look within the inputs, since looking up `this.status` itself finds
        // the input again.
        let module = &self.root_mod.module;
        let Some(DeclKind::Module(frame)) = module.names.get(frame).map(|d| &d.kind) else {
            return Ok(expr);
        };
        let known: HashSet<Ident> = (frame.redirects.iter())
            .flat_map(|input| frame.lookup(&(input.clone() + Ident::from_name(name))))
            .map(|ident| Ident::from_name(&column.path[0]) + ident)
            .collect();

        let resolved = match known.len() {
            0 if frame
                .get(&Ident::from_path(vec![name.as_str(), NS_INFER]))
                .is_some() =>
            {
                self.resolve_ident_fallback(&column, NS_INFER)
            }
            0 => Err(None),
            1 => Ok(known.into_iter().next().unwrap()),
            _ => Err(Some(ambiguous_error(known, None))),
        };
        match resolved {
            Ok(fq_ident) => self.fold_expr(Expr {
                alias: expr.alias,
                span: expr.span,
                ..Expr::new(fq_ident)
            }),
            Err(None) => Ok(expr),
            Err(Some(error)) => Err(error.with_span(expr.span)),
        }
    }

    /// Try lookup of the ident with name replaced. If unsuccessful, recursively retry parent ident.
    fn resolve_ident_fallback(
        &mut self,
        ident: &Ident,
        name_replacement: &'static str,
    ) -> Result<Ident, Option<Error>> {
        let infer_ident = ident.clone().with_name(name_replacement);

        // lookup of infer_ident
        let mut decls = self.root_mod.module.lookup(&infer_ident);

        if decls.is_empty() {
            if let Some(parent) = infer_ident.clone().pop() {
                // try to infer parent
                let _ = self.resolve_ident_fallback(&parent, NS_INFER_MODULE)?;

                // module was successfully inferred, retry the lookup
                decls = self.root_mod.module.lookup(&infer_ident)
            }
        }

        match decls.len() {
            1 => {
                // single match, great!
                let infer_ident = decls.into_iter().next().unwrap();
                self.infer_decl(infer_ident, ident)
                    .map_err(|x| Some(Error::new_simple(x)))
            }
            0 => Err(None),
            _ => Err(Some(ambiguous_error(decls, Some(&ident.name)))),
        }
    }

    /// Create a declaration of [original] from template provided by declaration of [infer_ident].
    fn infer_decl(&mut self, infer_ident: Ident, original: &Ident) -> Result<Ident, String> {
        let infer = self.root_mod.module.get(&infer_ident).unwrap();
        let mut infer_default = *infer.kind.as_infer().cloned().unwrap();

        if let DeclKind::Module(new_module) = &mut infer_default {
            // Modules are inferred only for database inference.
            // Because we want to infer database modules that nested arbitrarily deep,
            // we cannot store the template in DeclKind::Infer, but we override it here.
            *new_module = Module::new_database();
        }

        let module_ident = infer_ident.pop().unwrap();
        let module = self.root_mod.module.get_mut(&module_ident).unwrap();
        let module = module.kind.as_module_mut().unwrap();

        // insert default
        module
            .names
            .insert(original.name.clone(), Decl::from(infer_default));

        // infer table columns
        if let Some(decl) = module.names.get(NS_SELF).cloned() {
            if let DeclKind::InstanceOf(table_ident, _) = decl.kind {
                log::debug!("inferring {original} to be from table {table_ident}");
                self.infer_table_column(&table_ident, &original.name)?;
            }
        }

        Ok(module_ident + Ident::from_name(original.name.clone()))
    }

    fn resolve_ident_wildcard(&mut self, ident: &Ident) -> Result<Ident, Error> {
        let ident_self = ident.clone().pop().ok_or_else(|| {
            Error::new_simple("Column wildcard `*` must be qualified, e.g. `table_name.*`")
        })? + Ident::from_name(NS_SELF);

        let decls = self.root_mod.module.lookup(&ident_self);
        log::trace!("resolve_ident_wildcard decls: {decls:?}");

        match decls.len() {
            1 => {
                let module_fq_self = decls.into_iter().next().unwrap();

                // Materialize into a tuple literal, containing idents.
                let mut fields = self.construct_wildcard_include(&module_fq_self);
                log::trace!("resolve_ident_wildcard fields: {fields:?}");

                // The enclosing tuple inserts each of its aliases into the `this`
                // frame as it resolves them, so later fields can refer to earlier
                // ones. `this.*` must not pick those up: it means the columns
                // entering the transform, not the ones the tuple is in the middle
                // of defining. Including them duplicates a shadowed column, and
                // `{z = 5, this.*}` under `tuple_uniq take:late` would resolve `z`
                // to a field that `tuple_uniq` then discards.
                if module_fq_self.path == [NS_THIS] {
                    fields.retain(|field| match &field.kind {
                        ExprKind::Ident(ident) => !self
                            .in_flight_tuple_aliases
                            .iter()
                            .any(|tuple| tuple.contains(&ident.name)),
                        _ => true,
                    });
                }

                // `construct_wildcard_include` groups each input's columns into
                // a nested, aliased tuple. For a wildcard we want a flat list of
                // column references so that transforms consuming the expansion
                // (e.g. `sort`) receive scalar columns rather than tuples.
                // Without flattening, `this.*` over a relation with computed
                // columns yields nested tuples that fail to lower (#6044).
                let fields = flatten_wildcard_fields(fields);

                // This is just a workaround to return an Expr from this function.
                // We wrap the expr into DeclKind::Expr and save it into the root module.
                let cols_expr = Expr {
                    flatten: true,
                    ..Expr::new(ExprKind::Tuple(fields))
                };
                let cols_expr = DeclKind::Expr(Box::new(cols_expr));
                let save_as = format!("_wildcard_match_{module_fq_self}");
                self.root_mod
                    .module
                    .names
                    .insert(save_as.to_string(), cols_expr.into());

                // Then we can return ident to that decl.
                return Ok(Ident::from_name(save_as));
            }
            0 => {} // fallthrough
            _ => return Err(ambiguous_error(decls, Some(&ident.name))),
        };

        // Second pass - look for an Expr referenced by the ident; if
        // it has an inferred ty that is relation-shaped, return that.
        let ident = ident.clone().pop().unwrap();
        let decls = self.root_mod.module.lookup(&ident);
        log::trace!("resolve_ident_wildcard pass 2 decls: {decls:?}");

        match decls.len() {
            1 => {
                let relation_fq = decls.into_iter().next().unwrap();

                // Retrieve the expr type
                let decl = self.root_mod.module.get(&relation_fq).unwrap();
                let decl_kind = decl.kind.clone();

                let ty_tuple = (|| {
                    let DeclKind::Expr(expr) = &decl_kind else {
                        return None;
                    };
                    let Some(ty) = &expr.ty else { return None };
                    let TyKind::Array(Some(ty)) = &ty.kind else {
                        return None;
                    };
                    let TyKind::Tuple(tup) = &ty.kind else {
                        return None;
                    };
                    Some(tup)
                })();

                if let (DeclKind::Expr(expr), Some(ty_tuple)) = (&decl_kind, ty_tuple) {
                    log::trace!("ty_tuple is {ty_tuple:#?}");

                    let prefix = relation_fq.iter().collect_vec();
                    let fields = self.construct_wildcard_from_lineage(&prefix, expr);
                    log::trace!("resolve_ident_wildcard pass 2 fields: {fields:?}");

                    // This is just a workaround to return an Expr from this function.
                    // We wrap the expr into DeclKind::Expr and save it into the root module.
                    let cols_expr = Expr {
                        flatten: true,
                        ..Expr::new(ExprKind::Tuple(fields))
                    };
                    let cols_expr = DeclKind::Expr(Box::new(cols_expr));
                    let save_as = format!("_wildcard_match_{relation_fq}");
                    self.root_mod
                        .module
                        .names
                        .insert(save_as.to_string(), cols_expr.into());

                    // Then we can return ident to that decl.
                    return Ok(Ident::from_name(save_as));
                }
            }
            0 => {} // fallthrough
            _ => return Err(ambiguous_error(decls, Some(&ident.name))),
        }

        Err(Error::new_simple(format!("Unknown relation {ident}")))
    }
}

/// Recursively splice the per-input nested tuples produced by
/// [`Resolver::construct_wildcard_include`] into a flat list of column
/// references. Leaf columns carry their full path and inferred wildcards carry
/// a `target_id`, so the input association survives the flattening.
fn flatten_wildcard_fields(fields: Vec<Expr>) -> Vec<Expr> {
    let mut res = Vec::new();
    for field in fields {
        match field.kind {
            ExprKind::Tuple(inner) => res.extend(flatten_wildcard_fields(inner)),
            _ => res.push(field),
        }
    }
    res
}

fn ambiguous_error(idents: HashSet<Ident>, replace_name: Option<&String>) -> Error {
    let all_this = idents.iter().all(|d| d.starts_with_part(NS_THIS));

    let mut chunks = Vec::new();
    for mut ident in idents {
        if all_this {
            let (_, rem) = ident.pop_front();
            if let Some(rem) = rem {
                ident = rem;
            } else {
                continue;
            }
        }

        if let Some(name) = replace_name {
            ident.name.clone_from(name);
        }
        chunks.push(ident.to_string());
    }
    chunks.sort();
    let hint = format!("could be any of: {}", chunks.join(", "));
    Error::new_simple("Ambiguous name").push_hint(hint)
}

#[cfg(test)]
mod tests {
    use insta::assert_snapshot;

    #[test]
    fn test_self_import_is_an_error() {
        let query = r#"
        module a {
          import x = a.x
        }
        from t | select {a.x}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :5:26 ]
           │
         5 │         from t | select {a.x}
           │                          ─┬─
           │                           ╰─── circular import: `a.x` refers back to itself
        ───╯
        ");
    }

    #[test]
    fn test_mutual_import_is_an_error() {
        let query = r#"
        module a {
          import x = b.x
        }
        module b {
          import x = a.x
        }
        from t | select {a.x}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :8:26 ]
           │
         8 │         from t | select {a.x}
           │                          ─┬─
           │                           ╰─── circular import: `a.x` refers back to itself
        ───╯
        ");
    }

    #[test]
    fn test_chained_imports_resolve() {
        let query = r#"
        module a {
          import x = b.x
        }
        module b {
          import x = c.y
        }
        module c {
          let y = 1
        }
        from t | select {a.x}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          1
        FROM
          t
        ");
    }

    // A name that is both an input and a column is the column wherever only a
    // scalar fits (#6065).
    #[test]
    fn test_column_named_like_its_relation() {
        assert_snapshot!(crate::tests::compile(
            "from status | sort {this.status, -status}"
        ).unwrap(), @"
        SELECT
          *
        FROM
          status
        ORDER BY
          status,
          status DESC
        ");

        assert_snapshot!(crate::tests::compile(
            "from status | filter status > 3 | derive {
              next = status + 1,
              kind = case [this.status == 4 => 'four', true => status],
              label = f'status {status}',
            }"
        ).unwrap(), @"
        SELECT
          *,
          status + 1 AS next,
          CASE
            WHEN status = 4 THEN 'four'
            ELSE status
          END AS kind,
          CONCAT('status ', status) AS label
        FROM
          status
        WHERE
          status > 3
        ");

        assert_snapshot!(crate::tests::compile(
            "from status | group {id} (aggregate {total = sum status})"
        ).unwrap(), @"
        SELECT
          id,
          COALESCE(SUM(status), 0) AS total
        FROM
          status
        GROUP BY
          id
        ");

        // each side of a join condition looks in its own inputs
        assert_snapshot!(crate::tests::compile(
            "from orders | join status (==status) | select {orders.id}"
        ).unwrap(), @"
        SELECT
          orders.id
        FROM
          orders
          INNER JOIN status ON orders.status = status.status
        ");
    }

    #[test]
    fn test_column_named_like_its_relation_known_columns() {
        // the column can belong to an input other than the one it is named after
        assert_snapshot!(crate::tests::compile(
            "
            from orders
            select {id, status}
            join status = (from s | select {id, label}) (==id)
            sort {status}
            select {orders.id, status.label}
            "
        ).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            id,
            label
          FROM
            s
        ),
        table_1 AS (
          SELECT
            orders.id,
            table_0.label,
            orders.status
          FROM
            orders
            INNER JOIN table_0 ON orders.id = table_0.id
        )
        SELECT
          id,
          label
        FROM
          table_1
        ORDER BY
          status
        ");

        // ... and any of several inputs might have it
        assert_snapshot!(crate::tests::compile(
            "from orders | join status (==id) | sort {status}"
        ).unwrap_err(), @"
        Error:
           ╭─[ :1:42 ]
           │
         1 │ from orders | join status (==id) | sort {status}
           │                                          ───┬──
           │                                             ╰──── Ambiguous name
           │
           │ Help: could be any of: orders.status, status.status
        ───╯
        ");

        // `status` has no such column, so it isn't one that `orders` might have
        assert_snapshot!(crate::tests::compile(
            "from orders | join status = (from s | select {id, label}) (==id) | sort {status}"
        ).unwrap_err(), @"
        Error:
           ╭─[ :1:74 ]
           │
         1 │ from orders | join status = (from s | select {id, label}) (==id) | sort {status}
           │                                                                          ───┬──
           │                                                                             ╰──── table instance cannot be referenced directly
           │
           │ Help: column name might be missing?
        ───╯
        ");

        // no input has such a column
        assert_snapshot!(crate::tests::compile(
            "from status | select {id} | sort {status}"
        ).unwrap_err(), @"
        Error:
           ╭─[ :1:35 ]
           │
         1 │ from status | select {id} | sort {status}
           │                                   ───┬──
           │                                      ╰──── table instance cannot be referenced directly
           │
           │ Help: column name might be missing?
        ───╯
        ");
    }

    // Where a relation fits, the name is still the relation.
    #[test]
    fn test_relation_named_like_its_column() {
        assert_snapshot!(crate::tests::compile(
            "from status | join b (==id) | select {status}"
        ).unwrap(), @"
        SELECT
          status.*
        FROM
          status
          INNER JOIN b ON status.id = b.id
        ");

        // without braces, `sort` takes all columns of the relation
        assert_snapshot!(crate::tests::compile(
            "from status | select {status.id, status.status} | sort status"
        ).unwrap(), @"
        SELECT
          id,
          status
        FROM
          status
        ORDER BY
          id,
          status
        ");
        assert_snapshot!(crate::tests::compile(
            "from status | select {status.id, status.status} | sort (tuple_map (c -> -c) status)"
        ).unwrap(), @"
        SELECT
          id,
          status
        FROM
          status
        ORDER BY
          id DESC,
          status DESC
        ");
    }
}
