//! Feature map for SQL dialects.
//!
//! The general principle with is to strive to target only the generic (i.e. default) dialect.
//!
//! This means that we prioritize common dialects and old dialect versions, because such
//! implementations would also be supported by newer versions.
//!
//! Dialect-specifics should be added only if:
//! - the generic dialect is not supported (i.e. LIMIT is not supported in MS SQL),
//! - dialect-specific impl is more performant than generic impl.
//!
//! As a consequence, generated SQL may be verbose, since it will avoid newer or less adopted SQL
//! constructs. The upside is much less complex translator.
use core::fmt::Debug;
use std::any::{Any, TypeId};

use chrono::format::{Fixed, Item, Numeric, Pad, StrftimeItems};
use serde::{Deserialize, Serialize};
use sqlparser::ast::DateTimeField;
use strum::VariantNames;

use crate::{Error, Result};

/// Convert a chrono format `Item` back to its strftime string representation,
/// or `None` where there is no spelling to give back.
///
/// The result is shown to users in error messages, so an item we can't name
/// has to be `None` rather than its `Debug` form — chrono's variant names
/// (`Ordinal`, `TimezoneOffsetColon`) aren't anything a PRQL author typed.
fn chrono_item_to_strftime(item: &Item) -> Option<String> {
    let pad_char = |pad: &Pad| match pad {
        Pad::None => "-",
        Pad::Zero => "",
        Pad::Space => "_",
    };
    let numeric_char = |num: &Numeric| match num {
        Numeric::Year => Some("Y"),
        Numeric::YearMod100 => Some("y"),
        Numeric::Month => Some("m"),
        Numeric::Day => Some("d"),
        Numeric::Hour => Some("H"),
        Numeric::Hour12 => Some("I"),
        Numeric::Minute => Some("M"),
        Numeric::Second => Some("S"),
        Numeric::Nanosecond => Some("f"),
        _ => None,
    };
    Some(match item {
        Item::Numeric(num, pad) => format!("%{}{}", pad_char(pad), numeric_char(num)?),
        Item::Fixed(Fixed::ShortMonthName) => "%b".to_string(),
        Item::Fixed(Fixed::LongMonthName) => "%B".to_string(),
        Item::Fixed(Fixed::ShortWeekdayName) => "%a".to_string(),
        Item::Fixed(Fixed::LongWeekdayName) => "%A".to_string(),
        Item::Fixed(Fixed::UpperAmPm) => "%p".to_string(),
        Item::Fixed(Fixed::LowerAmPm) => "%P".to_string(),
        Item::Fixed(Fixed::RFC3339) => "%+".to_string(),
        _ => return None,
    })
}

/// The error a dialect raises for a `date.to_text` specifier it can't express.
///
/// Naming the specifier matters because the error's span covers the whole
/// format string, so `"%d %P"` otherwise gives no clue which of the two the
/// dialect rejected.
///
/// The name is chrono's canonical spelling of the parsed item, not the text
/// that was typed — chrono discards the source offsets, so `%e` (its own
/// documented alias for `%_d`) is reported as `%_d`. Both name the same
/// specifier, and the alternative is the generic message that names none.
fn unsupported_format_specifier(item: &Item, dialect: &str) -> Error {
    // chrono parses a `%` escape it doesn't recognize into `Item::Error`, so
    // the format string is malformed rather than beyond this dialect's reach.
    if matches!(item, Item::Error) {
        return Error::new_simple("date format string contains an unrecognized specifier");
    }
    match chrono_item_to_strftime(item) {
        Some(specifier) => Error::new_simple(format!(
            "format specifier `{specifier}` is not supported for {dialect}"
        )),
        None => Error::new_simple("PRQL doesn't support this format specifier"),
    }
}

/// SQL dialect.
///
/// This only changes the output for a relatively small subset of features.
///
/// If something does not work in a specific dialect, please raise in a
/// GitHub issue.
// Make sure to update Python bindings, JS bindings & docs in the book.
#[derive(
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    Serialize,
    Default,
    Deserialize,
    strum::Display,
    strum::EnumIter,
    strum::EnumMessage,
    strum::EnumString,
    strum::VariantNames,
)]
#[strum(serialize_all = "lowercase")]
pub enum Dialect {
    Ansi,
    BigQuery,
    ClickHouse,
    DuckDb,
    #[default]
    Generic,
    MsSql,
    MySql,
    Oracle,
    Postgres,
    Redshift,
    SQLite,
    Snowflake,
}

// Is this the best approach for the Enum / Struct — basically that we have one
// Enum that gets its respective Struct, and then the Struct can also get its
// respective Enum?

impl Dialect {
    pub(super) fn handler(&self) -> Box<dyn DialectHandler> {
        match self {
            Dialect::MsSql => Box::new(MsSqlDialect),
            Dialect::MySql => Box::new(MySqlDialect),
            Dialect::BigQuery => Box::new(BigQueryDialect),
            Dialect::SQLite => Box::new(SQLiteDialect),
            Dialect::ClickHouse => Box::new(ClickHouseDialect),
            Dialect::Snowflake => Box::new(SnowflakeDialect),
            Dialect::DuckDb => Box::new(DuckDbDialect),
            Dialect::Postgres => Box::new(PostgresDialect),
            Dialect::Redshift => Box::new(RedshiftDialect),
            Dialect::Oracle => Box::new(OracleDialect),
            Dialect::Ansi | Dialect::Generic => Box::new(GenericDialect),
        }
    }

    pub fn support_level(&self) -> SupportLevel {
        match self {
            Dialect::DuckDb
            | Dialect::SQLite
            | Dialect::Postgres
            | Dialect::Redshift
            | Dialect::MySql
            | Dialect::Generic
            | Dialect::ClickHouse => SupportLevel::Supported,
            Dialect::MsSql
            | Dialect::Ansi
            | Dialect::BigQuery
            | Dialect::Snowflake
            | Dialect::Oracle => SupportLevel::Unsupported,
        }
    }

    #[deprecated(note = "Use `Dialect::VARIANTS` instead")]
    pub fn names() -> &'static [&'static str] {
        Dialect::VARIANTS
    }
}

pub enum SupportLevel {
    Supported,
    Unsupported,
    Nascent,
}

#[derive(Debug)]
pub struct GenericDialect;
#[derive(Debug)]
pub struct SQLiteDialect;
#[derive(Debug)]
pub struct MySqlDialect;
#[derive(Debug)]
pub struct MsSqlDialect;
#[derive(Debug)]
pub struct BigQueryDialect;
#[derive(Debug)]
pub struct ClickHouseDialect;
#[derive(Debug)]
pub struct SnowflakeDialect;
#[derive(Debug)]
pub struct DuckDbDialect;
#[derive(Debug)]
pub struct PostgresDialect;
#[derive(Debug)]
pub struct RedshiftDialect;
#[derive(Debug)]
pub struct OracleDialect;

pub(super) enum ColumnExclude {
    Exclude,
    Except,
}

pub enum IdentQuotingStyle {
    AlwaysQuoted,
    ConditionallyQuoted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalQuotingStyle {
    // INTERVAL 1 day
    NoQuotes,
    // INTERVAL '1' day
    ValueQuoted,
    // INTERVAL '1 day'
    ValueAndUnitQuoted,
}

pub(super) trait DialectHandler: Any + Debug {
    fn use_fetch(&self) -> bool {
        false
    }

    /// Whether an `OFFSET ... ROWS` clause, with or without a `FETCH`, requires
    /// an accompanying `ORDER BY`. Standard `OFFSET`/`FETCH` doesn't, and the
    /// synthesised `ORDER BY (SELECT NULL)` is invalid on dialects that require
    /// a `FROM` in a scalar subquery (Oracle's `DUAL`, Db2's
    /// `SYSIBM.SYSDUMMY1`), so MSSQL overrides this.
    fn fetch_requires_order_by(&self) -> bool {
        false
    }

    /// The `LIMIT` to emit alongside an `OFFSET` that has no upper bound, for
    /// dialects whose grammar allows `OFFSET` only after a `LIMIT`. `None`
    /// where a bare `OFFSET` is valid.
    fn unbounded_limit(&self) -> Option<i64> {
        None
    }

    fn ident_quote(&self) -> char {
        '"'
    }

    fn ident_quoting_style(&self) -> IdentQuotingStyle {
        IdentQuotingStyle::ConditionallyQuoted
    }

    /// Whether a table alias may be introduced with an explicit `AS` keyword.
    /// Oracle's `table_reference` grammar is `table_reference [ t_alias ]`, with
    /// no `AS`, so `FROM t AS a` is a syntax error there. Column aliases are
    /// unaffected — this only covers aliases on tables, derived tables and
    /// joined relations.
    fn table_alias_uses_as(&self) -> bool {
        true
    }

    fn column_exclude(&self) -> Option<ColumnExclude> {
        None
    }

    /// Whether a bare name refers to an alias of the SELECT before a column, even
    /// in the SELECT itself and in WHERE.
    fn aliases_shadow_columns(&self) -> bool {
        false
    }

    /// Whether a `*` next to other select items must be qualified, `t.*, x`
    /// rather than `*, x`.
    fn qualify_wildcard_beside_columns(&self) -> bool {
        false
    }

    /// Whether a recursive CTE is introduced by `WITH RECURSIVE`. Dialects
    /// without the keyword (Oracle, MSSQL) instead require the recursive CTE to list
    /// its column names, `WITH t (a, b) AS (...)`.
    fn with_recursive_keyword(&self) -> bool {
        true
    }

    /// The table a `SELECT` reads from when it has no source of its own, on
    /// dialects whose grammar requires a `FROM` clause.
    fn dummy_table(&self) -> Option<&'static str> {
        None
    }

    /// Support for DISTINCT in set ops (UNION DISTINCT, INTERSECT DISTINCT)
    /// When not supported we fallback to implicit DISTINCT.
    fn set_ops_distinct(&self) -> bool {
        true
    }

    /// Support or EXCEPT ALL.
    /// When not supported, fallback to anti join.
    fn except_all(&self) -> bool {
        true
    }

    fn intersect_all(&self) -> bool {
        self.except_all()
    }

    /// The set operator for `EXCEPT`; Oracle spells it `MINUS`.
    fn except_operator(&self) -> sqlparser::ast::SetOperator {
        sqlparser::ast::SetOperator::Except
    }

    /// Support for CONCAT function.
    /// When not supported we fallback to use `||` as concat operator.
    fn has_concat_function(&self) -> bool {
        true
    }

    /// Binding strength of the `||` string-concatenation operator, used to
    /// decide whether operands of a `||` chain need parentheses. Only relevant
    /// for dialects where [`Self::has_concat_function`] is `false`.
    ///
    /// The default matches `BinaryOperator::StringConcat`'s generic strength of
    /// `9`, which is where PostgreSQL — and so Redshift — ranks `||`: below
    /// binary `+`/`-`.
    fn string_concat_binding_strength(&self) -> i32 {
        9
    }

    /// Whether or not intervals such as `INTERVAL 1 HOUR` require quotes like
    /// `INTERVAL '1 HOUR'` or `INTERVAL '1' HOUR`
    fn interval_quoting_style(&self, _dtf: &DateTimeField) -> IntervalQuotingStyle {
        IntervalQuotingStyle::NoQuotes
    }

    /// Support for GROUP BY *
    fn stars_in_group(&self) -> bool {
        true
    }

    fn supports_distinct_on(&self) -> bool {
        false
    }

    /// Get the date format for the given dialect
    /// PRQL uses the same format as `chrono` crate
    /// (see https://docs.rs/chrono/latest/chrono/format/strftime/index.html)
    fn translate_prql_date_format(&self, prql_date_format: &str) -> Result<String> {
        Ok(StrftimeItems::new(prql_date_format)
            .map(|item| self.translate_chrono_item(item))
            .collect::<Result<Vec<_>>>()?
            .join(""))
    }

    fn translate_chrono_item(&self, _item: Item) -> Result<String> {
        Err(Error::new_simple(
            "Date formatting is not yet supported for this dialect",
        ))
    }

    fn supports_zero_columns(&self) -> bool {
        false
    }

    fn translate_sql_array(
        &self,
        elements: Vec<sqlparser::ast::Expr>,
    ) -> crate::Result<sqlparser::ast::Expr> {
        use sqlparser::ast::Expr;

        // Default SQL syntax: [elem1, elem2, ...]
        Ok(Expr::Array(sqlparser::ast::Array {
            elem: elements,
            named: false,
        }))
    }

    /// Whether source and subqueries should be put between simple parentheses
    /// for `UNION` and similar verbs.
    fn prefers_subquery_parentheses_shorthand(&self) -> bool {
        false
    }

    /// Whether window functions require an ORDER BY clause.
    /// Snowflake requires ORDER BY for ranking functions like ROW_NUMBER().
    fn requires_order_by_in_window_function(&self) -> bool {
        false
    }
}

impl dyn DialectHandler {
    #[inline]
    pub fn is<T: DialectHandler + 'static>(&self) -> bool {
        TypeId::of::<T>() == self.type_id()
    }
}

impl DialectHandler for GenericDialect {
    fn translate_chrono_item(&self, _item: Item) -> Result<String> {
        Err(Error::new_simple("Date formatting requires a dialect"))
    }
}

impl DialectHandler for PostgresDialect {
    fn interval_quoting_style(&self, _dtf: &DateTimeField) -> IntervalQuotingStyle {
        IntervalQuotingStyle::ValueAndUnitQuoted
    }

    fn supports_distinct_on(&self) -> bool {
        true
    }

    // https://www.postgresql.org/docs/current/functions-formatting.html
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "YYYY".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "YY".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "FMMM".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "MM".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "FMDD".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "DD".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "FMHH24".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "HH24".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "HH12".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "MI".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "SS".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "US".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "Mon".to_string(),
            // By default long names are blank-padded to 9 chars so we need to use FM prefix
            Item::Fixed(Fixed::LongMonthName) => "FMMonth".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "Dy".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "FMDay".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "AM".to_string(),
            Item::Fixed(Fixed::RFC3339) => "YYYY-MM-DD\"T\"HH24:MI:SS.USZ".to_string(),
            Item::Literal(literal) => {
                if literal.chars().any(|c| c.is_ascii_alphanumeric()) {
                    // If the literal contains alphanumeric characters, we need to quote it
                    // to avoid it being interpreted as a pattern understood by Postgres.
                    // We hence need to put it in double quotes to force it to be interpreted as literal text.
                    // chrono can keep a `"` or `\` inside such a literal (e.g. `x"y`).
                    // Inside the quoted section a backslash escapes the next character,
                    // so escape backslashes first, then the `"` that would close it early.
                    format!("\"{}\"", literal.replace('\\', "\\\\").replace('"', "\\\""))
                } else {
                    literal.replace('\'', "''").replace('"', "\\\"")
                }
            }
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "Postgres")),
        })
    }

    fn supports_zero_columns(&self) -> bool {
        true
    }

    fn prefers_subquery_parentheses_shorthand(&self) -> bool {
        true
    }
}

impl DialectHandler for RedshiftDialect {
    fn interval_quoting_style(&self, dtf: &DateTimeField) -> IntervalQuotingStyle {
        if matches!(dtf, DateTimeField::Week(_) | DateTimeField::Weeks) {
            IntervalQuotingStyle::ValueAndUnitQuoted
        } else {
            IntervalQuotingStyle::ValueQuoted
        }
    }

    // https://docs.aws.amazon.com/redshift/latest/dg/r_FORMAT_strings.html
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "YYYY".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "YY".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "FMMM".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "MM".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "FMDD".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "DD".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "FMHH24".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "HH24".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "HH12".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "MI".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "SS".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "US".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "Mon".to_string(),
            // By default long names are blank-padded to 9 chars so we need to use FM prefix
            Item::Fixed(Fixed::LongMonthName) => "FMMonth".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "Dy".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "FMDay".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "AM".to_string(),
            Item::Fixed(Fixed::RFC3339) => "YYYY-MM-DD\"T\"HH24:MI:SS.USZ".to_string(),
            Item::Literal(literal) => {
                if literal.chars().any(|c| c.is_ascii_alphanumeric()) {
                    // If the literal contains alphanumeric characters, we need to quote it
                    // to avoid it being interpreted as a pattern understood by Redshift.
                    // We hence need to put it in double quotes to force it to be interpreted as literal text.
                    // chrono can keep a `"` or `\` inside such a literal (e.g. `x"y`).
                    // Inside the quoted section a backslash escapes the next character,
                    // so escape backslashes first, then the `"` that would close it early.
                    format!("\"{}\"", literal.replace('\\', "\\\\").replace('"', "\\\""))
                } else {
                    literal.replace('\'', "''").replace('"', "\\\"")
                }
            }
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "Redshift")),
        })
    }

    fn supports_zero_columns(&self) -> bool {
        true
    }

    fn prefers_subquery_parentheses_shorthand(&self) -> bool {
        true
    }

    // Redshift only supports CONCAT with two elements, the docs recommend to use the || operator
    // for more than two elements: https://docs.aws.amazon.com/redshift/latest/dg/r_CONCAT.html
    fn has_concat_function(&self) -> bool {
        false
    }
}

impl DialectHandler for SQLiteDialect {
    fn set_ops_distinct(&self) -> bool {
        false
    }

    fn except_all(&self) -> bool {
        false
    }

    fn has_concat_function(&self) -> bool {
        false
    }

    /// SQLite ranks `||` above `* / %`, which is above `+ -`:
    /// <https://www.sqlite.org/lang_expr.html#operators_and_parse_affecting_attributes>
    /// So it sits above `Modulo | Multiply | Divide => 11` and below the unary
    /// operators at `13`.
    fn string_concat_binding_strength(&self) -> i32 {
        12
    }

    fn stars_in_group(&self) -> bool {
        false
    }

    /// SQLite's grammar allows `OFFSET` only after a `LIMIT`:
    /// <https://www.sqlite.org/lang_select.html#the_limit_clause>
    fn unbounded_limit(&self) -> Option<i64> {
        Some(i64::MAX)
    }
}

impl DialectHandler for MsSqlDialect {
    fn use_fetch(&self) -> bool {
        true
    }

    // T-SQL has no `RECURSIVE` keyword; a CTE that references itself is
    // recursive. https://learn.microsoft.com/en-us/sql/t-sql/queries/with-common-table-expression-transact-sql
    fn with_recursive_keyword(&self) -> bool {
        false
    }

    // MSSQL's row-limiting clause is a suffix of `ORDER BY`, so a `FETCH`
    // without a sort is a syntax error: https://stackoverflow.com/a/44919325
    fn fetch_requires_order_by(&self) -> bool {
        true
    }

    // https://learn.microsoft.com/en-us/sql/t-sql/language-elements/set-operators-except-and-intersect-transact-sql?view=sql-server-ver16
    fn except_all(&self) -> bool {
        false
    }

    fn set_ops_distinct(&self) -> bool {
        false
    }

    // https://learn.microsoft.com/en-us/dotnet/standard/base-types/custom-date-and-time-format-strings
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "yyyy".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "yy".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "M".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "MM".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "d".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "dd".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "H".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "HH".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "hh".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "mm".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "ss".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "ffffff".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "MMM".to_string(),
            Item::Fixed(Fixed::LongMonthName) => "MMMM".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "ddd".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "dddd".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "tt".to_string(),
            Item::Fixed(Fixed::RFC3339) => "yyyy-MM-dd'T'HH:mm:ss.ffffff'Z'".to_string(),
            Item::Literal(literal) => {
                if literal.chars().any(|c| c.is_ascii_alphanumeric()) {
                    // If the literal contains alphanumeric characters, we need to quote it
                    // to avoid it being interpreted as a pattern understood by MSSQL.
                    // We hence need to put it in double quotes to force it to be interpreted as literal text.
                    // chrono can keep a `"` or `\` inside such a literal (e.g. `x"y`).
                    // Inside the quoted section a backslash escapes the next character,
                    // so escape backslashes first, then the `"` that would close it early.
                    format!("\"{}\"", literal.replace('\\', "\\\\").replace('"', "\\\""))
                } else {
                    // MSSQL uses single quotes around.
                    // A backslash escapes the next character here too, so escape it first.
                    literal
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('\'', "\"\'\"")
                        .replace('%', "\\%")
                }
            }
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "MSSQL")),
        })
    }
}

impl DialectHandler for MySqlDialect {
    fn ident_quote(&self) -> char {
        '`'
    }

    fn set_ops_distinct(&self) -> bool {
        // https://dev.mysql.com/doc/refman/8.0/en/set-operations.html
        true
    }

    // https://dev.mysql.com/doc/refman/8.0/en/date-and-time-functions.html#function_date-format
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "%Y".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "%y".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "%c".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "%m".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "%e".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "%d".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "%k".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "%H".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "%I".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "%i".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "%S".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "%f".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "%b".to_string(),
            Item::Fixed(Fixed::LongMonthName) => "%M".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "%a".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "%W".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "%p".to_string(),
            Item::Fixed(Fixed::RFC3339) => "%Y-%m-%dT%H:%i:%S.%fZ".to_string(),
            Item::Literal(literal) => literal.replace('\'', "''").replace('%', "%%"),
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "MySQL")),
        })
    }

    /// MySQL accepts `OFFSET` only after a `LIMIT`, and its manual suggests a
    /// large number as the limit: <https://dev.mysql.com/doc/refman/8.4/en/select.html>
    fn unbounded_limit(&self) -> Option<i64> {
        Some(i64::MAX)
    }
}

impl DialectHandler for ClickHouseDialect {
    fn aliases_shadow_columns(&self) -> bool {
        // https://clickhouse.com/docs/en/operations/settings/settings#prefer_column_name_to_alias
        true
    }

    fn ident_quote(&self) -> char {
        '`'
    }

    fn supports_distinct_on(&self) -> bool {
        true
    }

    // https://clickhouse.com/docs/en/sql-reference/functions/date-time-functions#formatDateTimeInJodaSyntax
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "yyyy".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "yy".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "M".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "MM".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "d".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "dd".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "H".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "HH".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "hh".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "mm".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "ss".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "SSSSSS".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "MMM".to_string(),
            Item::Fixed(Fixed::LongMonthName) => "MMMM".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "EEE".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "EEEE".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "aa".to_string(),
            Item::Fixed(Fixed::RFC3339) => "yyyy-MM-dd'T'HH:mm:ss.SSSSSS'Z'".to_string(),
            Item::Literal(literal) => {
                // literals are split at every non alphanumeric character
                if literal.chars().any(|c| c.is_ascii_alphanumeric()) {
                    // Wrap alphanumeric literals in single quotes so Joda treats
                    // them as literal text rather than pattern letters. An
                    // apostrophe inside would end the quoted section, so it
                    // needs Joda's `''` escape; like the punctuation branch
                    // below, write it as `\'\'`, which sqlparser emits as-is
                    // (it would collapse a bare `''` into one quote).
                    // A trailing apostrophe is escaped after the closing quote
                    // instead: sqlparser treats a quote that follows `\'` as
                    // already escaped, so `\'\''` would leave the closing quote
                    // undoubled and end the SQL string early. Joda still reads
                    // `'foo'''` as `foo'`.
                    let body = literal.trim_end_matches('\'');
                    let trailing = "\\'\\'".repeat(literal.len() - body.len());
                    format!("'{}'{trailing}", body.replace('\'', "\\'\\'"))
                } else {
                    // Punctuation is literal in a Joda pattern, but an apostrophe
                    // would otherwise open a quoted section. Escape it as a pair
                    // so it reaches the pattern as `''` (Joda's literal apostrophe).
                    literal.replace('\'', "\\'\\'")
                }
            }
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "ClickHouse")),
        })
    }
}

impl DialectHandler for BigQueryDialect {
    fn ident_quote(&self) -> char {
        '`'
    }
    fn column_exclude(&self) -> Option<ColumnExclude> {
        // https://cloud.google.com/bigquery/docs/reference/standard-sql/query-syntax#select_except
        Some(ColumnExclude::Except)
    }

    fn set_ops_distinct(&self) -> bool {
        // https://cloud.google.com/bigquery/docs/reference/standard-sql/query-syntax#set_operators
        true
    }

    fn prefers_subquery_parentheses_shorthand(&self) -> bool {
        true
    }

    // https://cloud.google.com/bigquery/docs/reference/standard-sql/format-elements#format_elements_date_time
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "%Y".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "%y".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "%m".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "%d".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "%H".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "%I".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "%M".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "%S".to_string(),
            Item::Fixed(Fixed::ShortMonthName) => "%b".to_string(),
            Item::Fixed(Fixed::LongMonthName) => "%B".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "%a".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "%A".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "%p".to_string(),
            Item::Fixed(Fixed::RFC3339) => "%Y-%m-%dT%H:%M:%S%Ez".to_string(),
            Item::Literal(literal) => literal.replace('\'', "''").replace('%', "%%"),
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "BigQuery")),
        })
    }

    /// `LIMIT count [ OFFSET skip_rows ]`, with a non-negative `count`:
    /// <https://cloud.google.com/bigquery/docs/reference/standard-sql/query-syntax#limit_and_offset_clause>
    fn unbounded_limit(&self) -> Option<i64> {
        Some(i64::MAX)
    }
}

impl DialectHandler for SnowflakeDialect {
    fn ident_quoting_style(&self) -> IdentQuotingStyle {
        // Due to snowflake's identifier casing rules, identifiers are always quoted
        // https://docs.snowflake.com/en/sql-reference/identifiers-syntax#label-identifier-casing
        IdentQuotingStyle::AlwaysQuoted
    }

    fn column_exclude(&self) -> Option<ColumnExclude> {
        // https://docs.snowflake.com/en/sql-reference/sql/select.html
        Some(ColumnExclude::Exclude)
    }

    fn set_ops_distinct(&self) -> bool {
        // https://docs.snowflake.com/en/sql-reference/operators-query.html
        false
    }

    fn interval_quoting_style(&self, _dtf: &DateTimeField) -> IntervalQuotingStyle {
        // Snowflake requires quotes around value and unit together
        // https://docs.snowflake.com/en/sql-reference/data-types-datetime#interval-constants
        IntervalQuotingStyle::ValueAndUnitQuoted
    }

    fn requires_order_by_in_window_function(&self) -> bool {
        // https://docs.snowflake.com/en/sql-reference/functions/row_number
        // ROW_NUMBER() requires ORDER BY in window specification
        true
    }

    /// `LIMIT <count> [ OFFSET <start> ]`:
    /// <https://docs.snowflake.com/en/sql-reference/constructs/limit>
    fn unbounded_limit(&self) -> Option<i64> {
        Some(i64::MAX)
    }
}

impl DialectHandler for DuckDbDialect {
    fn column_exclude(&self) -> Option<ColumnExclude> {
        // https://duckdb.org/2022/05/04/friendlier-sql.html#select--exclude
        Some(ColumnExclude::Exclude)
    }

    fn except_all(&self) -> bool {
        // https://duckdb.org/docs/sql/query_syntax/setops.html
        false
    }

    fn supports_distinct_on(&self) -> bool {
        true
    }

    // https://duckdb.org/docs/sql/functions/dateformat
    fn translate_chrono_item(&self, item: Item) -> Result<String> {
        Ok(match item {
            Item::Numeric(Numeric::Year, Pad::Zero) => "%Y".to_string(),
            Item::Numeric(Numeric::YearMod100, Pad::Zero) => "%y".to_string(),
            Item::Numeric(Numeric::Month, Pad::None) => "%-m".to_string(),
            Item::Numeric(Numeric::Month, Pad::Zero) => "%m".to_string(),
            Item::Numeric(Numeric::Day, Pad::None) => "%-d".to_string(),
            Item::Numeric(Numeric::Day, Pad::Zero) => "%d".to_string(),
            Item::Numeric(Numeric::Hour, Pad::None) => "%-H".to_string(),
            Item::Numeric(Numeric::Hour, Pad::Zero) => "%H".to_string(),
            Item::Numeric(Numeric::Hour12, Pad::Zero) => "%I".to_string(),
            Item::Numeric(Numeric::Minute, Pad::Zero) => "%M".to_string(),
            Item::Numeric(Numeric::Second, Pad::Zero) => "%S".to_string(),
            Item::Numeric(Numeric::Nanosecond, Pad::Zero) => "%f".to_string(), // Microseconds
            Item::Fixed(Fixed::ShortMonthName) => "%b".to_string(),
            Item::Fixed(Fixed::LongMonthName) => "%B".to_string(),
            Item::Fixed(Fixed::ShortWeekdayName) => "%a".to_string(),
            Item::Fixed(Fixed::LongWeekdayName) => "%A".to_string(),
            Item::Fixed(Fixed::UpperAmPm) => "%p".to_string(),
            Item::Fixed(Fixed::RFC3339) => "%Y-%m-%dT%H:%M:%S.%fZ".to_string(),
            Item::Literal(literal) => literal.replace('\'', "''").replace('%', "%%"),
            Item::Space(spaces) => spaces.to_string(),
            item => return Err(unsupported_format_specifier(&item, "DuckDB")),
        })
    }
}

impl DialectHandler for OracleDialect {
    // Oracle has no `LIMIT`; row limiting is `OFFSET n ROWS FETCH FIRST n ROWS ONLY`
    // https://docs.oracle.com/en/database/oracle/oracle-database/26/sqlrf/SELECT.html
    fn use_fetch(&self) -> bool {
        true
    }

    fn ident_quoting_style(&self) -> IdentQuotingStyle {
        // Due to oraclesql identifier casing rules, identifiers are always quoted
        // https://docs.oracle.com/en/database/oracle/oracle-database/26/sqlrf/Database-Object-Names-and-Qualifiers.html
        IdentQuotingStyle::AlwaysQuoted
    }

    // Oracle has no `AS` keyword for table aliases
    // https://docs.oracle.com/en/database/oracle/oracle-database/26/sqlrf/SELECT.html
    fn table_alias_uses_as(&self) -> bool {
        false
    }

    // A bare `*` must be the whole select list (ORA-00923 otherwise).
    // https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/SELECT.html
    fn qualify_wildcard_beside_columns(&self) -> bool {
        true
    }

    // `CONCAT` takes exactly two arguments before 23ai, so f-strings use `||`.
    // https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/CONCAT.html
    fn has_concat_function(&self) -> bool {
        false
    }

    /// Oracle ranks `||` with binary `+` and `-`, evaluated left to right:
    /// <https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/About-SQL-Operators.html>
    /// That is `BinaryOperator::Plus`'s strength of `10`.
    fn string_concat_binding_strength(&self) -> i32 {
        10
    }

    // Recursive subquery factoring has no `RECURSIVE` keyword, and requires a
    // column alias list on the recursive query.
    // https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/SELECT.html#GUID-CFA006CA-6FF1-4972-821E-6996142A51C6__I2077142
    fn with_recursive_keyword(&self) -> bool {
        false
    }

    // A `SELECT` needs a `FROM` before 23ai; `DUAL` is the one-row table for it.
    // https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/Selecting-from-the-DUAL-Table.html
    fn dummy_table(&self) -> Option<&'static str> {
        Some("DUAL")
    }

    // Before 21c, Oracle's set operators are `UNION [ALL]`, `INTERSECT` and
    // `MINUS`: no `DISTINCT` quantifier, no `EXCEPT` and no `INTERSECT ALL` /
    // `EXCEPT ALL`, which fall back to joins.
    // https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/The-UNION-ALL-INTERSECT-MINUS-Operators.html
    fn set_ops_distinct(&self) -> bool {
        false
    }

    fn except_all(&self) -> bool {
        false
    }

    fn except_operator(&self) -> sqlparser::ast::SetOperator {
        sqlparser::ast::SetOperator::Minus
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use chrono::format::{Fixed, Item, Numeric, Pad};
    use insta::{assert_debug_snapshot, assert_snapshot};

    use super::{
        chrono_item_to_strftime, BigQueryDialect, ClickHouseDialect, Dialect, DialectHandler,
        DuckDbDialect, MsSqlDialect, MySqlDialect, PostgresDialect, RedshiftDialect,
    };

    #[test]
    fn test_dialect_from_str() {
        assert_debug_snapshot!(Dialect::from_str("postgres"), @"
        Ok(
            Postgres,
        )
        ");

        assert_debug_snapshot!(Dialect::from_str("foo"), @"
        Err(
            VariantNotFound,
        )
        ");
    }

    // -- chrono_item_to_strftime tests --

    #[test]
    fn chrono_item_to_strftime_numerics_zero_pad() {
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Year, Pad::Zero)).unwrap(), @"%Y");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::YearMod100, Pad::Zero)).unwrap(), @"%y");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Month, Pad::Zero)).unwrap(), @"%m");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Day, Pad::Zero)).unwrap(), @"%d");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Hour, Pad::Zero)).unwrap(), @"%H");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Hour12, Pad::Zero)).unwrap(), @"%I");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Minute, Pad::Zero)).unwrap(), @"%M");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Second, Pad::Zero)).unwrap(), @"%S");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Nanosecond, Pad::Zero)).unwrap(), @"%f");
    }

    #[test]
    fn chrono_item_to_strftime_numerics_no_pad() {
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Day, Pad::None)).unwrap(), @"%-d");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Month, Pad::None)).unwrap(), @"%-m");
    }

    #[test]
    fn chrono_item_to_strftime_numerics_space_pad() {
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Day, Pad::Space)).unwrap(), @"%_d");
        assert_snapshot!(chrono_item_to_strftime(&Item::Numeric(Numeric::Hour, Pad::Space)).unwrap(), @"%_H");
    }

    #[test]
    fn chrono_item_to_strftime_numeric_unknown() {
        // Numeric variants not in the explicit list have no spelling to give back
        assert!(chrono_item_to_strftime(&Item::Numeric(Numeric::Ordinal, Pad::Zero)).is_none());
    }

    #[test]
    fn chrono_item_to_strftime_fixed() {
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::ShortMonthName)).unwrap(), @"%b");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::LongMonthName)).unwrap(), @"%B");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::ShortWeekdayName)).unwrap(), @"%a");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::LongWeekdayName)).unwrap(), @"%A");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::UpperAmPm)).unwrap(), @"%p");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::LowerAmPm)).unwrap(), @"%P");
        assert_snapshot!(chrono_item_to_strftime(&Item::Fixed(Fixed::RFC3339)).unwrap(), @"%+");
    }

    #[test]
    fn chrono_item_to_strftime_fixed_unknown() {
        // Fixed variants not in the explicit list have no spelling to give back
        assert!(chrono_item_to_strftime(&Item::Fixed(Fixed::TimezoneOffsetColon)).is_none());
    }

    #[test]
    fn chrono_item_to_strftime_non_numeric_non_fixed() {
        // Literal and Space items aren't specifiers, so they have no spelling
        assert!(chrono_item_to_strftime(&Item::Literal("-")).is_none());
        assert!(chrono_item_to_strftime(&Item::Space(" ")).is_none());
        // chrono's stand-in for an unrecognized `%` escape
        assert!(chrono_item_to_strftime(&Item::Error).is_none());
    }

    // -- BigQueryDialect::translate_chrono_item tests --

    #[test]
    fn bigquery_translate_numeric_specifiers() {
        let bq = BigQueryDialect;
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Year, Pad::Zero)).unwrap(), @"%Y");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::YearMod100, Pad::Zero)).unwrap(), @"%y");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Month, Pad::Zero)).unwrap(), @"%m");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Day, Pad::Zero)).unwrap(), @"%d");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Hour, Pad::Zero)).unwrap(), @"%H");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Hour12, Pad::Zero)).unwrap(), @"%I");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Minute, Pad::Zero)).unwrap(), @"%M");
        assert_snapshot!(bq.translate_chrono_item(Item::Numeric(Numeric::Second, Pad::Zero)).unwrap(), @"%S");
    }

    #[test]
    fn bigquery_translate_fixed_specifiers() {
        let bq = BigQueryDialect;
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::ShortMonthName)).unwrap(), @"%b");
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::LongMonthName)).unwrap(), @"%B");
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::ShortWeekdayName)).unwrap(), @"%a");
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::LongWeekdayName)).unwrap(), @"%A");
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::UpperAmPm)).unwrap(), @"%p");
        assert_snapshot!(bq.translate_chrono_item(Item::Fixed(Fixed::RFC3339)).unwrap(), @"%Y-%m-%dT%H:%M:%S%Ez");
    }

    #[test]
    fn bigquery_translate_literal() {
        let bq = BigQueryDialect;
        assert_snapshot!(bq.translate_chrono_item(Item::Literal("-")).unwrap(), @"-");
        assert_snapshot!(bq.translate_chrono_item(Item::Literal("/")).unwrap(), @"/");
        // Single quotes are escaped by doubling
        assert_snapshot!(bq.translate_chrono_item(Item::Literal("'")).unwrap(), @"''");
        // Percent signs are escaped by doubling
        assert_snapshot!(bq.translate_chrono_item(Item::Literal("%")).unwrap(), @"%%");
    }

    #[test]
    fn bigquery_translate_space() {
        let bq = BigQueryDialect;
        // `assert_eq!` rather than an inline snapshot: insta trims trailing
        // whitespace, so a whitespace-only snapshot would also match `""`.
        assert_eq!(bq.translate_chrono_item(Item::Space(" ")).unwrap(), " ");
        assert_eq!(bq.translate_chrono_item(Item::Space("  ")).unwrap(), "  ");
    }

    #[test]
    fn bigquery_translate_unsupported_specifier() {
        let bq = BigQueryDialect;

        // Nanosecond (%f) is not supported by BigQuery
        let err = bq
            .translate_chrono_item(Item::Numeric(Numeric::Nanosecond, Pad::Zero))
            .unwrap_err();
        assert_snapshot!(err.to_string(), @r#"Error { kind: Error, span: None, reason: Simple("format specifier `%f` is not supported for BigQuery"), hints: [], code: None }"#);

        // Non-zero padding is not supported by BigQuery
        let err = bq
            .translate_chrono_item(Item::Numeric(Numeric::Day, Pad::None))
            .unwrap_err();
        assert_snapshot!(err.to_string(), @r#"Error { kind: Error, span: None, reason: Simple("format specifier `%-d` is not supported for BigQuery"), hints: [], code: None }"#);
        let err = bq
            .translate_chrono_item(Item::Numeric(Numeric::Month, Pad::None))
            .unwrap_err();
        assert_snapshot!(err.to_string(), @r#"Error { kind: Error, span: None, reason: Simple("format specifier `%-m` is not supported for BigQuery"), hints: [], code: None }"#);

        // LowerAmPm (%P) is not supported by BigQuery
        let err = bq
            .translate_chrono_item(Item::Fixed(Fixed::LowerAmPm))
            .unwrap_err();
        assert_snapshot!(err.to_string(), @r#"Error { kind: Error, span: None, reason: Simple("format specifier `%P` is not supported for BigQuery"), hints: [], code: None }"#);
    }

    // -- ClickHouseDialect::translate_chrono_item tests --
    //
    // ClickHouse formats dates with `formatDateTimeInJodaSyntax`, so specifiers
    // map to Joda pattern letters rather than strftime `%` codes.

    #[test]
    fn clickhouse_translate_numeric_specifiers() {
        let ch = ClickHouseDialect;
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Year, Pad::Zero)).unwrap(), @"yyyy");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::YearMod100, Pad::Zero)).unwrap(), @"yy");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Month, Pad::None)).unwrap(), @"M");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Month, Pad::Zero)).unwrap(), @"MM");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Day, Pad::None)).unwrap(), @"d");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Day, Pad::Zero)).unwrap(), @"dd");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Hour, Pad::Zero)).unwrap(), @"HH");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Hour12, Pad::Zero)).unwrap(), @"hh");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Minute, Pad::Zero)).unwrap(), @"mm");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Second, Pad::Zero)).unwrap(), @"ss");
        assert_snapshot!(ch.translate_chrono_item(Item::Numeric(Numeric::Nanosecond, Pad::Zero)).unwrap(), @"SSSSSS");
    }

    #[test]
    fn clickhouse_translate_fixed_specifiers() {
        let ch = ClickHouseDialect;
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::ShortMonthName)).unwrap(), @"MMM");
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::LongMonthName)).unwrap(), @"MMMM");
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::ShortWeekdayName)).unwrap(), @"EEE");
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::LongWeekdayName)).unwrap(), @"EEEE");
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::UpperAmPm)).unwrap(), @"aa");
        assert_snapshot!(ch.translate_chrono_item(Item::Fixed(Fixed::RFC3339)).unwrap(), @"yyyy-MM-dd'T'HH:mm:ss.SSSSSS'Z'");
    }

    #[test]
    fn clickhouse_translate_literal() {
        let ch = ClickHouseDialect;
        // Punctuation passes through unchanged (it's literal in a Joda pattern).
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("-")).unwrap(), @"-");
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("/")).unwrap(), @"/");
        // Alphanumeric runs are wrapped in single quotes so Joda treats them as
        // literal text rather than pattern letters.
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("foo")).unwrap(), @"'foo'");
        // An apostrophe inside an alphanumeric literal is escaped as a pair so
        // the quoted section doesn't end there.
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("o'clock")).unwrap(), @r"'o\'\'clock'");
        // A trailing apostrophe is escaped after the closing quote instead, so
        // sqlparser still doubles that quote.
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("foo'")).unwrap(), @r"'foo'\'\'");
        // A literal apostrophe is rendered as an escaped pair so it survives,
        // through the single-quoted SQL string literal it's embedded in, into
        // the Joda pattern as `''` (Joda's escape for a literal apostrophe).
        assert_snapshot!(ch.translate_chrono_item(Item::Literal("'")).unwrap(), @r"\'\'");
    }

    #[test]
    fn clickhouse_translate_space() {
        let ch = ClickHouseDialect;
        // See `bigquery_translate_space` for why these aren't snapshots.
        assert_eq!(ch.translate_chrono_item(Item::Space(" ")).unwrap(), " ");
        assert_eq!(ch.translate_chrono_item(Item::Space("  ")).unwrap(), "  ");
    }

    // -- unsupported-specifier errors --

    /// Every dialect that maps specifiers names the one it rejected; the span
    /// on the error covers the whole format string, so the name is the only
    /// thing that distinguishes `%P` from the `%d` beside it.
    #[test]
    fn unsupported_specifier_names_the_specifier_and_dialect() {
        // `%P` (lowercase am/pm) is mapped by none of them.
        let lower_am_pm = || Item::Fixed(Fixed::LowerAmPm);
        assert_snapshot!(
            PostgresDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for Postgres");
        assert_snapshot!(
            RedshiftDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for Redshift");
        assert_snapshot!(
            MsSqlDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for MSSQL");
        assert_snapshot!(
            MySqlDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for MySQL");
        assert_snapshot!(
            ClickHouseDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for ClickHouse");
        assert_snapshot!(
            DuckDbDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for DuckDB");
        assert_snapshot!(
            BigQueryDialect.translate_chrono_item(lower_am_pm()).unwrap_err().reason,
            @"format specifier `%P` is not supported for BigQuery");
    }

    /// chrono turns an escape it doesn't recognize into `Item::Error`, which
    /// has no specifier to name — the format string is malformed rather than
    /// beyond the dialect's reach.
    #[test]
    fn unrecognized_escape_reports_a_malformed_format_string() {
        assert_snapshot!(
            BigQueryDialect.translate_chrono_item(Item::Error).unwrap_err().reason,
            @"date format string contains an unrecognized specifier");
        assert_snapshot!(
            PostgresDialect.translate_chrono_item(Item::Error).unwrap_err().reason,
            @"date format string contains an unrecognized specifier");
        // End to end, so that the `Item::Error` premise stays pinned to what
        // chrono actually yields for an escape it doesn't recognize.
        assert_snapshot!(
            PostgresDialect.translate_prql_date_format("%Q").unwrap_err().reason,
            @"date format string contains an unrecognized specifier");
    }

    /// A specifier chrono understands but we have no spelling for keeps the
    /// generic message rather than leaking chrono's `Debug` variant name.
    #[test]
    fn unnameable_specifier_keeps_the_generic_message() {
        assert_snapshot!(
            PostgresDialect
                .translate_chrono_item(Item::Numeric(Numeric::Ordinal, Pad::Zero))
                .unwrap_err()
                .reason,
            @"PRQL doesn't support this format specifier");
    }

    /// chrono parses its aliases down to the same `Item` and keeps no source
    /// offsets, so an alias is named by its canonical spelling: `%e` is
    /// reported as `%_d`, the form chrono documents it as equal to.
    #[test]
    fn alias_specifier_is_named_by_its_canonical_spelling() {
        assert_snapshot!(
            PostgresDialect
                .translate_prql_date_format("%e")
                .unwrap_err()
                .reason,
            @"format specifier `%_d` is not supported for Postgres");
    }

    /// chrono keeps a `"` inside a literal that also has letters, such as
    /// `x"y`, so the double-quoted section wrapping it must escape the `"`
    /// rather than let it close the section early.
    #[test]
    fn double_quote_inside_quoted_literal_is_escaped() {
        let format = r#"%Y x"y %d"#;
        assert_snapshot!(
            PostgresDialect.translate_prql_date_format(format).unwrap(),
            @r#"YYYY "x\"y" DD"#);
        assert_snapshot!(
            RedshiftDialect.translate_prql_date_format(format).unwrap(),
            @r#"YYYY "x\"y" DD"#);
        assert_snapshot!(
            MsSqlDialect.translate_prql_date_format(format).unwrap(),
            @r#"yyyy "x\"y" dd"#);
    }

    /// A literal backslash before the `"` must be escaped too, otherwise the
    /// inserted backslash pairs with it and the `"` closes the section.
    #[test]
    fn backslash_and_double_quote_inside_quoted_literal_are_escaped() {
        let format = r#"%Y x\"y %d"#;
        assert_snapshot!(
            PostgresDialect.translate_prql_date_format(format).unwrap(),
            @r#"YYYY "x\\\"y" DD"#);
        assert_snapshot!(
            RedshiftDialect.translate_prql_date_format(format).unwrap(),
            @r#"YYYY "x\\\"y" DD"#);
        assert_snapshot!(
            MsSqlDialect.translate_prql_date_format(format).unwrap(),
            @r#"yyyy "x\\\"y" dd"#);
    }

    /// On ClickHouse an apostrophe inside a word such as `o'clock` is doubled
    /// within the quoted Joda section, so the section doesn't end there.
    #[test]
    fn apostrophe_inside_quoted_literal_is_doubled_on_clickhouse() {
        let prql = r#"from t | derive {a = (d | date.to_text "%H o'clock")}"#;
        let sql = crate::compile(
            prql,
            &crate::Options::default()
                .no_signature()
                .with_target(crate::Target::Sql(Some(Dialect::ClickHouse))),
        )
        .unwrap();
        assert_snapshot!(sql, @r"
        SELECT
          t.*,
          formatDateTimeInJodaSyntax(t.d, 'HH ''o\'\'clock''') AS a
        FROM
          t
        ");
    }

    /// Outside a quoted section MSSQL (.NET) also reads `\` as an escape, so a
    /// literal backslash must be doubled before the `"` is escaped.
    #[test]
    fn backslash_outside_quoted_literal_is_escaped_on_mssql() {
        assert_snapshot!(
            MsSqlDialect.translate_prql_date_format(r#"%Y \" %d"#).unwrap(),
            @r#"yyyy \\\" dd"#);
        assert_snapshot!(
            MsSqlDialect.translate_prql_date_format(r"%Y \ %d").unwrap(),
            @r"yyyy \\ dd");
    }
}

/*
## Set operations support matrix

Set-ops have quite different support in major SQL dialects. This is an attempt to document it.

| SQL construct                 | SQLite  | BQ     | Postgres | MySQL 8+ | DuckDB
|-------------------------------|---------|--------|----------|----------|--------
| UNION (implicit DISTINCT)     | x       |        | x        | x        | x
| UNION DISTINCT                |         | x      | x        | x        | x
| UNION ALL                     | x       | x      | x        | x        | x
| EXCEPT (implicit DISTINCT)    | x       |        | x        | x        | x
| EXCEPT DISTINCT               |         | x      | x        | x        | x
| EXCEPT ALL                    |         |        | x        | x        |


### UNION DISTINCT

For UNION, these are equivalent:
- a UNION DISTINCT b,
- DISTINCT (a UNION ALL b)
- DISTINCT (a UNION ALL (DISTINCT b))
- DISTINCT ((DISTINCT a) UNION ALL b)
- DISTINCT ((DISTINCT a) UNION ALL (DISTINCT b))


### EXCEPT DISTINCT

For EXCEPT it makes a difference when DISTINCT is applied. Below is a test query to validate
the behavior. When applied before EXCEPT, the output should be [3] and when applied after EXCEPT,
the output should be [2, 3].

```
SELECT * FROM (SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 2 UNION ALL SELECT 3) t
EXCEPT
SELECT * FROM (SELECT 1 UNION ALL SELECT 2) t;
```

All dialects seem to be applying *before*, but none seem to document that.


### INTERSECT DISTINCT

For INTERSECT, it does not matter when DISTINCT is applied. BigQuery documentation does mention
it is applied *after*, which makes me think there is a difference I'm not seeing.

My reasoning is that:
- Distinct is equivalent to applying `group * (take 1)`.
- In effect, this is a restriction that "each group can have at most one value".
- If we apply DISTINCT to any input of INTERSECT ALL, this restriction on the input is retained
  through the operation. That's because no group will not contain more values than it started with,
  and no group that was present in both inputs, will be missing from the output.
- Thus, applying distinct after INTERSECT ALL is equivalent to applying it to any of the inputs.

*/
