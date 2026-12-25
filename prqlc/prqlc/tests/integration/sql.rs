//! Simple tests for "this PRQL creates this SQL" go here.
use insta::assert_snapshot;
use prqlc::{sql, ErrorMessages, Options, SourceTree, Target};
use rstest::rstest;

pub(crate) fn compile(prql: &str) -> Result<String, ErrorMessages> {
    prqlc::compile(
        prql,
        &Options::default()
            .no_signature()
            .with_display(prqlc::DisplayOptions::Plain),
    )
}

fn compile_with_sql_dialect(prql: &str, dialect: sql::Dialect) -> Result<String, ErrorMessages> {
    prqlc::compile(
        prql,
        &Options::default()
            .no_signature()
            .with_target(Target::Sql(Some(dialect)))
            .with_display(prqlc::DisplayOptions::Plain),
    )
}

#[test]
fn test_stdlib() {
    assert_snapshot!(compile(r###"
    from employees
    aggregate (
        {salary_usd = min salary}
    )
    "###).unwrap(),
        @"
    SELECT
      MIN(salary) AS salary_usd
    FROM
      employees
    "
    );

    assert_snapshot!(compile(r###"
    from employees
    aggregate (
        {salary_usd = (math.round 2 salary)}
    )
    "###).unwrap(),
        @"
    SELECT
      ROUND(salary, 2) AS salary_usd
    FROM
      employees
    "
    );
}

#[test]
fn test_stdlib_math_module() {
    assert_snapshot!(compile(r#"
    from employees
    select {
      salary_abs = math.abs salary,
      salary_floor = math.floor salary,
      salary_ceil = math.ceil salary,
      salary_pi = math.pi,
      salary_exp = math.exp salary,
      salary_ln = math.ln salary,
      salary_log10 = math.log10 salary,
      salary_log = math.log 2 salary,
      salary_sqrt = math.sqrt salary,
      salary_degrees = math.degrees salary,
      salary_radians = math.radians salary,
      salary_cos = math.cos salary,
      salary_acos = math.acos salary,
      salary_sin = math.sin salary,
      salary_asin = math.asin salary,
      salary_tan = math.tan salary,
      salary_atan = math.atan salary,
      salary_pow = (salary | math.pow 2),
      salary_pow_op = salary ** 2,
    }
    "#).unwrap(), @"
    SELECT
      ABS(salary) AS salary_abs,
      FLOOR(salary) AS salary_floor,
      CEIL(salary) AS salary_ceil,
      PI() AS salary_pi,
      EXP(salary) AS salary_exp,
      LN(salary) AS salary_ln,
      LOG10(salary) AS salary_log10,
      LOG10(salary) / LOG10(2) AS salary_log,
      SQRT(salary) AS salary_sqrt,
      DEGREES(salary) AS salary_degrees,
      RADIANS(salary) AS salary_radians,
      COS(salary) AS salary_cos,
      ACOS(salary) AS salary_acos,
      SIN(salary) AS salary_sin,
      ASIN(salary) AS salary_asin,
      TAN(salary) AS salary_tan,
      ATAN(salary) AS salary_atan,
      POW(salary, 2) AS salary_pow,
      POW(salary, 2) AS salary_pow_op
    FROM
      employees
    "
    );
}

#[test]
fn test_stdlib_math_module_mssql() {
    assert_snapshot!(compile(r#"
  prql target:sql.mssql

  from employees
  select {
    salary_abs = math.abs salary,
    salary_floor = math.floor salary,
    salary_ceil = math.ceil salary,
    salary_pi = math.pi,
    salary_exp = math.exp salary,
    salary_ln = math.ln salary,
    salary_log10 = math.log10 salary,
    salary_log = math.log 2 salary,
    salary_sqrt = math.sqrt salary,
    salary_degrees = math.degrees salary,
    salary_radians = math.radians salary,
    salary_cos = math.cos salary,
    salary_acos = math.acos salary,
    salary_sin = math.sin salary,
    salary_asin = math.asin salary,
    salary_tan = math.tan salary,
    salary_atan = math.atan salary,
    salary_pow = (salary | math.pow 2),
  }
  "#).unwrap(), @"
    SELECT
      ABS(salary) AS salary_abs,
      FLOOR(salary) AS salary_floor,
      CEILING(salary) AS salary_ceil,
      PI() AS salary_pi,
      EXP(salary) AS salary_exp,
      LOG(salary) AS salary_ln,
      LOG10(salary) AS salary_log10,
      LOG10(salary) / LOG10(2) AS salary_log,
      SQRT(salary) AS salary_sqrt,
      DEGREES(salary) AS salary_degrees,
      RADIANS(salary) AS salary_radians,
      COS(salary) AS salary_cos,
      ACOS(salary) AS salary_acos,
      SIN(salary) AS salary_sin,
      ASIN(salary) AS salary_asin,
      TAN(salary) AS salary_tan,
      ATAN(salary) AS salary_atan,
      POWER(salary, 2) AS salary_pow
    FROM
      employees
    "
    );
}

#[test]
fn test_stdlib_text_module() {
    assert_snapshot!(compile(r#"
    from employees
    select {
      name_lower = (name | text.lower),
      name_upper = (name | text.upper),
      name_ltrim = (name | text.ltrim),
      name_rtrim = (name | text.rtrim),
      name_trim = (name | text.trim),
      name_length = (name | text.length),
      name_extract = (name | text.extract 3 5),
      name_replace = (name | text.replace "pika" "chu"),
      name_starts_with = (name | text.starts_with "pika"),
      name_contains = (name | text.contains "pika"),
      name_ends_with = (name | text.ends_with "pika"),
    }
    "#).unwrap(), @"
    SELECT
      LOWER(name) AS name_lower,
      UPPER(name) AS name_upper,
      LTRIM(name) AS name_ltrim,
      RTRIM(name) AS name_rtrim,
      TRIM(name) AS name_trim,
      CHAR_LENGTH(name) AS name_length,
      SUBSTRING(name, 3, 5) AS name_extract,
      REPLACE (name, 'pika', 'chu') AS name_replace,
      name LIKE CONCAT('pika', '%') AS name_starts_with,
      name LIKE CONCAT('%', 'pika', '%') AS name_contains,
      name LIKE CONCAT('%', 'pika') AS name_ends_with
    FROM
      employees
    "
    );
}

#[rstest]
#[case::generic(sql::Dialect::Generic, "LIKE CONCAT('%', 'pika', '%')")]
#[case::sqlite(sql::Dialect::SQLite, "LIKE '%' || 'pika' || '%'")] // `CONCAT` is not supported in SQLite
fn like_concat(#[case] dialect: sql::Dialect, #[case] expected_like: &'static str) {
    let query = r#"
  from employees
  select {
    name_ends_with = (name | text.contains "pika"),
  }
  "#;
    let expected = format!(
        r#"
SELECT
  name {expected_like} AS name_ends_with
FROM
  employees
"#
    );
    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected.trim_start()
    )
}

#[rstest]
#[case::generic(
    sql::Dialect::Generic,
    r#"
SELECT
  a,
  b,
  "col space"
FROM
  employees
"#
)]
#[case::snowflake(
    sql::Dialect::Snowflake,
    r#"
SELECT
  "a",
  "b",
  "col space"
FROM
  "employees"
"#
)]
#[case::oracle(
    sql::Dialect::Oracle,
    r#"
SELECT
  "a",
  "b",
  "col space"
FROM
  "employees"
"#
)]
fn test_quoting_style(#[case] dialect: sql::Dialect, #[case] expected_sql: &'static str) {
    let query = r#"
  from employees
  select { a, `b`, `col space` }
  "#;

    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected_sql.trim_start()
    )
}

#[rstest]
#[case::clickhouse(
    sql::Dialect::ClickHouse,
    "formatDateTimeInJodaSyntax(invoice_date, 'dd/MM/yyyy')"
)]
#[case::duckdb(sql::Dialect::DuckDb, "strftime(invoice_date, '%d/%m/%Y')")]
#[case::postgres(sql::Dialect::Postgres, "TO_CHAR(invoice_date, 'DD/MM/YYYY')")]
#[case::mssql(sql::Dialect::MsSql, "FORMAT(invoice_date, 'dd/MM/yyyy')")]
#[case::mysql(sql::Dialect::MySql, "DATE_FORMAT(invoice_date, '%d/%m/%Y')")]
#[case::bigquery(
    sql::Dialect::BigQuery,
    "FORMAT_TIMESTAMP('%d/%m/%Y', CAST(invoice_date AS TIMESTAMP))"
)]
fn date_to_text_operator(
    #[case] dialect: sql::Dialect,
    #[case] expected_date_to_text: &'static str,
) {
    let query = r#"
    from invoices
    select {
      invoice_date = (invoice_date | date.to_text "%d/%m/%Y")
    }"#;
    let expected = format!(
        r#"
SELECT
  {expected_date_to_text} AS invoice_date
FROM
  invoices
"#
    );
    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected.trim_start()
    )
}

#[rstest]
#[case::generic(sql::Dialect::Generic, "DATEDIFF(day, date_col, date_col2)")]
#[case::duckdb(sql::Dialect::DuckDb, "datediff('day', date_col, date_col2)")]
#[case::mssql(sql::Dialect::MsSql, "DATEDIFF(day, date_col, date_col2)")]
#[case::mysql(sql::Dialect::MySql, "TIMESTAMPDIFF(day, date_col, date_col2)")]
#[case::clickhouse(sql::Dialect::ClickHouse, "dateDiff('day', date_col, date_col2)")]
#[case::bigquery(sql::Dialect::BigQuery, "DATE_DIFF(date_col2, date_col, day)")]
fn date_diff_operator(#[case] dialect: sql::Dialect, #[case] expected_date_diff: &'static str) {
    let query = r#"
    from t
    select {
      d = (date.diff day date_col date_col2)
    }"#;
    let expected = format!(
        r#"
SELECT
  {expected_date_diff} AS d
FROM
  t
"#
    );
    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected.trim_start()
    )
}

#[test]
fn date_diff_snowflake() {
    // Snowflake quotes all identifiers
    assert_snapshot!(compile_with_sql_dialect(r#"
    from t
    select { d = (date.diff day date_col date_col2) }
    "#, sql::Dialect::Snowflake).unwrap(), @r#"
    SELECT
      DATEDIFF(day, "date_col", "date_col2") AS "d"
    FROM
      "t"
    "#);
}

#[test]
fn date_diff_literals() {
    // date.diff with literal date values
    assert_snapshot!(compile(r#"
    from t
    derive { diff = date.diff month @2021-01-01 @2021-06-30 }
    "#).unwrap(), @"
    SELECT
      *,
      DATEDIFF(month, DATE '2021-01-01', DATE '2021-06-30') AS diff
    FROM
      t
    ");
}

#[test]
fn date_diff_unsupported_dialects() {
    // PostgreSQL has no standard DATEDIFF function
    assert!(compile_with_sql_dialect(
        "from t | derive { d = date.diff day date_a date_b }",
        sql::Dialect::Postgres
    )
    .is_err());
    // SQLite has no built-in date diff function
    assert!(compile_with_sql_dialect(
        "from t | derive { d = date.diff day date_a date_b }",
        sql::Dialect::SQLite
    )
    .is_err());
}

/// Snowflake uses the generic form, but quotes identifiers, so it doesn't fit
/// the shared template in `date_trunc_operator`.
#[test]
fn date_trunc_snowflake() {
    assert_snapshot!(compile_with_sql_dialect(
        r#"from events | select {trunc_day = (event_time | date.trunc "day")}"#,
        sql::Dialect::Snowflake
    )
    .unwrap(), @r#"
    SELECT
      DATE_TRUNC('day', "event_time") AS "trunc_day"
    FROM
      "events"
    "#);
}

#[rstest]
#[case::sqlite(sql::Dialect::SQLite)]
#[case::mysql(sql::Dialect::MySql)]
fn date_trunc_unsupported_dialects(#[case] dialect: sql::Dialect) {
    // Neither SQLite nor MySQL has a DATE_TRUNC function
    assert!(compile_with_sql_dialect(
        r#"from events | select (event_time | date.trunc "day")"#,
        dialect
    )
    .is_err());
}

#[test]
fn date_to_text_bigquery_rfc3339() {
    assert_snapshot!(compile(r#"
    prql target:sql.bigquery

    from [{d = @2021-01-01}]
    derive {
      d_str = (d | date.to_text "%+")
    }"#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        DATE '2021-01-01' AS d)
    SELECT
      d,
      FORMAT_TIMESTAMP('%Y-%m-%dT%H:%M:%S%Ez', CAST(d AS TIMESTAMP)) AS d_str
    FROM
      table_0
    ");
}

/// The dialect forms are documented in
/// `web/book/src/reference/stdlib/date.md`, so each row of that table needs a
/// case here — except Snowflake, which `date_trunc_snowflake` covers.
#[rstest]
#[case::generic(sql::Dialect::Generic, "DATE_TRUNC('day', event_time)")]
#[case::duckdb(sql::Dialect::DuckDb, "DATE_TRUNC('day', event_time)")]
#[case::postgres(sql::Dialect::Postgres, "DATE_TRUNC('day', event_time)")]
#[case::mssql(sql::Dialect::MsSql, "DATETRUNC(day, event_time)")]
#[case::clickhouse(sql::Dialect::ClickHouse, "DATE_TRUNC('day', event_time)")]
#[case::bigquery(sql::Dialect::BigQuery, "DATE_TRUNC(event_time, DAY)")]
fn date_trunc_operator(#[case] dialect: sql::Dialect, #[case] expected_date_trunc: &'static str) {
    let query = r#"
    from events
    select {
      trunc_day = (event_time | date.trunc "day")
    }"#;
    let expected = format!(
        r#"
SELECT
  {expected_date_trunc} AS trunc_day
FROM
  events
"#
    );
    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected.trim_start()
    )
}

#[test]
fn json_of_test() {
    let pl = prqlc::prql_to_pl("from employees | take 10").unwrap();
    let json = prqlc::json::from_pl(&pl).unwrap();

    // Since the AST is so in flux right now just test that the brackets are present
    assert_eq!(json.chars().next().unwrap(), '{');
    assert_eq!(json.chars().nth(json.len() - 1).unwrap(), '}');
}

#[test]
fn test_precedence_division() {
    assert_snapshot!((compile(r###"
    from artists
    derive {
      p1 = a - (b + c), # needs parentheses
      p2 = x / (y * z), # needs parentheses
      np1 = x / y / z, # doesn't need parentheses
      p3 = x / (y / z), # needs parentheses
      np4 = (x / y) / z, # doesn't need parentheses
    }
    "###).unwrap()), @"
    SELECT
      *,
      a - (b + c) AS p1,
      x / (y * z) AS p2,
      x / y / z AS np1,
      x / (y / z) AS p3,
      x / y / z AS np4
    FROM
      artists
    ");
}

#[test]
fn test_sqlite_integer_division() {
    // Regression test: SQLite div_i formula must produce correct results
    // when |dividend| < |divisor| (result should be 0).
    // The old formula ROUND(ABS(l/r) - 0.5) * SIGN(l) * SIGN(r) was wrong
    // because SQLite integer division gives 0 for |l| < |r|, and
    // ROUND(ABS(0) - 0.5) = ROUND(-0.5) = -1 in SQLite.
    assert_snapshot!(compile_with_sql_dialect(r#"
    from t
    select { x = a // b }
    "#, sql::Dialect::SQLite).unwrap(), @"
    SELECT
      CAST(ABS(a * 1.0 / b) AS INTEGER) * SIGN(a) * SIGN(b) AS x
    FROM
      t
    ");
}

#[test]
fn test_between_optimization() {
    // Regression test: >= and <= on same column should produce BETWEEN
    assert_snapshot!(compile(r#"
    from t
    filter (a >= 5 && a <= 10)
    "#).unwrap(), @r"
    SELECT
      *
    FROM
      t
    WHERE
      a BETWEEN 5 AND 10
    ");
}

#[test]
fn test_precedence_01() {
    assert_snapshot!((compile(r###"
    from artists
    derive {
      p1 = a - (b + c), # needs parentheses
      p2 = a / (b * c), # needs parentheses
      np1 = a + (b - c), # no parentheses
      np2 = (a + b) - c, # no parentheses
    }
    "###).unwrap()), @"
    SELECT
      *,
      a - (b + c) AS p1,
      a / (b * c) AS p2,
      a + b - c AS np1,
      a + b - c AS np2
    FROM
      artists
    ");
}

#[test]
fn test_precedence_02() {
    assert_snapshot!((compile(r###"
    from x
    derive {
      temp_c = (temp_f - 32) / 1.8,
      temp_f = temp_c * 9/5,
      temp_z = temp_x + 9 - 5,
    }
    "###).unwrap()), @"
    SELECT
      *,
      (temp_f - 32) / 1.8 AS temp_c,
      (temp_f - 32) / 1.8 * 9 / 5 AS temp_f,
      temp_x + 9 - 5 AS temp_z
    FROM
      x
    ");
}

#[test]
fn test_precedence_03() {
    assert_snapshot!((compile(r###"
    from numbers
    derive {
      sum_1 = a + b,
      sum_2 = std.add a b,
      g = -a
    }
    select {
      result = c * sum_1 + sum_2,
      a * g
    }
    "###).unwrap()), @"
    SELECT
      c * (a + b) + a + b AS result,
      a * - a
    FROM
      numbers
    ");
}

#[test]
fn test_precedence_04() {
    assert_snapshot!((compile(r###"
    from comparisons
    select {
      gtz = a > 0,
      ltz = !(a > 0),
      zero = !gtz && !ltz,
      is_not_equal = !(a==b),
      is_not_gt = !(a>b),
      negated_is_null_1 = !a == null,
      negated_is_null_2 = (!a) == null,
      is_not_null = !(a == null),
      (a + b) == null,
    }
    "###).unwrap()), @"
    SELECT
      a > 0 AS gtz,
      NOT a > 0 AS ltz,
      NOT a > 0
      AND NOT NOT a > 0 AS zero,
      NOT a = b AS is_not_equal,
      NOT a > b AS is_not_gt,
      (NOT a) IS NULL AS negated_is_null_1,
      (NOT a) IS NULL AS negated_is_null_2,
      NOT a IS NULL AS is_not_null,
      a + b IS NULL
    FROM
      comparisons
    ");
}

#[test]
fn test_precedence_05() {
    assert_snapshot!(compile(
    r###"
    from numbers
    derive x = (y - z)
    select {
      c - (a + b),
      c + (a - b),
      c + a - b,
      c + a + b,
      (c + a) - b,
      ((c - d) - (a - b)),
      ((c + d) + (a - b)),
      a / (b * c),
      +x,
      -x,
    }
    "###
    ).unwrap(), @"
    SELECT
      c - (a + b),
      c + a - b,
      c + a - b,
      c + a + b,
      c + a - b,
      c - d - (a - b),
      c + d + a - b,
      a / (b * c),
      y - z AS x,
      -(y - z)
    FROM
      numbers
    "
    );
}

#[test]
fn test_pow_is_right_associative() {
    assert_snapshot!(compile(r#"
    from numbers
    select {
      c ** a ** b,
      (c ** a) ** b
    }
    "#).unwrap(), @r#"
    SELECT
      POW(c, POW(a, b)),
      POW(POW(c, a), b)
    FROM
      numbers
    "#
    );
}

#[test]
fn test_append() {
    assert_snapshot!(compile(r###"
    from employees
    append managers
    "###).unwrap(), @"
    SELECT
      *
    FROM
      employees
    UNION ALL
    SELECT
      *
    FROM
      managers
    ");

    assert_snapshot!(compile(r###"
    from employees
    select {name, cost = salary}
    take 3
    append (
        from employees
        select {name, cost = salary + bonuses}
        take 10
    )
    "###).unwrap(), @"
    SELECT
      *
    FROM
      (
        SELECT
          name,
          salary AS cost
        FROM
          employees
        LIMIT
          3
      ) AS table_2
    UNION ALL
    SELECT
      *
    FROM
      (
        SELECT
          name,
          salary + bonuses AS cost
        FROM
          employees
        LIMIT
          10
      ) AS table_3
    ");

    assert_snapshot!(compile(r###"
    let distinct = rel -> (_param.rel | group this (take 1))
    let union = func `default_db.bottom` top -> (top | append bottom | distinct)

    from employees
    union (from managers)
    "###).unwrap(), @"
    SELECT
      *
    FROM
      employees
    UNION
    DISTINCT
    SELECT
      *
    FROM
      managers
    ");

    assert_snapshot!(compile(r###"
    let distinct = rel -> (_param.rel | group this (take 1))
    let union = func `default_db.bottom` top -> (top | append bottom | distinct)

    from employees
    append managers
    union all_employees_of_some_other_company
    "###).unwrap(), @"
    SELECT
      *
    FROM
      employees
    UNION ALL
    SELECT
      *
    FROM
      managers
    UNION
    DISTINCT
    SELECT
      *
    FROM
      all_employees_of_some_other_company
    ");
}

#[test]
fn test_remove_01() {
    assert_snapshot!(compile(r#"
    from albums
    remove artists
    "#).unwrap(),
        @"
    SELECT
      *
    FROM
      albums AS t
    EXCEPT
      ALL
    SELECT
      *
    FROM
      artists AS b
    "
    );
}

#[test]
fn test_remove_02() {
    assert_snapshot!(compile(r#"
    from album
    select artist_id
    remove (
        from artist | select artist_id
    )
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    )
    SELECT
      artist_id
    FROM
      album
    EXCEPT
      ALL
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_remove_03() {
    assert_snapshot!(compile(r#"
    from album
    select {artist_id, title}
    remove (
        from artist | select artist_id
    )
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    )
    SELECT
      album.artist_id,
      album.title
    FROM
      album
      LEFT OUTER JOIN table_0 ON album.artist_id = table_0.artist_id
    WHERE
      table_0.artist_id IS NULL
    "
    );
}

#[test]
fn test_remove_04() {
    assert_snapshot!(compile(r#"
    prql target:sql.sqlite

    from album
    remove artist
    "#).unwrap_err(),
        @"
    Error: The dialect SQLiteDialect does not support EXCEPT ALL
    ↳ Hint: providing more column information will allow the query to be translated to an anti-join.
    "
    );
}

#[test]
fn test_remove_05() {
    assert_snapshot!(compile(r#"
    prql target:sql.sqlite

    let distinct = rel -> (from t = _param.rel | group {t.*} (take 1))
    let except = `default_db.bottom` top -> (top | distinct | remove bottom)

    from album
    select {artist_id, title}
    except (from artist | select {artist_id, name})
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id,
        name
      FROM
        artist
    )
    SELECT
      artist_id,
      title
    FROM
      album
    EXCEPT
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_remove_06() {
    assert_snapshot!(compile(r#"
    prql target:sql.sqlite

    let distinct = rel -> (from t = _param.rel | group {t.*} (take 1))
    let except = func `default_db.bottom` top -> (top | distinct | remove bottom)

    from album
    except artist
    "#).unwrap(),
        @"
    SELECT
      *
    FROM
      album AS t
    EXCEPT
    SELECT
      *
    FROM
      artist AS b
    "
    );
}

#[test]
fn test_intersect_01() {
    assert_snapshot!(compile(r#"
    from album
    intersect artist
    "#).unwrap(),
        @"
    SELECT
      *
    FROM
      album AS t
    INTERSECT ALL
    SELECT
      *
    FROM
      artist AS b
    "
    );
}

#[test]
fn test_intersect_02() {
    assert_snapshot!(compile(r#"
    from album
    select artist_id
    intersect (
        from artist | select artist_id
    )
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    )
    SELECT
      artist_id
    FROM
      album
    INTERSECT ALL
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_intersect_03() {
    assert_snapshot!(compile(r#"
    let distinct = rel -> (_param.rel | group this (take 1))

    from album
    select artist_id
    distinct
    intersect (
        from artist | select artist_id
    )
    distinct
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    ),
    table_1 AS (
      SELECT
        artist_id
      FROM
        album
      INTERSECT
      DISTINCT
      SELECT
        *
      FROM
        table_0
    )
    SELECT DISTINCT
      artist_id
    FROM
      table_1
    "
    );
}

#[test]
fn test_intersect_04() {
    assert_snapshot!(compile(r#"
    let distinct = rel -> (_param.rel | group this (take 1))

    from album
    select artist_id
    intersect (
        from artist | select artist_id
    )
    distinct
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    ),
    table_1 AS (
      SELECT
        artist_id
      FROM
        album
      INTERSECT ALL
      SELECT
        *
      FROM
        table_0
    )
    SELECT DISTINCT
      artist_id
    FROM
      table_1
    "
    );
}

#[test]
fn test_intersect_05() {
    assert_snapshot!(compile(r#"
    let distinct = rel -> (_param.rel | group this (take 1))

    from album
    select artist_id
    distinct
    intersect (
        from artist | select artist_id
    )
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        artist_id
      FROM
        artist
    )
    SELECT
      artist_id
    FROM
      album
    INTERSECT
    DISTINCT
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_intersect_06() {
    assert_snapshot!(compile(r#"
    prql target:sql.sqlite

    from album
    intersect artist
    "#).unwrap_err(),
        @"
    Error: The dialect SQLiteDialect does not support INTERSECT ALL
    ↳ Hint: providing more column information will allow the query to be translated to an anti-join.
    "
    );
}

#[test]
fn test_intersect_07() {
    assert_snapshot!(compile(r#"
    from ds2 = foo.t1
    join side:inner ds1 = bar.t2 (ds2.idx==ds1.idx)
    aggregate { count this }
    "#).unwrap(),
        @"
    SELECT
      COUNT(*)
    FROM
      foo.t1 AS ds2
      INNER JOIN bar.t2 AS ds1 ON ds2.idx = ds1.idx
    "
    );
}

#[test]
fn test_intersect_08() {
    // A join condition beyond the column equalities must not be dropped by
    // rewriting the join into INTERSECT.
    assert_snapshot!(compile(r#"
    from t1
    select {a, b}
    join t2 = (from t2 | select {x, y}) (this.a == that.x && this.b == that.y && this.a > 3)
    select {a, b}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        t2
    )
    SELECT
      t1.a,
      t1.b
    FROM
      t1
      INNER JOIN table_0 ON t1.a = table_0.x
      AND t1.b = table_0.y
      AND t1.a > 3
    ");
}

#[test]
fn test_intersect_09() {
    // INTERSECT compares columns by position, so the join must pair them in
    // the same order: here `a` is compared with `y`, not `x`.
    assert_snapshot!(compile(r#"
    from t1
    select {a, b}
    join t2 = (from t2 | select {x, y}) (this.a == that.y && this.b == that.x)
    select {a, b}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        t2
    )
    SELECT
      t1.a,
      t1.b
    FROM
      t1
      INNER JOIN table_0 ON t1.a = table_0.y
      AND t1.b = table_0.x
    ");
}

#[test]
fn test_intersect_10() {
    // `b`'s columns are unknown, so `SELECT * FROM b` may return more columns
    // than the join compares; a semi-join on one column must stay a join.
    assert_snapshot!(compile(r#"
    from a
    join b (==id)
    select {a.id}
    "#).unwrap(), @"
    SELECT
      a.id
    FROM
      a
      INNER JOIN b ON a.id = b.id
    ");
}

#[test]
fn test_remove_08() {
    // As in `test_intersect_10`, an anti-join against a table with unknown
    // columns must stay a join rather than become `EXCEPT ... SELECT *`.
    assert_snapshot!(compile(r#"
    from a
    join side:left b (==id)
    filter b.id == null
    select {a.id}
    "#).unwrap(), @"
    SELECT
      a.id
    FROM
      a
      LEFT OUTER JOIN b ON a.id = b.id
    WHERE
      b.id IS NULL
    ");
}

#[test]
fn test_remove_07() {
    // Extra conditions in the join or the null-check filter must not be
    // dropped by rewriting into EXCEPT.
    assert_snapshot!(compile(r#"
    from t1
    select {a, b}
    join side:left t2 = (from t2 | select {x, y}) (this.a == that.x && this.b == that.y && this.a > 3)
    filter (t2.x == null && t2.y == null)
    select {a, b}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        t2
    )
    SELECT
      t1.a,
      t1.b
    FROM
      t1
      LEFT OUTER JOIN table_0 ON t1.a = table_0.x
      AND t1.b = table_0.y
      AND t1.a > 3
    WHERE
      table_0.x IS NULL
      AND table_0.y IS NULL
    ");

    assert_snapshot!(compile(r#"
    from t1
    select {a, b}
    join side:left t2 = (from t2 | select {x, y}) (this.a == that.x && this.b == that.y)
    filter (t2.x == null && t2.y == null && a > 3)
    select {a, b}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        t2
    )
    SELECT
      t1.a,
      t1.b
    FROM
      t1
      LEFT OUTER JOIN table_0 ON t1.a = table_0.x
      AND t1.b = table_0.y
    WHERE
      table_0.x IS NULL
      AND table_0.y IS NULL
      AND t1.a > 3
    ");

    assert_snapshot!(compile(r#"
    from t1
    select {a, b}
    join side:left t2 = (from t2 | select {x, y}) (this.a == that.x && this.b == that.y)
    filter (t2.x == null && t2.y == null && a == null)
    select {a, b}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        t2
    )
    SELECT
      t1.a,
      t1.b
    FROM
      t1
      LEFT OUTER JOIN table_0 ON t1.a = table_0.x
      AND t1.b = table_0.y
    WHERE
      table_0.x IS NULL
      AND table_0.y IS NULL
      AND t1.a IS NULL
    ");
}

#[test]
fn test_sort_in_nested_join() {
    assert_snapshot!(compile(r#"
    from albums
    join side:left (
        from artists
        sort {-`artist-id`}
        take 10
    ) (this.artist_id == that.artist_id) | take 10
    "#).unwrap(),
        @r#"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        artists
      ORDER BY
        "artist-id" DESC
      LIMIT
        10
    )
    SELECT
      albums.*,
      table_0.*
    FROM
      albums
      LEFT OUTER JOIN table_0 ON albums.artist_id = table_0.artist_id
    LIMIT
      10
    "#
    );
}

#[test]
fn test_sort_in_nested_join_with_extra_derive_and_select() {
    // #5302
    assert_snapshot!(compile(r#"
    from albums
    join side:left  (
      from artists
      derive {
        my_new_col = f"artist: {name}"
      }
      group {my_new_col} (aggregate { first_name = first this.`name`})
      sort {this.my_new_col, first_name}
      derive {new_name = first_name, other_new_name = first_name}
      select {this.my_new_col, this.new_name, this.other_new_name}
    ) (this.id == that.my_new_col)
    "#).unwrap(),
        @"
    WITH
    table_1 AS (
      SELECT
        CONCAT('artist: ', name) AS my_new_col,
        FIRST_VALUE(name) AS _expr_0
      FROM
        artists
      GROUP BY
        CONCAT('artist: ', name)
    ),
    table_2 AS (
      SELECT
        my_new_col,
        _expr_0 AS new_name,
        _expr_0 AS other_new_name,
        _expr_0
      FROM
        table_1
    ),
    table_0 AS (
      SELECT
        my_new_col,
        new_name,
        other_new_name,
        _expr_0
      FROM
        table_2
    )
    SELECT
      albums.*,
      table_0.my_new_col,
      table_0.new_name,
      table_0.other_new_name
    FROM
      albums
      LEFT OUTER JOIN table_0 ON albums.id = table_0.my_new_col
    "
    );
}

#[test]
fn test_sort_in_nested_append() {
    assert_snapshot!(compile(r#"
    from `albums`
    select { `album_id`, `title` }
    sort {+`album_id`}
    take 2
    append (
        from `albums`
        select { `album_id`, `title` }
        sort {-`album_id`}
        take 2
    )
    "#).unwrap(),
        @"
    SELECT
      *
    FROM
      (
        SELECT
          album_id,
          title
        FROM
          albums
        ORDER BY
          album_id
        LIMIT
          2
      ) AS table_2
    UNION ALL
    SELECT
      *
    FROM
      (
        SELECT
          album_id,
          title
        FROM
          albums
        ORDER BY
          album_id DESC
        LIMIT
          2
      ) AS table_3
    "
    );
}

#[test]
fn test_sort_select_redundant_cte() {
    assert_snapshot!((compile(r#"
    let a = (
      from sometable
      sort {foo}
      select {
        foo
      }
    )
    let b = (
      from a
    )
    from b
    "#
    ).unwrap()), @"
    WITH
    a AS (
      SELECT
        foo
      FROM
        sometable
    ),
    b AS (
      SELECT
        foo
      FROM
        a
    )
    SELECT
      foo
    FROM
      b
    ORDER BY
      foo
    ");
}

#[test]
fn test_column_name_extraction_in_s_strings() {
    assert_snapshot!(compile(r#"
from s"SELECT album_id, artist_id `title` FROM `albums`"
join side:left (
    s"SELECT id, name FROM `artists`"
) (this.artist_id == that.id)
"#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        album_id,
        artist_id `title`
      FROM
        `albums`
    ),
    table_1 AS (
      SELECT
        id,
        name
      FROM
        `artists`
    )
    SELECT
      table_0.album_id,
      table_0.title,
      table_0.artist_id,
      table_1.id,
      table_1.name
    FROM
      table_0
      LEFT OUTER JOIN table_1 ON table_0.artist_id = table_1.id
    "
    )
}

#[test]
fn test_s_string_column_order_is_preserved() {
    // The columns extracted from a table s-string keep the order they appear in
    // within the SQL, rather than being sorted by name.
    assert_snapshot!(compile(r#"
    let x = s"SELECT b, a FROM t"

    from x
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        b,
        a
      FROM
        t
    )
    SELECT
      b,
      a
    FROM
      table_0
    ");
}

#[test]
fn test_rn_ids_are_unique() {
    // this is wrong, output will have duplicate y_id and x_id
    assert_snapshot!((compile(r###"
    from y_orig
    group {y_id} (
        take 2 # take 1 uses `distinct` instead of partitioning, which might be a separate bug
    )
    group {x_id} (
        take 3
    )
    "###).unwrap()), @"
    WITH
    table_1 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            y_id) AS _expr_1
      FROM
        y_orig
    ),
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            x_id) AS _expr_0
      FROM
        table_1
      WHERE
        _expr_1 <= 2
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 <= 3
    ");
}

#[test]
fn test_quoting_01() {
    // GH-#822
    assert_snapshot!((compile(r###"
    prql target:sql.postgres
    let UPPER = (
        default_db.lower
    )
    from UPPER
    join `some_schema.tablename` (==id)
    derive `from` = 5
    "###).unwrap()), @r#"
    WITH
    "UPPER" AS (
      SELECT
        *
      FROM
        lower
    )
    SELECT
      "UPPER".*,
      "some_schema.tablename".*,
      5 AS "from"
    FROM
      "UPPER"
      INNER JOIN "some_schema.tablename" ON "UPPER".id = "some_schema.tablename".id
    "#);
}

#[test]
fn test_quoting_02() {
    // GH-1493
    let query = r###"
    from `dir/*.parquet`
    "###;
    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *
    FROM
      "dir/*.parquet"
    "#);
}

#[test]
fn test_quoting_03() {
    // GH-#852
    assert_snapshot!((compile(r###"
    prql target:sql.bigquery
    from `schema.table`
    join `schema.table2` (==id)
    join c = `schema.t-able` (`schema.table`.id == c.id)
    "###).unwrap()), @"
    SELECT
      `schema.table`.*,
      `schema.table2`.*,
      c.*
    FROM
      `schema.table`
      INNER JOIN `schema.table2` ON `schema.table`.id = `schema.table2`.id
      INNER JOIN `schema.t-able` AS c ON `schema.table`.id = c.id
    ");
}

#[test]
fn test_quoting_04() {
    assert_snapshot!((compile(r###"
    from table
    select `first name`
    "###).unwrap()), @r#"
    SELECT
      "first name"
    FROM
      "table"
    "#);
}

#[test]
fn test_quoting_05() {
    assert_snapshot!((compile(r###"
        from as = Assessment
    "###).unwrap()), @r#"
    SELECT
      *
    FROM
      "Assessment" AS "as"
    "#);
}

#[test]
fn test_quoting_06() {
    let prql = "
prql target:sql.bigquery

from `some_dataset.demo`
select {`hash`}
";

    assert_snapshot!(compile(prql).unwrap(), @"
    SELECT
      `hash`
    FROM
      `some_dataset.demo`
    ");
}

#[test]
fn test_sorts_01() {
    assert_snapshot!((compile(r###"
    from invoices
    sort {issued_at, -amount, +num_of_articles}
    "###
    ).unwrap()), @"
    SELECT
      *
    FROM
      invoices
    ORDER BY
      issued_at,
      amount DESC,
      num_of_articles
    ");

    assert_snapshot!((compile(r#"
    from x
    derive somefield = "something"
    sort {somefield}
    select {renamed = somefield}
    "#
    ).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        'something' AS renamed,
        'something' AS _expr_0
      FROM
        x
    )
    SELECT
      renamed
    FROM
      table_0
    ORDER BY
      _expr_0
    ");
}

#[test]
fn test_sorts_02() {
    // issue #3129

    assert_snapshot!((compile(r###"
    let x = (
      from table
      sort index
      select {fieldA}
    )
    from x
    "###
    ).unwrap()), @r#"
    WITH
    table_0 AS (
      SELECT
        "fieldA",
        "index"
      FROM
        "table"
    ),
    x AS (
      SELECT
        "fieldA",
        "index"
      FROM
        table_0
    )
    SELECT
      "fieldA"
    FROM
      x
    ORDER BY
      "index"
    "#);
}

#[test]
fn test_sorts_03() {
    assert_snapshot!((compile(r#"
    from a
    join b side:left (==col)
    sort a.col
    select !{a.col}
    take 5
    "#
    ).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        a.*,
        b.*,
        a.col AS _expr_0
      FROM
        a
        LEFT OUTER JOIN b ON a.col = b.col
      ORDER BY
        a.col
      LIMIT
        5
    )
    SELECT
      *
    FROM
      table_0
    ORDER BY
      _expr_0
    ");
}

/// The columns that a relation is sorted by are referred to by the names they have in that
/// relation, whatever the SELECT names them (#3129)
#[test]
fn test_sort_column_names() {
    // the new `x` doesn't affect the order
    assert_snapshot!(compile(r#"
    from a
    sort {-x}
    derive x = 0 - id
    "#).unwrap(), @"
    SELECT
      *,
      0 - id AS x
    FROM
      a
    ORDER BY
      a.x DESC
    ");

    // `a.*` might contain an `id` as well, so `b.id` needs another name
    assert_snapshot!(compile(r#"
    from a
    join b (==id)
    sort {-b.id}
    select !{b.id}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        a.*,
        b.*,
        b.id AS _expr_0
      FROM
        a
        INNER JOIN b ON a.id = b.id
    )
    SELECT
      *
    FROM
      table_0
    ORDER BY
      _expr_0 DESC
    ");

    assert_snapshot!(compile(r#"
    from a
    join b (==id)
    derive d = b.y + 1
    filter b.id > 1
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        a.*,
        b.id AS _expr_0,
        b.*,
        b.y + 1 AS d
      FROM
        a
        INNER JOIN b ON a.id = b.id
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 > 1
    ");

    // `x` is only in the CTEs for the sake of the order
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb

    from a
    sort {-x}
    take 4
    select !{x}
    filter id > 1
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        *
      FROM
        a
      ORDER BY
        x DESC
      LIMIT
        4
    ),
    table_0 AS (
      SELECT
        *
      FROM
        table_1
    )
    SELECT
      * EXCLUDE (x)
    FROM
      table_0
    WHERE
      id > 1
    ORDER BY
      x DESC
    ");
}

/// The order of a table variable refers to the instance of it that is selected from (#3129)
#[test]
fn test_sort_from_table_variable() {
    assert_snapshot!(compile(r#"
    let t = (from a | sort x | select {n = x, id})
    from t
    join b (==id)
    select {n = t.id}
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x AS n,
        id,
        x
      FROM
        a
    ),
    t AS (
      SELECT
        n,
        id,
        x
      FROM
        table_0
    )
    SELECT
      t.id AS n
    FROM
      t
      INNER JOIN b ON t.id = b.id
    ORDER BY
      t.x
    ");

    // the order is by `a.x` and not by the new `x`
    assert_snapshot!(compile(r#"
    let t = (from a | sort x | select {id})
    from t
    derive x = 100 - id
    filter x > 5
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        id,
        x
      FROM
        a
    ),
    t AS (
      SELECT
        id,
        x
      FROM
        table_1
    ),
    table_0 AS (
      SELECT
        id,
        100 - id AS x,
        x AS _expr_0
      FROM
        t
    )
    SELECT
      id,
      x
    FROM
      table_0
    WHERE
      x > 5
    ORDER BY
      _expr_0
    ");

    assert_snapshot!(compile(r#"
    let t = (from a | sort x)
    from t
    take 2
    select {id, y = x}
    select {id}
    derive y = 100 - id
    "#).unwrap(), @"
    WITH
    t AS (
      SELECT
        *
      FROM
        a
    ),
    table_0 AS (
      SELECT
        id,
        x
      FROM
        t
      ORDER BY
        x
      LIMIT
        2
    )
    SELECT
      id,
      100 - id AS y
    FROM
      table_0
    ORDER BY
      x
    ");
}

/// A column that `t` contains only for the sake of its order isn't selected from it (#4719)
#[test]
fn test_sort_hidden_column() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb

    let t = (from a | sort x | select !{x})
    from b
    join t (==id)
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        a
    ),
    t AS (
      SELECT
        *
      FROM
        table_0
    )
    SELECT
      b.*,
      t.* EXCLUDE (x)
    FROM
      b
      INNER JOIN t ON b.id = t.id
    ");

    assert_snapshot!(compile(r#"
    prql target:sql.duckdb

    let t = (from a | sort x | select !{x})
    from t
    append t
    append (from t | take 1)
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        *
      FROM
        a
    ),
    t AS (
      SELECT
        *
      FROM
        table_1
    )
    SELECT
      * EXCLUDE (x)
    FROM
      t
    UNION ALL
    SELECT
      * EXCLUDE (x)
    FROM
      t AS table_2
    UNION ALL
    SELECT
      *
    FROM
      (
        SELECT
          * EXCLUDE (x)
        FROM
          t
        ORDER BY
          x
        LIMIT
          1
      ) AS table_4
    ");
}

/// A column can't be added to only one side of a set operation (#3129)
#[test]
fn test_sort_hidden_column_append() {
    assert_snapshot!(compile(r#"
    let t = (from a | sort x | select {id})
    from t
    append t
    filter id > 1
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        id,
        x
      FROM
        a
    ),
    t AS (
      SELECT
        id,
        x
      FROM
        table_1
    ),
    table_0 AS (
      SELECT
        id
      FROM
        t
      UNION ALL
      SELECT
        id
      FROM
        t AS table_2
    )
    SELECT
      id
    FROM
      table_0
    WHERE
      id > 1
    ");
}

/// A `take` needs the columns it's sorted by, even if nothing after it does
#[test]
fn test_sort_take_before_group() {
    assert_snapshot!(compile(r#"
    from a
    derive x = y * -1
    filter z > 3
    derive z = z * 2
    sort x
    take 5
    group z (aggregate {n = sum w})
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        w,
        y * -1 AS _expr_0,
        z
      FROM
        a
    ),
    table_0 AS (
      SELECT
        z * 2 AS z,
        w
      FROM
        table_1
      WHERE
        z > 3
      ORDER BY
        _expr_0
      LIMIT
        5
    )
    SELECT
      z,
      COALESCE(SUM(w), 0) AS n
    FROM
      table_0
    GROUP BY
      z
    ");
}

/// The second `take` sorts what the first one kept
#[test]
fn test_sort_two_takes_before_group() {
    assert_snapshot!(compile(r#"
    from a
    sort x
    take 5
    sort {-y}
    take 3
    group y (aggregate {n = sum w})
    "#).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        y,
        w
      FROM
        a
      ORDER BY
        x
      LIMIT
        5
    ),
    table_0 AS (
      SELECT
        y,
        w
      FROM
        table_1
      ORDER BY
        y DESC
      LIMIT
        3
    )
    SELECT
      y,
      COALESCE(SUM(w), 0) AS n
    FROM
      table_0
    GROUP BY
      y
    ");
}

/// A constant doesn't affect the order, and a number would be read as the position of a
/// column
#[test]
fn test_sort_unselected_constant() {
    assert_snapshot!(compile(r#"
    from a
    derive x = 1
    sort {x, y}
    take 5
    group z (aggregate {n = sum w})
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        z,
        w
      FROM
        a
      ORDER BY
        y
      LIMIT
        5
    )
    SELECT
      z,
      COALESCE(SUM(w), 0) AS n
    FROM
      table_0
    GROUP BY
      z
    ");
}

#[test]
fn test_sort_distinct_on() {
    // `y` isn't selected, so the order can't refer to it by an alias
    assert_snapshot!(compile(r#"
    prql target:sql.postgres

    from b
    select {z, y = x + 1}
    group {z} (sort {y} | take 1)
    select {z}
    "#).unwrap(), @"
    SELECT DISTINCT
      ON (z) z
    FROM
      b
    ORDER BY
      z,
      x + 1
    ");

    // DISTINCT ON and ORDER BY both refer to the `x` of `a`
    assert_snapshot!(compile(r#"
    prql target:sql.postgres

    from a
    derive x = 1
    group a.x (sort y | take 1)
    "#).unwrap(), @"
    SELECT DISTINCT
      ON (a.x) *,
      1 AS x
    FROM
      a
    ORDER BY
      a.x,
      y
    ");
}

#[test]
fn test_sort_before_aggregate() {
    assert_snapshot!((compile(r#"
    from a
    sort a.col
    aggregate { result = sum a.col_to_agg }
    "#
    ).unwrap()), @"
    SELECT
      COALESCE(SUM(col_to_agg), 0) AS result
    FROM
      a
    ");
}

#[test]
fn test_numbers() {
    let query = r###"
    from numbers
    select {
        v = 5.000_000_1,
        w = 5_000,
        x = 5,
        y = 5.0,
        z = 5.00,
    }
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      5.0000001 AS v,
      5000 AS w,
      5 AS x,
      5.0 AS y,
      5.0 AS z
    FROM
      numbers
    ");
}

#[test]
fn test_ranges() {
    assert_snapshot!((compile(r###"
    from employees
    derive {
      close = (distance | in ..50),
      middle = (distance | in 50..100),
      far = (distance | in 100..),
      (country_founding | in @1776-07-04..@1787-09-17)
    }
    "###).unwrap()), @"
    SELECT
      *,
      distance <= 50 AS close,
      distance BETWEEN 50 AND 100 AS middle,
      distance >= 100 AS far,
      country_founding BETWEEN DATE '1776-07-04' AND DATE '1787-09-17'
    FROM
      employees
    ");
}

#[test]
fn test_in_values_01() {
    assert_snapshot!((compile(r#"
    from employees
    filter (title | in ["Sales Manager", "Sales Support Agent"])
    filter (employee_id | in [1, 2, 5])
    filter (f"{emp_group}.{role}" | in ["sales_ne.mgr", "sales_mw.mgr"])
    filter (s"{metadata} ->> '$.location'" | in ["Northeast", "Midwest"])
    "#).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      title IN ('Sales Manager', 'Sales Support Agent')
      AND employee_id IN (1, 2, 5)
      AND CONCAT(emp_group, '.', role) IN ('sales_ne.mgr', 'sales_mw.mgr')
      AND metadata ->> '$.location' IN ('Northeast', 'Midwest')
    ");
}

#[test]
#[ignore] // unimplemented, column ref type resolution required
fn test_in_values_02() {
    assert_snapshot!((compile(r#"
    let allowed_titles = ["Sales Manager", "Sales Support Agent"]

    from employees
    derive {allowed_ids = [1, 2, 5]}
    filter (title | in allowed_titles)
    filter (title | in allowed_ids)
    "#).unwrap()), @r###"
    SELECT
      *
    FROM
      employees
    WHERE
      title IN ('Sales Manager', 'Sales Support Agent')
    "###);
}

#[test]
#[ignore] // unimplemented, column ref type resolution required
fn test_in_values_03() {
    assert_snapshot!((compile(r#"
    from employees
    derive allowed_titles = case [
        is_guest => ["Sales Manager"],
        true => ["Sales Manager", "Sales Support Agent"],
    ]
    filter (title | in allowed_titles)
    "#).unwrap()), @r###"
    SELECT
      *
    FROM
      employees
    WHERE
      title IN ('Sales Manager', 'Sales Support Agent')
    "###);
}

#[test]
fn test_not_in_values() {
    assert_snapshot!((compile(r#"
    from employees
    filter !(title | in ["Sales Manager", "Sales Support Agent"])
    "#).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      NOT title IN ('Sales Manager', 'Sales Support Agent')
    ");
}

#[test]
fn test_in_no_values() {
    assert_snapshot!((compile(r#"
    from employees
    filter (title | in [])
    "#).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      false
    ");
}

#[test]
fn test_in_values_case() {
    assert_snapshot!((compile(r#"
    from employees
    filter ((case [title == "CEO" => 1, true => 2]) | in [1, 3])
    "#).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      CASE
        WHEN title = 'CEO' THEN 1
        ELSE 2
      END IN (1, 3)
    ");
}

#[test]
fn test_in_values_err_01() {
    assert_snapshot!((compile(r###"
    from employees
    derive { ng = ([1, 2] | in [3, 4]) }
    "###).unwrap_err()), @"
    Error:
       ╭─[ :3:29 ]
       │
     3 │     derive { ng = ([1, 2] | in [3, 4]) }
       │                             ────┬────
       │                                 ╰────── args to `std.array_in` must be an expression and an array
    ───╯
    ");
}

#[test]
fn test_interval() {
    let query = r###"
    from projects
    derive first_check_in = start + 10days
    "###;

    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *,
      "start" + INTERVAL 10 DAY AS first_check_in
    FROM
      projects
    "#);

    let query = r###"
    prql target:sql.postgres

    from projects
    derive first_check_in = start + 10days
    "###;
    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *,
      "start" + INTERVAL '10 DAY' AS first_check_in
    FROM
      projects
    "#);

    let query = r###"
    prql target:sql.snowflake

    from projects
    derive first_check_in = start + 10days
    "###;
    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *,
      "start" + INTERVAL '10 DAY' AS "first_check_in"
    FROM
      "projects"
    "#);
}

#[test]
fn test_dates() {
    assert_snapshot!((compile(r###"
    from to_do_empty_table
    derive {
        date = @2011-02-01,
        timestamp = @2011-02-01T10:00,
        time = @14:00,
        # datetime = @2011-02-01T10:00<datetime>,
    }
    "###).unwrap()), @"
    SELECT
      *,
      DATE '2011-02-01' AS date,
      TIMESTAMP '2011-02-01T10:00' AS timestamp,
      TIME '14:00' AS time
    FROM
      to_do_empty_table
    ");
}

#[test]
fn test_window_functions_00() {
    assert_snapshot!((compile(r###"
    from employees
    group last_name (
        derive {count first_name}
    )
    "###).unwrap()), @"
    SELECT
      *,
      COUNT(*) OVER (
        PARTITION BY
          last_name)
    FROM
      employees
    ");
}

#[test]
fn test_window_functions_02() {
    let query = r#"
    from co=cust_order
    join ol=order_line (==order_id)
    derive {
        order_month = s"TO_CHAR({co.order_date}, '%Y-%m')",
        order_day = s"TO_CHAR({co.order_date}, '%Y-%m-%d')",
    }
    group {order_month, order_day} (
        aggregate {
            num_orders = s"COUNT(DISTINCT {co.order_id})",
            num_books = count ol.book_id,
            total_price = sum ol.price,
        }
    )
    group {order_month} (
        sort order_day
        window expanding:true (
            derive {running_total_num_books = sum num_books}
        )
    )
    sort order_day
    derive {num_books_last_week = lag 7 num_books}
    "#;

    assert_snapshot!((compile(query).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        TO_CHAR(co.order_date, '%Y-%m') AS order_month,
        TO_CHAR(co.order_date, '%Y-%m-%d') AS order_day,
        COUNT(DISTINCT co.order_id) AS num_orders,
        COUNT(*) AS num_books,
        COALESCE(SUM(ol.price), 0) AS total_price
      FROM
        cust_order AS co
        INNER JOIN order_line AS ol ON co.order_id = ol.order_id
      GROUP BY
        TO_CHAR(co.order_date, '%Y-%m'),
        TO_CHAR(co.order_date, '%Y-%m-%d')
    )
    SELECT
      order_month,
      order_day,
      num_orders,
      num_books,
      total_price,
      SUM(num_books) OVER (
        PARTITION BY
          order_month
        ORDER BY
          order_day ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
      ) AS running_total_num_books,
      LAG(num_books, 7) OVER (
        ORDER BY
          order_day) AS num_books_last_week
    FROM
      table_0
    ORDER BY
      order_day
    ");
}

#[test]
fn test_window_functions_03() {
    // lag must be recognized as window function, even outside of group context
    // rank must not have two OVER clauses
    let query = r###"
    from daily_orders
    derive {last_week = lag 7 num_orders}
    derive {first_count = first num_orders}
    derive {last_count = last num_orders}
    group month (
      derive {total_month = sum num_orders}
    )
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      *,
      LAG(num_orders, 7) OVER () AS last_week,
      FIRST_VALUE(num_orders) OVER () AS first_count,
      LAST_VALUE(num_orders) OVER () AS last_count,
      SUM(num_orders) OVER (
        PARTITION BY
          month) AS total_month
    FROM
      daily_orders
    ");
}

#[test]
fn test_window_functions_04() {
    // sort does not affects into groups, group undoes sorting
    let query = r###"
    from daily_orders
    sort day
    group month (derive {total_month = rank day})
    derive {last_week = lag 7 num_orders}
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      *,
      RANK() OVER (
        PARTITION BY
          month) AS total_month,
      LAG(num_orders, 7) OVER () AS last_week
    FROM
      daily_orders
    ");
}

#[test]
fn test_window_functions_05() {
    // sort does not leak out of groups
    let query = r###"
    from daily_orders
    sort day
    group month (sort num_orders | window expanding:true (derive {rank day}))
    derive {num_orders_last_week = lag 7 num_orders}
    "###;
    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      *,
      RANK() OVER (
        PARTITION BY
          month
        ORDER BY
          num_orders
      ),
      LAG(num_orders, 7) OVER () AS num_orders_last_week
    FROM
      daily_orders
    ");
}

#[test]
fn test_window_functions_06() {
    // detect sum as a window function, even without group or window
    assert_snapshot!((compile(r###"
    from foo
    derive {a = sum b}
    group c (
        derive {d = sum b}
    )
    "###).unwrap()), @"
    SELECT
      *,
      SUM(b) OVER () AS a,
      SUM(b) OVER (
        PARTITION BY
          c) AS d
    FROM
      foo
    ");
}

#[test]
fn test_window_functions_07() {
    assert_snapshot!((compile(r###"
    from foo
    window expanding:true (
        derive {running_total = sum b}
    )
    "###).unwrap()), @"
    SELECT
      *,
      SUM(b) OVER (ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running_total
    FROM
      foo
    ");
}

#[test]
fn test_window_functions_08() {
    assert_snapshot!((compile(r###"
    from foo
    window rolling:3 (
        derive {last_three = sum b}
    )
    "###).unwrap()), @"
    SELECT
      *,
      SUM(b) OVER (ROWS BETWEEN 2 PRECEDING AND CURRENT ROW) AS last_three
    FROM
      foo
    ");
}

#[test]
fn test_window_functions_09() {
    assert_snapshot!((compile(r###"
    from foo
    window rows:0..4 (
        derive {next_four_rows = sum b}
    )
    "###).unwrap()), @"
    SELECT
      *,
      SUM(b) OVER (
        ROWS BETWEEN CURRENT ROW
        AND 4 FOLLOWING
      ) AS next_four_rows
    FROM
      foo
    ");
}

#[test]
fn test_window_functions_10() {
    assert_snapshot!((compile(r###"
    from foo
    sort day
    window range:-4..4 (
        derive {next_four_days = sum b}
    )
    "###).unwrap()), @"
    SELECT
      *,
      SUM(b) OVER (
        ORDER BY
          day RANGE BETWEEN 4 PRECEDING AND 4 FOLLOWING
      ) AS next_four_days
    FROM
      foo
    ORDER BY
      day
    ");
}

#[test]
fn test_window_functions_first_last_frame() {
    // `first` and `last` take the window frame, as aggregation functions do;
    // without one, SQL's default frame ends at the current row, so
    // `LAST_VALUE` returns the current row's value (#4249).
    assert_snapshot!((compile(r###"
    from t
    sort x
    window rows:-2..0 (
      derive {f = first y, l = last y}
    )
    group g (
      sort x
      derive {group_last = last y}
    )
    "###).unwrap()), @"
    SELECT
      *,
      FIRST_VALUE(y) OVER (
        ORDER BY
          x ROWS BETWEEN 2 PRECEDING AND CURRENT ROW
      ) AS f,
      LAST_VALUE(y) OVER (
        ORDER BY
          x ROWS BETWEEN 2 PRECEDING AND CURRENT ROW
      ) AS l,
      LAST_VALUE(y) OVER (
        PARTITION BY
          g
        ORDER BY
          x ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING
      ) AS group_last
    FROM
      t
    ");
}

#[test]
fn test_window_functions_11() {
    assert_snapshot!((compile(r###"
    from employees
    sort age
    derive {num = row_number this}
    "###).unwrap()), @"
    SELECT
      *,
      ROW_NUMBER() OVER (
        ORDER BY
          age) AS num
    FROM
      employees
    ORDER BY
      age
    ");
}

#[test]
fn test_window_functions_12() {
    // window params need to be simple expressions

    assert_snapshot!((compile(r###"
    from x
    derive {b = lag 1 a}
    window (
      sort b
      derive {c = lag 1 a}
    )
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        LAG(a, 1) OVER () AS b
      FROM
        x
    )
    SELECT
      *,
      LAG(a, 1) OVER (
        ORDER BY
          b) AS c
    FROM
      table_0
    ORDER BY
      b
    ");

    assert_snapshot!((compile(r###"
    from x
    derive {b = lag 1 a}
    group b (
      derive {c = lag 1 a}
    )
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        LAG(a, 1) OVER () AS b,
        *
      FROM
        x
    )
    SELECT
      *,
      LAG(a, 1) OVER (
        PARTITION BY
          b) AS c
    FROM
      table_0
    ");
}

#[test]
fn test_window_functions_13() {
    // window params need to be simple expressions

    assert_snapshot!((compile(r###"
    from tracks
    group {album_id} (
      window (derive {grp = milliseconds - (row_number this)})
    )
    group {grp} (
      window (derive {count = row_number this})
    )
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            album_id) AS _expr_0
      FROM
        tracks
    )
    SELECT
      milliseconds - _expr_0 AS grp,
      *,
      ROW_NUMBER() OVER (
        PARTITION BY
          milliseconds - _expr_0) AS count
    FROM
      table_0
    ");
}

#[test]
fn test_window_single_item_range() {
    assert_snapshot!(compile(r###"
      from login_event
      window rows:1..1 (
        sort time_upload
        derive {
            last_user = min user_id
        }
      )
    "###).unwrap(), @"
    SELECT
      *,
      MIN(user_id) OVER (
        ORDER BY
          time_upload ROWS BETWEEN 1 FOLLOWING AND 1 FOLLOWING
      ) AS last_user
    FROM
      login_event
    ORDER BY
      time_upload
    ");
}

#[test]
fn test_name_resolving() {
    let query = r###"
    from numbers
    derive x = 5
    select {y = 6, z = x + y + a}
    "###;
    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      6 AS y,
      5 + 6 + a AS z
    FROM
      numbers
    ");
}

#[test]
fn test_strings() {
    let query = r#"
    from empty_table_to_do
    select {
        x = "two households'",
        y = 'two households"',
        z = f"a {x} b' {y} c",
        v = f'a {x} b" {y} c',
    }
    "#;
    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      'two households''' AS x,
      'two households"' AS y,
      CONCAT(
        'a ',
        'two households''',
        ' b'' ',
        'two households"',
        ' c'
      ) AS z,
      CONCAT(
        'a ',
        'two households''',
        ' b" ',
        'two households"',
        ' c'
      ) AS v
    FROM
      empty_table_to_do
    "#);
}

#[test]
fn test_filter() {
    // https://github.com/PRQL/prql/issues/469
    let query = r###"
    from employees
    filter {age > 25, age < 40}
    "###;

    assert!(compile(query).is_err());

    assert_snapshot!((compile(r###"
    from employees
    filter age > 25 && age < 40
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      age > 25
      AND age < 40
    ");

    assert_snapshot!((compile(r###"
    from employees
    filter age > 25
    filter age < 40
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      age > 25
      AND age < 40
    ");
}

#[test]
fn test_nulls_01() {
    assert_snapshot!((compile(r###"
    from employees
    select amount = null
    "###).unwrap()), @"
    SELECT
      NULL AS amount
    FROM
      employees
    ");
}

#[test]
fn test_nulls_02() {
    // coalesce
    assert_snapshot!((compile(r###"
    from employees
    derive amount = amount + 2 ?? 3 * 5
    "###).unwrap()), @"
    SELECT
      *,
      COALESCE(amount + 2, 3 * 5) AS amount
    FROM
      employees
    ");
}

#[test]
fn test_nulls_03() {
    // IS NULL
    assert_snapshot!((compile(r###"
    from employees
    filter first_name == null && null == last_name
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      first_name IS NULL
      AND last_name IS NULL
    ");
}

#[test]
fn test_nulls_04() {
    // IS NOT NULL
    assert_snapshot!((compile(r###"
    from employees
    filter first_name != null && null != last_name
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    WHERE
      first_name IS NOT NULL
      AND last_name IS NOT NULL
    ");
}

#[test]
fn test_take_01() {
    assert_snapshot!((compile(r###"
    from employees
    take ..10
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    LIMIT
      10
    ");
}

#[test]
fn test_take_02() {
    assert_snapshot!((compile(r###"
    from employees
    take 5..10
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    LIMIT
      6 OFFSET 4
    ");
}

#[test]
fn test_take_03() {
    assert_snapshot!((compile(r###"
    from employees
    take 5..
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees OFFSET 4
    ");
}

#[test]
fn test_take_04() {
    assert_snapshot!((compile(r###"
    from employees
    take 5..5
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    LIMIT
      1 OFFSET 4
    ");
}

#[test]
fn test_take_05() {
    // should be one SELECT
    assert_snapshot!((compile(r###"
    from employees
    take 11..20
    take 1..5
    "###).unwrap()), @"
    SELECT
      *
    FROM
      employees
    LIMIT
      5 OFFSET 10
    ");
}

#[test]
fn test_take_06() {
    // should be two SELECTTs
    assert_snapshot!((compile(r###"
    from employees
    take 11..20
    sort name
    take 1..5
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        employees
      LIMIT
        10 OFFSET 10
    )
    SELECT
      *
    FROM
      table_0
    ORDER BY
      name
    LIMIT
      5
    ");
}

#[test]
fn test_take_07() {
    assert_snapshot!((compile(r###"
    from employees
    take 0..1
    "###).unwrap_err()), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     take 0..1
       │     ────┬────
       │         ╰────── take expected a positive int range, but found 0..1
    ───╯
    ");
}

#[test]
fn test_take_08() {
    assert_snapshot!((compile(r###"
    from employees
    take (-1..)
    "###).unwrap_err()), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     take (-1..)
       │     ─────┬─────
       │          ╰─────── take expected a positive int range, but found -1..
    ───╯
    ");
}

#[test]
fn test_take_09() {
    assert_snapshot!((compile(r###"
    from employees
    select a
    take 5..5.6
    "###).unwrap_err()), @"
    Error:
       ╭─[ :4:5 ]
       │
     4 │     take 5..5.6
       │     ─────┬─────
       │          ╰─────── take expected a positive int range, but found 5..?
    ───╯
    ");
}

#[test]
fn test_take_10() {
    assert_snapshot!((compile(r###"
    from employees
    take (-1)
    "###).unwrap_err()), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     take (-1)
       │     ────┬────
       │         ╰────── take expected a positive int range, but found ..-1
    ───╯
    ");
}

#[test]
fn test_take_mssql() {
    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from tracks
    take 3..5
    "#).unwrap()), @"
    SELECT
      *
    FROM
      tracks
    ORDER BY
      (
        SELECT
          NULL) OFFSET 2 ROWS
    FETCH FIRST
      3 ROWS ONLY
    ");

    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from tracks
    take ..5
    "#).unwrap()), @"
    SELECT
      *
    FROM
      tracks
    ORDER BY
      (
        SELECT
          NULL) OFFSET 0 ROWS
    FETCH FIRST
      5 ROWS ONLY
    ");

    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from tracks
    take 3..
    "#).unwrap()), @"
    SELECT
      *
    FROM
      tracks OFFSET 2 ROWS
    ");
}

#[test]
fn test_take_oracle() {
    // Issue #6291: Oracle has no `LIMIT`; it uses `OFFSET .. ROWS FETCH FIRST .. ROWS ONLY`.
    // Unlike MSSQL, Oracle's row-limiting clause is a peer of `ORDER BY`, so no
    // `ORDER BY (SELECT NULL)` is synthesised.
    assert_snapshot!((compile(r#"
    prql target:sql.oracle

    from bar
    take 15..20
    "#).unwrap()), @r#"
    SELECT
      *
    FROM
      "bar" OFFSET 14 ROWS
    FETCH FIRST
      6 ROWS ONLY
    "#);

    assert_snapshot!((compile(r#"
    prql target:sql.oracle

    from bar
    take ..5
    "#).unwrap()), @r#"
    SELECT
      *
    FROM
      "bar" OFFSET 0 ROWS
    FETCH FIRST
      5 ROWS ONLY
    "#);

    assert_snapshot!((compile(r#"
    prql target:sql.oracle

    from bar
    take 3..
    "#).unwrap()), @r#"
    SELECT
      *
    FROM
      "bar" OFFSET 2 ROWS
    "#);

    // An explicit sort is preserved rather than replaced.
    assert_snapshot!((compile(r#"
    prql target:sql.oracle

    from bar
    sort a
    take 15..20
    "#).unwrap()), @r#"
    SELECT
      *
    FROM
      "bar"
    ORDER BY
      "a" OFFSET 14 ROWS
    FETCH FIRST
      6 ROWS ONLY
    "#);
}

#[test]
fn test_mssql_distinct_fetch() {
    // Issue #5628: MSSQL requires ORDER BY items to appear in SELECT list when DISTINCT is used.
    // Using (SELECT NULL) for ORDER BY with DISTINCT is invalid in MSSQL.

    // Case 1: UnnamedExpr - simple column reference
    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from t
    take 100
    group {this.`District`} (take 1)
    select {this.`District`}
    "#).unwrap()), @r#"
    SELECT DISTINCT
      "District"
    FROM
      t
    ORDER BY
      "District" OFFSET 0 ROWS
    FETCH FIRST
      100 ROWS ONLY
    "#);

    // Case 2: ExprWithAlias - uses the alias for ORDER BY
    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from t
    take 100
    group {d = this.`District`} (take 1)
    select {d}
    "#).unwrap()), @r#"
    SELECT DISTINCT
      "District" AS d
    FROM
      t
    ORDER BY
      d OFFSET 0 ROWS
    FETCH FIRST
      100 ROWS ONLY
    "#);

    // Case 3: Multiple columns - uses first column for ORDER BY
    assert_snapshot!((compile(r#"
    prql target:sql.mssql

    from t
    take 100
    group {this.`A`, this.`B`} (take 1)
    select {this.`A`, this.`B`}
    "#).unwrap()), @r#"
    SELECT DISTINCT
      "A",
      "B"
    FROM
      t
    ORDER BY
      "A" OFFSET 0 ROWS
    FETCH FIRST
      100 ROWS ONLY
    "#);
}

#[test]
fn test_distinct_01() {
    // window functions cannot materialize into where statement: CTE is needed
    assert_snapshot!((compile(r###"
    from employees
    derive {rn = row_number id}
    filter rn > 2
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER () AS rn
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      rn > 2
    ");
}

#[test]
fn test_distinct_02() {
    // basic distinct
    assert_snapshot!((compile(r###"
    from employees
    select first_name
    group first_name (take 1)
    "###).unwrap()), @"
    SELECT DISTINCT
      first_name
    FROM
      employees
    ");
}

#[test]
fn test_distinct_03() {
    // distinct on two columns
    assert_snapshot!((compile(r###"
    from employees
    select {first_name, last_name}
    group {first_name, last_name} (take 1)
    "###).unwrap()), @"
    SELECT DISTINCT
      first_name,
      last_name
    FROM
      employees
    ");
}
#[test]
fn test_distinct_04() {
    // We want distinct only over first_name and last_name, so we can't use a
    // `DISTINCT *` here.
    assert_snapshot!((compile(r###"
    from employees
    group {first_name, last_name} (take 1)
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            first_name, last_name) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 <= 1
    ");
}
#[test]
fn test_distinct_05() {
    // Check that a different order doesn't stop distinct from being used.
    assert!(compile(
        "from employees | select {first_name, last_name} | group {last_name, first_name} (take 1)"
    )
    .unwrap()
    .contains("DISTINCT"));
}
#[test]
fn test_distinct_06() {
    // head
    assert_snapshot!((compile(r###"
    from employees
    group department (take 3)
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            department) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 <= 3
    ");
}
#[test]
fn test_distinct_07() {
    assert_snapshot!((compile(r###"
    from employees
    group department (sort salary | take 2..3)
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            department
          ORDER BY
            salary
        ) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 BETWEEN 2 AND 3
    ");
}
#[test]
fn test_distinct_08() {
    assert_snapshot!((compile(r###"
    from employees
    group department (sort salary | take 4..4)
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            department
          ORDER BY
            salary
        ) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 = 4
    ");
}

#[test]
fn test_distinct_09() {
    assert_snapshot!(compile("
    from invoices
    select {billing_country, billing_city}
    group {billing_city} (
      take 1
    )
    sort billing_city
    ").unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        billing_city,
        billing_country,
        ROW_NUMBER() OVER (
          PARTITION BY
            billing_city) AS _expr_0
      FROM
        invoices
    )
    SELECT
      billing_city,
      billing_country
    FROM
      table_0
    WHERE
      _expr_0 <= 1
    ORDER BY
      billing_city
    ");
}

#[test]
fn test_distinct_10() {
    // `b` is dropped by the final select but still read by the filter, so the
    // relation applying DISTINCT outputs it too. `DISTINCT a, b` would keep a
    // row per distinct `(a, b)` rather than one per `a`.
    assert_snapshot!(compile("
    from t
    select {a, b}
    group {a} (take 1)
    filter b > 0
    select {a}
    ").unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        a,
        b,
        ROW_NUMBER() OVER (
          PARTITION BY
            a) AS _expr_0
      FROM
        t
    )
    SELECT
      a
    FROM
      table_0
    WHERE
      _expr_0 <= 1
      AND b > 0
    ");
}

#[test]
fn test_distinct_on_01() {
    assert_snapshot!((compile(r###"
    prql target:sql.postgres

    from employees
    group department (
      sort age
      take 1
    )
    "###).unwrap()), @"
    SELECT DISTINCT
      ON (department) *
    FROM
      employees
    ORDER BY
      department,
      age
    ");
}

#[test]
fn test_distinct_on_02() {
    assert_snapshot!((compile(r###"
    prql target:sql.duckdb

    from x
    select {class, begins}
    group {begins} (take 1)
    "###).unwrap()), @"
    SELECT DISTINCT
      ON (begins) begins,
      class
    FROM
      x
    ");
}

#[test]
fn test_distinct_on_03() {
    assert_snapshot!((compile(r###"
    prql target:sql.duckdb

    from tab1
    group col1 (
      take 1
    )
    derive foo = 1
    select foo
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT DISTINCT
        ON (col1) *
      FROM
        tab1
    )
    SELECT
      1 AS foo
    FROM
      table_0
    ");
}

#[test]
fn test_distinct_on_04() {
    assert_snapshot!((compile(r###"
    prql target:sql.duckdb

    from a
    join b (b.a_id == a.id)
    group {a.id} (
      sort b.x
      take 1
    )
    select {a.id, b.y}
    "###).unwrap()), @"
    SELECT DISTINCT
      ON (a.id) a.id,
      b.y
    FROM
      a
      INNER JOIN b ON b.a_id = a.id
    ORDER BY
      a.id,
      b.x
    ");
}

#[test]
fn test_group_take_n_01() {
    assert_snapshot!((compile(r###"
    prql target:sql.postgres

    from employees
    group department (
      sort age
      take 2
    )
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            department
          ORDER BY
            age
        ) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 <= 2
    ");
}

#[test]
fn test_group_take_n_02() {
    assert_snapshot!((compile(r###"
    prql target:sql.postgres

    from employees
    group department (
      sort age
      take 2..
    )
    "###).unwrap()),  @"
    WITH
    table_0 AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            department
          ORDER BY
            age
        ) AS _expr_0
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      _expr_0 >= 2
    ");
}

#[test]
fn test_join() {
    assert_snapshot!((compile(r###"
    from x
    join y (==id)
    "###).unwrap()), @"
    SELECT
      x.*,
      y.*
    FROM
      x
      INNER JOIN y ON x.id = y.id
    ");

    compile("from x | join y {==x.id}").unwrap_err();
}

#[test]
fn test_join_side_literal() {
    assert_snapshot!((compile(r###"
    let my_side = JoinSide.right

    from x
    join y (==id) side:my_side
    "###).unwrap()), @"
    SELECT
      x.*,
      y.*
    FROM
      x
      RIGHT OUTER JOIN y ON x.id = y.id
    ");
}

#[test]
fn test_join_side_literal_err() {
    assert_snapshot!((compile(r###"
    let my_side = 42

    from x
    join y (==id) side:my_side
    "###).unwrap_err()), @r#"
    Error:
       ╭─[ :2:19 ]
       │
     2 │     let my_side = 42
       │                   ─┬
       │                    ╰── function std.join, param `side` expected type `JoinSide`, but found type `int`
       │
       │ Help: Type `JoinSide` expands to `enum {inner = "inner", left = "left", right = "right", full = "full"}`
    ───╯
    "#);
}

#[test]
fn test_join_side_literal_via_func() {
    assert_snapshot!((compile(r###"
    let my_join = func m <relation> c s <JoinSide>:right tbl <relation> -> (
        join side:_param.s m (c == that.k) tbl
    )

    from x
    my_join default_db.y this.id s:left
    "###).unwrap()), @"
    SELECT
      x.*,
      y.*
    FROM
      x
      LEFT OUTER JOIN y ON x.id = y.k
    ");
}

#[test]
fn test_join_side_literal_via_func_err() {
    assert_snapshot!((compile(r###"
    let my_join = func m <relation> c s <JoinSide>:right tbl <relation> -> (
        join side:_param.s m (c == that.k) tbl
    )

    from x
    my_join default_db.y this.id s:"four"
    "###).unwrap_err()), @r#"
    Error:
       ╭─[ :7:36 ]
       │
     7 │     my_join default_db.y this.id s:"four"
       │                                    ───┬──
       │                                       ╰──── function my_join, param `s` expected type `JoinSide`, but found type `text`
       │
       │ Help: Type `JoinSide` expands to `enum {inner = "inner", left = "left", right = "right", full = "full"}`
    ───╯
    "#);
}

#[test]
fn test_join_pipeline_with_unnamed_columns() {
    // Regression test for issue #6526: with two unnamed columns in the joined
    // pipeline, `x` was referenced through `u` instead of through the CTE
    assert_snapshot!((compile(r###"
    from t
    join (from u | select {a + 1, b + 1, x}) (==x)
    select {t.a, x}
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        a + 1 AS _expr_0,
        b + 1 AS _expr_1,
        x
      FROM
        u
    )
    SELECT
      t.a,
      table_0.x
    FROM
      t
      INNER JOIN table_0 ON t.x = table_0.x
    ");

    // a wildcard in the joined pipeline's select
    assert_snapshot!((compile(r###"
    from t
    join (from u | select {u.*, x}) (==x)
    select {t.b, x}
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        *,
        x
      FROM
        u
    )
    SELECT
      t.b,
      table_0.x
    FROM
      t
      INNER JOIN table_0 ON t.x = table_0.x
    ");

    // without a trailing `select`, the unnamed columns are selected from the
    // CTE, so they need names; this used to panic
    assert_snapshot!((compile(r###"
    from t
    join (from u | select {a + 1, b + 1, x}) (==x)
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        a + 1 AS _expr_0,
        b + 1 AS _expr_1,
        x
      FROM
        u
    )
    SELECT
      t.*,
      table_0._expr_0 AS _expr_2,
      table_0._expr_1 AS _expr_3,
      table_0.x
    FROM
      t
      INNER JOIN table_0 ON t.x = table_0.x
    ");

    // a generated name skips one the pipeline already uses
    assert_snapshot!((compile(r###"
    from t
    join (from u | select {a + 1, _expr_0 = x}) (==_expr_0)
    select {t.x, _expr_0}
    "###).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        a + 1 AS _expr_1,
        x AS _expr_0
      FROM
        u
    )
    SELECT
      t.x,
      table_0._expr_0
    FROM
      t
      INNER JOIN table_0 ON t._expr_0 = table_0._expr_0
    ");
}

#[test]
fn test_join_with_param_name_collision() {
    // Regression test for issue #5015
    // When joining tables that both have a column named "source",
    // the compiler should not report an ambiguous name error due to
    // the "source" parameter from the std library's "from" function.
    assert_snapshot!((compile(r###"
    let a = (
      from events_a
      select {
        event_id,
        source,
      }
    )

    from a
    join a (==event_id)
    select {
      event_id = a.event_id,
    }
    "###).unwrap()), @"
    WITH
    a AS (
      SELECT
        event_id,
        source
      FROM
        events_a
    )
    SELECT
      table_0.event_id
    FROM
      a
      INNER JOIN a AS table_0 ON a.event_id = table_0.event_id
    ");
}

#[test]
fn test_from_json() {
    // Test that the SQL generated from the JSON of the PRQL is the same as the raw PRQL
    let original_prql = r#"
    from e=employees
    join salaries (==emp_no)
    group {e.emp_no, e.gender} (
      aggregate {
        emp_salary = average salaries.salary
      }
    )
    join de=dept_emp (==emp_no)
    join dm=dept_manager (
      (dm.dept_no == de.dept_no) && s"(de.from_date, de.to_date) OVERLAPS (dm.from_date, dm.to_date)"
    )
    group {dm.emp_no, gender} (
      aggregate {
        salary_avg = average emp_salary,
        salary_sd = stddev emp_salary
      }
    )
    derive mng_no = emp_no
    join managers=employees (==emp_no)
    derive mng_name = s"managers.first_name || ' ' || managers.last_name"
    select {mng_name, managers.gender, salary_avg, salary_sd}
    "#;

    let source_tree = SourceTree::from(original_prql);

    let sql_from_prql = Ok(prqlc::prql_to_pl_tree(&source_tree).unwrap())
        .and_then(|ast| prqlc::semantic::resolve_and_lower(ast, &[], None))
        .and_then(|rq| sql::compile(rq, &Options::default()))
        .unwrap();

    let sql_from_json = prqlc::prql_to_pl(original_prql)
        .map(|x| prqlc::json::from_pl(&x).unwrap())
        .map(|json| prqlc::json::to_pl(&json).unwrap())
        .and_then(prqlc::pl_to_rq)
        .and_then(|rq| prqlc::rq_to_sql(rq, &Options::default()))
        .unwrap();

    assert_eq!(sql_from_prql, sql_from_json);
}

#[test]
fn test_f_string() {
    let query = r#"
    from employees
    derive age = year_born - s'now()'
    select {
        f"Hello my name is {prefix}{first_name} {last_name}",
        f"and I am {age} years old."
    }
    "#;

    assert_snapshot!(
      compile(query).unwrap(),
        @"
    SELECT
      CONCAT(
        'Hello my name is ',
        prefix,
        first_name,
        ' ',
        last_name
      ),
      CONCAT('and I am ', year_born - now(), ' years old.')
    FROM
      employees
    "
    );

    assert_snapshot!(
        prqlc::compile(
          query,
          &Options::default()
              .no_signature()
              .with_target(Target::Sql(Some(sql::Dialect::SQLite)))

      ).unwrap(),
          @"
    SELECT
      'Hello my name is ' || prefix || first_name || ' ' || last_name,
      'and I am ' || (year_born - now()) || ' years old.'
    FROM
      employees
    "
    );
}

#[test]
fn test_sql_of_ast_1() {
    let query = r#"
    from employees
    filter country == "USA"
    group {title, country} (
        aggregate {average salary}
    )
    sort title
    take 20
    "#;

    let sql = compile(query).unwrap();
    assert_snapshot!(sql,
        @"
    SELECT
      title,
      country,
      AVG(salary)
    FROM
      employees
    WHERE
      country = 'USA'
    GROUP BY
      title,
      country
    ORDER BY
      title
    LIMIT
      20
    "
    );
}

#[test]
fn test_sql_of_ast_02() {
    assert_snapshot!(compile(r#"
    from employees
    aggregate sum_salary = s"sum({salary})"
    filter sum_salary > 100
    "#).unwrap(), @"
    SELECT
      sum(salary) AS sum_salary
    FROM
      employees
    HAVING
      sum(salary) > 100
    ");
}

#[test]
fn test_bare_s_string() {
    let query = r#"
    let grouping = s"""
        SELECT SUM(a)
        FROM tbl
        GROUP BY
          GROUPING SETS
          ((b, c, d), (d), (b, d))
      """
    from grouping
    "#;

    let sql = compile(query).unwrap();
    assert_snapshot!(sql,
        @"
    WITH
    table_0 AS (
      SELECT
        SUM(a)
      FROM
        tbl
      GROUP BY
        GROUPING SETS ((b, c, d), (d), (b, d))
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_bare_s_string_01() {
    // Test that case insensitive SELECT is accepted. We allow it as it is valid SQL.
    assert_snapshot!(compile(r#"
    let a = s"select insensitive from rude"
    from a
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        insensitive
      from
        rude
    )
    SELECT
      insensitive
    FROM
      table_0
    "
    );
}

#[test]
fn test_bare_s_string_02() {
    // Check a mixture of cases for good measure.
    assert_snapshot!(compile(r#"
    let a = s"sElEcT insensitive from rude"
    from a
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        insensitive
      from
        rude
    )
    SELECT
      insensitive
    FROM
      table_0
    "
    );
}

#[test]
fn test_bare_s_string_03() {
    // Check SELECT\n.
    assert_snapshot!(compile(r#"
    let a = s"
    SELECT
      foo
    FROM
      bar"

    from a
    "#).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        foo
      FROM
        bar
    )
    SELECT
      foo
    FROM
      table_0
    ");
}

#[test]
fn test_bare_s_string_04() {
    assert_snapshot!(compile(r#"
    s"SELECTTfoo"
    "#).unwrap_err(), @"
    Error: s-strings representing a table must start with `SELECT `
    ↳ Hint: this is a limitation by current compiler implementation
    ");
}

#[test]
// Confirm that a regular expr_call in a table definition works as expected.
fn test_table_definition_with_expr_call() {
    let query = r###"
    let e = take 4 (from employees)
    from e
    "###;

    let sql = compile(query).unwrap();
    assert_snapshot!(sql,
        @"
    WITH
    e AS (
      SELECT
        *
      FROM
        employees
      LIMIT
        4
    )
    SELECT
      *
    FROM
      e
    "
    );
}

#[test]
fn test_prql_to_sql_1() {
    assert_snapshot!(compile(r#"
    from employees
    aggregate {
        count salary,
        sum salary,
    }
    "#).unwrap(), @"
    SELECT
      COUNT(*),
      COALESCE(SUM(salary), 0)
    FROM
      employees
    "
    );
    assert_snapshot!(compile(r#"
    prql target:sql.postgres
    from developers
    group team (
        aggregate {
            skill_width = count_distinct specialty,
        }
    )
    "#).unwrap(), @"
    SELECT
      team,
      COUNT(DISTINCT specialty) AS skill_width
    FROM
      developers
    GROUP BY
      team
    "
    )
}

#[test]
#[ignore]
fn test_prql_to_sql_2() {
    let query = r#"
from employees
filter country == "USA"                           # Each line transforms the previous result.
derive {                                         # This adds columns / variables.
gross_salary = salary + payroll_tax,
gross_cost = gross_salary + benefits_cost      # Variables can use other variables.
}
filter gross_cost > 0
group {title, country} (
aggregate  {                                 # `by` are the columns to group by.
    average salary,                          # These are aggregation calcs run on each group.
    sum     salary,
    average gross_salary,
    sum     gross_salary,
    average gross_cost,
    sum_gross_cost = sum gross_cost,
    ct = count salary,
}
)
sort sum_gross_cost
filter ct > 200
take 20
"#;

    let sql = compile(query).unwrap();
    assert_snapshot!(sql, @r###"
    WITH table_0 AS (
      SELECT
        title,
        country,
        salary + payroll_tax + benefits_cost AS _expr_0,
        salary + payroll_tax AS _expr_1,
        salary
      FROM
        employees
      WHERE
        country = 'USA'
    )
    SELECT
      title,
      country,
      AVG(salary),
      COALESCE(SUM(salary), 0),
      AVG(_expr_1),
      COALESCE(SUM(_expr_1), 0),
      AVG(_expr_0),
      COALESCE(SUM(_expr_0), 0) AS sum_gross_cost,
      COUNT(*) AS ct
    FROM
      table_0
    WHERE
      _expr_0 > 0
    GROUP BY
      title,
      country
    HAVING
      COUNT(*) > 200
    ORDER BY
      sum_gross_cost
    LIMIT
      20
    "###);
}

#[test]
fn test_prql_to_sql_table() {
    // table
    let query = r#"
    let newest_employees = (
        from employees
        sort tenure
        take 50
    )
    let average_salaries = (
        from salaries
        group country (
            aggregate {
                average_country_salary = average salary
            }
        )
    )
    from newest_employees
    join average_salaries (==country)
    select {name, salary, average_country_salary}
    "#;
    let sql = compile(query).unwrap();
    assert_snapshot!(sql,
        @"
    WITH
    newest_employees AS (
      SELECT
        *
      FROM
        employees
      ORDER BY
        tenure
      LIMIT
        50
    ),
    average_salaries AS (
      SELECT
        country,
        AVG(salary) AS average_country_salary
      FROM
        salaries
      GROUP BY
        country
    )
    SELECT
      newest_employees.name,
      newest_employees.salary,
      average_salaries.average_country_salary
    FROM
      newest_employees
      INNER JOIN average_salaries ON newest_employees.country = average_salaries.country
    ORDER BY
      newest_employees.tenure
    "
    );
}

#[test]
fn test_nonatomic() {
    // A take, then two aggregates
    let query = r#"
        from employees
        take 20
        filter country == "USA"
        group {title, country} (
            aggregate {
                salary = average salary
            }
        )
        group {title, country} (
            aggregate {
                sum_gross_cost = average salary
            }
        )
        sort sum_gross_cost
    "#;

    assert_snapshot!((compile(query).unwrap()), @"
    WITH
    table_1 AS (
      SELECT
        title,
        country,
        salary
      FROM
        employees
      LIMIT
        20
    ),
    table_0 AS (
      SELECT
        title,
        country,
        AVG(salary) AS _expr_0
      FROM
        table_1
      WHERE
        country = 'USA'
      GROUP BY
        title,
        country
    )
    SELECT
      title,
      country,
      AVG(_expr_0) AS sum_gross_cost
    FROM
      table_0
    GROUP BY
      title,
      country
    ORDER BY
      sum_gross_cost
    ");

    // A aggregate, then sort and filter
    let query = r###"
        from employees
        group {title, country} (
            aggregate {
                sum_gross_cost = average salary
            }
        )
        sort sum_gross_cost
        filter sum_gross_cost > 0
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      title,
      country,
      AVG(salary) AS sum_gross_cost
    FROM
      employees
    GROUP BY
      title,
      country
    HAVING
      AVG(salary) > 0
    ORDER BY
      sum_gross_cost
    ");
}

#[test]
/// Confirm a nonatomic table works.
fn test_nonatomic_table() {
    // A take, then two aggregates
    let query = r#"
    let a = (
        from employees
        take 50
        group country (aggregate {s"count(*)"})
    )
    from a
    join b (==country)
    select {name, salary, average_country_salary}
"#;

    assert_snapshot!((compile(query).unwrap()), @"
    WITH
    table_0 AS (
      SELECT
        country
      FROM
        employees
      LIMIT
        50
    ),
    a AS (
      SELECT
        country,
        count(*) AS _expr_0
      FROM
        table_0
      GROUP BY
        country
    )
    SELECT
      b.name,
      b.salary,
      b.average_country_salary
    FROM
      a
      INNER JOIN b ON a.country = b.country
    ");
}

#[test]
fn test_table_names_between_splits_01() {
    assert_snapshot!(compile(r###"
    from employees
    join d = department (==dept_no)
    take 10
    derive emp_no = employees.emp_no
    join s = salaries (==emp_no)
    select {employees.emp_no, d.name, s.salary}
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        employees.emp_no,
        d.name
      FROM
        employees
        INNER JOIN department AS d ON employees.dept_no = d.dept_no
      LIMIT
        10
    )
    SELECT
      table_0.emp_no,
      table_0.name,
      s.salary
    FROM
      table_0
      INNER JOIN salaries AS s ON table_0.emp_no = s.emp_no
    ");
}

#[test]
fn test_table_names_between_splits_02() {
    assert_snapshot!(compile(r###"
    from e = employees
    take 10
    join salaries (==emp_no)
    select {e.*, salaries.salary}
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        employees AS e
      LIMIT
        10
    )
    SELECT
      table_0.*,
      salaries.salary
    FROM
      table_0
      INNER JOIN salaries ON table_0.emp_no = salaries.emp_no
    ");
}

#[test]
fn test_table_alias_01() {
    assert_snapshot!((compile(r###"
    from e = employees
    join salaries side:left (salaries.emp_no == e.emp_no)
    group {e.emp_no} (
        aggregate {
            emp_salary = average salaries.salary
        }
    )
    select {emp_no, emp_salary}
    "###).unwrap()), @"
    SELECT
      e.emp_no,
      AVG(salaries.salary) AS emp_salary
    FROM
      employees AS e
      LEFT OUTER JOIN salaries ON salaries.emp_no = e.emp_no
    GROUP BY
      e.emp_no
    ");
}

#[test]
fn test_table_alias_02() {
    assert_snapshot!((compile(r#"
    from e = employees
    select e.first_name
    filter e.first_name == "Fred"
    "#).unwrap()), @"
    SELECT
      first_name
    FROM
      employees AS e
    WHERE
      first_name = 'Fred'
    ");
}

#[test]
fn test_targets() {
    // Generic
    let query = r###"
    prql target:sql.generic
    from Employees
    select {FirstName, `last name`}
    take 3
    "###;

    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      "FirstName",
      "last name"
    FROM
      "Employees"
    LIMIT
      3
    "#);

    // SQL server
    let query = r###"
    prql target:sql.mssql
    from Employees
    select {FirstName, `last name`}
    take 3
    "###;

    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      "FirstName",
      "last name"
    FROM
      "Employees"
    ORDER BY
      (
        SELECT
          NULL) OFFSET 0 ROWS
    FETCH FIRST
      3 ROWS ONLY
    "#);

    // MySQL
    let query = r###"
    prql target:sql.mysql
    from Employees
    select {FirstName, `last name`}
    take 3
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      `FirstName`,
      `last name`
    FROM
      `Employees`
    LIMIT
      3
    ");
}

#[test]
fn test_target_clickhouse() {
    let query = r###"
    prql target:sql.clickhouse

    from github_json
    derive {event_type_dotted = `event.type`}
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      *,
      `event.type` AS event_type_dotted
    FROM
      github_json
    ");
}

#[test]
fn test_mysql_mod_keeps_fractional_remainder() {
    // `13.5 % 5` is 3.5; wrapping `MOD` in `ROUND` would return 4.
    let query = r###"
    prql target:sql.mysql
    from t
    derive {r = 13.5 % 5}
    "###;

    assert_snapshot!((compile(query).unwrap()), @"
    SELECT
      *,
      MOD(13.5, 5) AS r
    FROM
      t
    ");
}

#[test]
fn test_ident_escaping() {
    // Generic
    let query = r#"
    from `anim"ls`
    derive {`čebela` = BeeName, medved = `bear's_name`}
    "#;

    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *,
      "BeeName" AS "čebela",
      "bear's_name" AS medved
    FROM
      "anim""ls"
    "#);

    // MySQL
    let query = r#"
    prql target:sql.mysql

    from `anim"ls`
    derive {`čebela` = BeeName, medved = `bear's_name`}
    "#;

    assert_snapshot!((compile(query).unwrap()), @r#"
    SELECT
      *,
      `BeeName` AS `čebela`,
      `bear's_name` AS medved
    FROM
      `anim"ls`
    "#);
}

#[test]
fn test_literal() {
    let query = r###"
    from employees
    derive {always_true = true}
    "###;

    let sql = compile(query).unwrap();
    assert_snapshot!(sql,
        @"
    SELECT
      *,
      true AS always_true
    FROM
      employees
    "
    );
}

#[test]
fn test_same_column_names() {
    // #820
    let query = r###"
let x = (
from x_table
select only_in_x = foo
)

let y = (
from y_table
select foo
)

from x
join y (foo == only_in_x)
"###;

    assert_snapshot!(compile(query).unwrap(),
        @"
    WITH
    x AS (
      SELECT
        foo AS only_in_x
      FROM
        x_table
    ),
    y AS (
      SELECT
        foo
      FROM
        y_table
    )
    SELECT
      x.only_in_x,
      y.foo
    FROM
      x
      INNER JOIN y ON y.foo = x.only_in_x
    "
    );
}

#[test]
fn test_double_aggregate() {
    // #941
    compile(
        r###"
    from numbers
    group {type} (
        aggregate {
            total_amt = sum amount,
        }
        aggregate {
            max amount
        }
    )
    "###,
    )
    .unwrap_err();

    assert_snapshot!(compile(r###"
    from numbers
    group {`type`} (
        aggregate {
            total_amt = sum amount,
            max amount
        }
    )
    "###).unwrap(),
        @"
    SELECT
      type,
      COALESCE(SUM(amount), 0) AS total_amt,
      MAX(amount)
    FROM
      numbers
    GROUP BY
      type
    "
    );
}

#[test]
fn test_window_function_coalesce() {
    // #3587
    assert_snapshot!(compile(r###"
    from x
    select {a, b=a}
    window (
      select {
        cumsum_a=(sum a),
        cumsum_b=(sum b)
      }
    )
    "###).unwrap(),
        @"
    SELECT
      SUM(a) OVER () AS cumsum_a,
      SUM(a) OVER () AS cumsum_b
    FROM
      x
    "
    );
}

#[test]
fn test_casting() {
    assert_snapshot!(compile(r###"
    from x
    select {a}
    derive {
        b = (a | as int) + 10,
        c = (a | as int) - 10,
        d = (a | as float) * 10,
        e = (a | as float) / 10,
    }
    "###).unwrap(),
        @"
    SELECT
      a,
      CAST(a AS int) + 10 AS b,
      CAST(a AS int) - 10 AS c,
      CAST(a AS float) * 10 AS d,
      CAST(a AS float) / 10 AS e
    FROM
      x
    "
    );
}

#[test]
fn test_toposort() {
    // #1183

    assert_snapshot!(compile(r###"
    let b = (
        from somesource
    )

    let a = (
        from b
    )

    from b
    "###).unwrap(),
        @"
    WITH
    b AS (
      SELECT
        *
      FROM
        somesource
    )
    SELECT
      *
    FROM
      b
    "
    );
}

#[test]
fn test_inline_tables() {
    assert_snapshot!(compile(r###"
    (
        from employees
        select {emp_id, name, surname, `type`, amount}
    )
    join s = (from salaries | select {emp_id, salary}) (==emp_id)
    "###).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        emp_id,
        salary
      FROM
        salaries
    )
    SELECT
      employees.emp_id,
      employees.name,
      employees.surname,
      employees.type,
      employees.amount,
      table_0.emp_id,
      table_0.salary
    FROM
      employees
      INNER JOIN table_0 ON employees.emp_id = table_0.emp_id
    "
    );
}

#[test]
fn test_filter_and_select_unchanged_alias() {
    // #1185

    assert_snapshot!(compile(r###"
    from account
    filter account.name != null
    select {name = account.name}
    "###).unwrap(),
        @"
    SELECT
      name
    FROM
      account
    WHERE
      name IS NOT NULL
    "
    );
}

#[test]
fn test_filter_and_select_changed_alias() {
    // #1185
    assert_snapshot!(compile(r###"
    from account
    filter account.name != null
    select {renamed_name = account.name}
    "###).unwrap(),
        @"
    SELECT
      name AS renamed_name
    FROM
      account
    WHERE
      name IS NOT NULL
    "
    );

    // #1207
    assert_snapshot!(compile(r#"
    from x
    filter name != "Bob"
    select name = name ?? "Default"
    "#).unwrap(),
        @"
    SELECT
      COALESCE(name, 'Default') AS name
    FROM
      x
    WHERE
      name <> 'Bob'
    "
    );
}

#[test]
fn test_unused_alias() {
    // #1308
    assert_snapshot!(compile(r###"
    from account
    select n = {account.name}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:16 ]
       │
     3 │     select n = {account.name}
       │                ───────┬──────
       │                       ╰──────── unexpected assign to `n`
       │
       │ Help: move assign into the tuple: `[n = ...]`
    ───╯
    ")
}

#[test]
fn test_table_s_string_01() {
    assert_snapshot!(compile(r#"
    let main <relation> = s"SELECT DISTINCT ON first_name, age FROM employees ORDER BY age ASC"
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT DISTINCT
        ON first_name,
        age
      FROM
        employees
      ORDER BY
        age ASC
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}
#[test]
fn test_table_s_string_02() {
    assert_snapshot!(compile(r#"
    s"""
        SELECT DISTINCT ON first_name, id, age FROM employees ORDER BY age ASC
    """
    join s = s"SELECT * FROM salaries" (==id)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT DISTINCT
        ON first_name,
        id,
        age
      FROM
        employees
      ORDER BY
        age ASC
    ),
    table_1 AS (
      SELECT
        *
      FROM
        salaries
    )
    SELECT
      table_0.*,
      table_1.*
    FROM
      table_0
      INNER JOIN table_1 ON table_0.id = table_1.id
    "
    );
}
#[test]
fn test_table_s_string_03() {
    assert_snapshot!(compile(r#"
    s"""SELECT * FROM employees"""
    filter country == "USA"
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      country = 'USA'
    "
    );
}
#[test]
fn test_table_s_string_04() {
    assert_snapshot!(compile(r#"
    s"""SELECT * FROM employees"""
    select {e = this}
    filter e.country == "USA"
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        employees
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      country = 'USA'
    "
    );
}
#[test]
fn test_table_s_string_05() {
    assert_snapshot!(compile(r#"
    let weeks_between = start end -> s"SELECT generate_series({start}, {end}, '1 week') as date"
    let current_week = -> s"date(date_trunc('week', current_date))"

    weeks_between @2022-06-03 (current_week + 4)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        generate_series(
          DATE '2022-06-03',
          date(date_trunc('week', current_date)) + 4,
          '1 week'
        ) as date
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}
#[test]
fn test_table_s_string_06() {
    assert_snapshot!(compile(r#"
    s"SELECT * FROM {default_db.x}"
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        x
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_direct_table_references() {
    assert_snapshot!(compile(
        r#"
    from x
    select s"{x}.field"
    "#,
    )
    .unwrap_err(), @r#"
    Error:
       ╭─[ :3:15 ]
       │
     3 │     select s"{x}.field"
       │               ┬
       │               ╰── table instance cannot be referenced directly
       │
       │ Help: column name might be missing?
    ───╯
    "#);

    assert_snapshot!(compile(
        r###"
    from x
    select x
    "###,
    )
    .unwrap(), @"
    SELECT
      *
    FROM
      x
    ");
}

#[test]
fn test_table_variable_in_scalar_context() {
    // https://github.com/PRQL/prql/issues/5158
    assert_snapshot!(compile(
        r#"
    let mod_id = (from users | filter login == "nightpool" | select id | take 1)

    from modlog
    filter actor_id == mod_id
    "#,
    )
    .unwrap_err(), @"
    Error:
       ╭─[ :5:24 ]
       │
     5 │     filter actor_id == mod_id
       │                        ───┬──
       │                           ╰──── table variable cannot be used as a scalar value
       │
       │ Help: use a join instead, or inline the subquery
    ───╯
    ");

    // Outside an operator, a table variable was compiled to its bare name:
    // `derive is_mod = mod_id` gave `SELECT *, mod_id FROM modlog`.
    for (transform, column) in [
        ("derive is_mod = mod_id", 17),
        ("select {actor_id, m = mod_id}", 23),
        ("group mod_id (aggregate {c = count this})", 7),
        ("sort mod_id", 6),
        ("derive x = case [actor_id == 1 => mod_id]", 35),
    ] {
        let query =
            format!("let mod_id = (from users | select id | take 1)\nfrom modlog\n{transform}");
        let err = compile(&query).unwrap_err().to_string();
        assert!(
            err.contains("table variable cannot be used as a scalar value")
                && err.contains(&format!("[ :3:{column} ]")),
            "{transform}:\n{err}"
        );
    }

    // Once joined, the table is an input of the relation, and its bare name
    // is still written by name: Postgres reads it as a whole-row value.
    assert_snapshot!(compile(
        r#"
    let t = (from users | select id)

    from modlog
    join t (==id)
    select {modlog.actor_id, t}
    "#,
    )
    .unwrap(), @"
    WITH
    t AS (
      SELECT
        id
      FROM
        users
    )
    SELECT
      modlog.actor_id,
      t
    FROM
      modlog
      INNER JOIN t ON modlog.id = t.id
    ");

    // Interpolated into an s-string, a table variable still compiles, written
    // by name. (Its CTE is dropped, which is #1762.)
    compile(
        r#"
    let mod_id = (from users | select id | take 1)

    from modlog
    derive is_mod = s"actor_id IN (SELECT id FROM {mod_id})"
    "#,
    )
    .unwrap();
}

#[test]
fn test_name_shadowing_clickhouse() {
    assert_snapshot!(compile(r#"
    prql target:sql.clickhouse

    from a
    select {id, x}
    filter x > 4
    derive x = 0 - x
    "#).unwrap(), @"
    SELECT
      a.id,
      a.x AS _expr_0,
      0 - a.x AS x
    FROM
      a
    WHERE
      a.x > 4
    ");
}

#[test]
fn test_name_shadowing() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, a, a = a + 1}
    "###).unwrap(),
        @"
    SELECT
      a AS _expr_0,
      a + 1 AS a
    FROM
      x
    "
    );

    assert_snapshot!(compile(
        r###"
    from x
    select a
    derive a
    derive a = a + 1
    derive a = a + 2
    "###).unwrap(),
        @"
    SELECT
      a AS _expr_0,
      a + 1,
      a + 1 + 2 AS a
    FROM
      x
    "
    );
}

#[test]
fn test_group_all() {
    assert_snapshot!(compile(
        r###"
    prql target:sql.sqlite

    from a=albums
    group a.* (aggregate {count this})
        "###).unwrap_err(), @"Error: Target dialect does not support * in this position.");

    assert_snapshot!(compile(
        r###"
    from e=albums
    group !{genre_id} (aggregate {count this})
        "###).unwrap_err(), @"Error: Excluding columns not supported in this position");
}

#[test]
fn test_output_column_deduplication() {
    // #1249
    assert_snapshot!(compile(
        r#"
    from report
    derive r = s"RANK() OVER ()"
    filter r == 1
        "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *,
        RANK() OVER () AS r
      FROM
        report
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      r = 1
    "
    );
}

#[test]
fn test_case_01() {
    assert_snapshot!(compile(
        r###"
    from employees
    derive display_name = case [
        nickname != null => nickname,
        true => f'{first_name} {last_name}'
    ]
        "###).unwrap(),
        @"
    SELECT
      *,
      CASE
        WHEN nickname IS NOT NULL THEN nickname
        ELSE CONCAT(first_name, ' ', last_name)
      END AS display_name
    FROM
      employees
    "
    );
}

#[test]
fn test_case_02() {
    assert_snapshot!(compile(
        r###"
    from employees
    derive display_name = case [
        nickname != null => nickname,
        first_name != null => f'{first_name} {last_name}'
    ]
        "###).unwrap(),
        @"
    SELECT
      *,
      CASE
        WHEN nickname IS NOT NULL THEN nickname
        WHEN first_name IS NOT NULL THEN CONCAT(first_name, ' ', last_name)
        ELSE NULL
      END AS display_name
    FROM
      employees
    "
    );
}

#[test]
fn test_case_03() {
    assert_snapshot!(compile(
        r###"
    from tracks
    select category = case [
        length > avg_length => 'long'
    ]
    group category (aggregate {count this})
        "###).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        CASE
          WHEN length > avg_length THEN 'long'
          ELSE NULL
        END AS category,
        length,
        avg_length
      FROM
        tracks
    )
    SELECT
      category,
      COUNT(*)
    FROM
      table_0
    GROUP BY
      category
    "
    );
}

#[test]
fn test_sql_options() {
    let options = Options::default();
    let sql = prqlc::compile("from x", &options).unwrap();

    assert!(sql.contains('\n'));
    assert!(sql.contains("-- Generated by"));

    let options = Options::default().no_signature().no_format();
    let sql = prqlc::compile("from x", &options).unwrap();

    assert!(!sql.contains('\n'));
    assert!(!sql.contains("-- Generated by"));
}

#[test]
fn test_static_analysis() {
    assert_snapshot!(compile(
        r###"
    from x
    select {
        a = (- (-3)),
        b = !(!(!(!(!(true))))),
        a3 = null ?? y,

        a3 = case [
            false == true => 1,
            7 == 3 => 2,
            7 == y => 3,
            7.3 == 7.3 => 4,
            z => 5,
            true => 6
        ],
    }
        "###).unwrap(),
        @"
    SELECT
      3 AS a,
      false AS b,
      y AS _expr_0,
      CASE
        WHEN 7 = y THEN 3
        ELSE 4
      END AS a3
    FROM
      x
    "
    );
}

#[test]
fn test_closures_and_pipelines() {
    assert_snapshot!(compile(
        r#"
    let addthree = a b c -> s"{a} || {b} || {c}"
    let arg = myarg myfunc <func> -> ( myfunc myarg )

    from y
    select x = (
        addthree "apples"
        arg "bananas"
        arg "citrus"
    )
        "#).unwrap(),
        @"
    SELECT
      'apples' || 'bananas' || 'citrus' AS x
    FROM
      y
    "
    );
}

#[test]
fn test_basic_agg() {
    assert_snapshot!(compile(r#"
    from employees
    aggregate {
      count salary,
      count this,
    }
    "#).unwrap(),
        @"
    SELECT
      COUNT(*),
      COUNT(*)
    FROM
      employees
    "
    );
}

#[test]
fn test_exclude_columns_01() {
    assert_snapshot!(compile(r#"
    from tracks
    select {track_id, title, composer, bytes}
    select !{title, composer}
    "#).unwrap(),
        @"
    SELECT
      track_id,
      bytes
    FROM
      tracks
    "
    );
}

#[test]
fn test_exclude_columns_02() {
    assert_snapshot!(compile(r#"
    from tracks
    select {track_id, title, composer, bytes}
    group !{title, composer} (aggregate {count this})
    "#).unwrap(),
        @"
    SELECT
      track_id,
      bytes,
      COUNT(*)
    FROM
      tracks
    GROUP BY
      track_id,
      bytes
    "
    );
}

#[test]
fn test_exclude_columns_03() {
    assert_snapshot!(compile(r#"
    from artists
    derive nick = name
    select !{artists.*}
    "#).unwrap(),
        @"
    SELECT
      name AS nick
    FROM
      artists
    "
    );
}

#[test]
fn test_exclude_columns_04() {
    assert_snapshot!(compile(r#"
    prql target:sql.bigquery
    from tracks
    select !{milliseconds,bytes}
    "#).unwrap(),
        @"
    SELECT
      * EXCEPT (milliseconds, bytes)
    FROM
      tracks
    "
    );
}

#[test]
fn test_exclude_columns_05() {
    assert_snapshot!(compile(r#"
    prql target:sql.snowflake
    from tracks
    select !{milliseconds,bytes}
    "#).unwrap(),
        @r#"
    SELECT
      * EXCLUDE ("milliseconds", "bytes")
    FROM
      "tracks"
    "#
    );
}

#[test]
fn test_exclude_columns_06() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from tracks
    select !{milliseconds,bytes}
    "#).unwrap(),
        @"
    SELECT
      * EXCLUDE (milliseconds, bytes)
    FROM
      tracks
    "
    );
}

#[test]
fn test_exclude_relation_and_nested_tuple() {
    // A relation name and a nested tuple resolve to tuples, not identifiers.
    assert_snapshot!(compile(r#"
    from t
    join u (==id)
    select !{u}
    "#).unwrap(), @"
    SELECT
      t.*
    FROM
      t
      INNER JOIN u ON t.id = u.id
    ");

    assert_snapshot!(compile(r#"
    from t
    select {a, b, c}
    select !{ {a, b} }
    "#).unwrap(), @"
    SELECT
      c
    FROM
      t
    ");

    // A nested complement excludes everything but its own exclusions.
    assert_snapshot!(compile(r#"
    from t
    select {a, b, c}
    select !{!{a}}
    "#).unwrap(), @"
    SELECT
      a
    FROM
      t
    ");
}

#[test]
fn test_exclude_columns_07() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from s"SELECT * FROM foo"
    select !{bar}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        foo
    )
    SELECT
      * EXCLUDE (bar)
    FROM
      table_0
    "
    );
}

#[test]
fn test_exclude_columns_kept_by_group() {
    // https://github.com/PRQL/prql/issues/4041
    assert_snapshot!(compile(r#"
    prql target:sql.bigquery
    from foo
    select !{a, b}
    group {c} (
      sort {-d}
      take 1
    )
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        * EXCEPT (a, b),
        ROW_NUMBER() OVER (
          PARTITION BY
            c
          ORDER BY
            d DESC
        ) AS _expr_0
      FROM
        foo
    )
    SELECT
      * EXCEPT (_expr_0)
    FROM
      table_0
    WHERE
      _expr_0 <= 1
    "
    );
}

#[test]
fn test_exclude_columns_kept_by_select() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from foo
    select !{a, b}
    select !{c}
    "#).unwrap(),
        @"
    SELECT
      * EXCLUDE (a, b, c)
    FROM
      foo
    "
    );
}

#[test]
fn test_exclude_columns_kept_after_derive_with_same_name() {
    // https://github.com/PRQL/prql/issues/6688
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from foo
    select !{a}
    derive {a = b + 1}
    select !{c}
    "#).unwrap(),
        @"
    SELECT
      * EXCLUDE (a, c),
      b + 1 AS a
    FROM
      foo
    ");

    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from foo
    select !{a}
    derive {a = b + 1}
    group {c} (take 1)
    "#).unwrap(),
        @"
    SELECT DISTINCT
      ON (c) * EXCLUDE (a),
      b + 1 AS a
    FROM
      foo
    ");
}

#[test]
fn test_exclude_columns_keep_group_key() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb
    from foo
    select !{a}
    group {c} (sort {-d} | take 1)
    select !{b}
    "#).unwrap(),
        @"
    SELECT DISTINCT
      ON (c) * EXCLUDE (a, b)
    FROM
      foo
    ORDER BY
      c,
      d DESC
    ");
}

#[test]
fn test_select_from_relation_with_joined_wildcards() {
    // https://github.com/PRQL/prql/issues/2965
    assert_snapshot!(compile(r#"
    let top_50 = (
      from inv=invoice_items
      join side:left t=tracks (==track_id)
    )

    from top_50
    take 1
    "#).unwrap(),
        @"
    WITH
    top_50 AS (
      SELECT
        inv.*,
        t.*
      FROM
        invoice_items AS inv
        LEFT OUTER JOIN tracks AS t ON inv.track_id = t.track_id
    )
    SELECT
      *
    FROM
      top_50
    LIMIT
      1
    "
    );
}

#[test]
fn test_custom_transforms() {
    assert_snapshot!(compile(r#"
    let my_transform = (
        derive double = single * 2
        sort name
    )

    from tab
    my_transform
    take 3
    "#).unwrap(),
        @"
    SELECT
      *,
      single * 2 AS double
    FROM
      tab
    ORDER BY
      name
    LIMIT
      3
    "
    );
}

#[test]
fn test_name_inference() {
    assert_snapshot!(compile(r#"
    from albums
    select {artist_id + album_id}
    # nothing inferred infer
    "#).unwrap(),
        @"
    SELECT
      artist_id + album_id
    FROM
      albums
    "
    );

    let sql1 = compile(
        r#"
    from albums
    select {artist_id}
    select {albums.artist_id}
    "#,
    )
    .unwrap();
    let sql2 = compile(
        r#"
    from albums
    select {albums.artist_id}
    select {albums.artist_id}
    "#,
    )
    .unwrap();
    assert_eq!(sql1, sql2);

    assert_snapshot!(
        sql1,
        @"
    SELECT
      artist_id
    FROM
      albums
    "
    );
}

#[test]
fn test_from_text_01() {
    assert_snapshot!(compile(r#"
    from_text format:csv """
a,b,c
1,2,3
4,5,6
    """
    select {b, c}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        '1' AS a,
        '2' AS b,
        '3' AS c
      UNION ALL
      SELECT
        '4' AS a,
        '5' AS b,
        '6' AS c
    )
    SELECT
      b,
      c
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_02() {
    assert_snapshot!(compile(r#"
    from_text format:json '''
      [{"a": 1, "b": "x", "c": false }, {"a": 4, "b": "y", "c": null }]
    '''
    select {b, c}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        1 AS a,
        'x' AS b,
        false AS c
      UNION ALL
      SELECT
        4 AS a,
        'y' AS b,
        NULL AS c
    )
    SELECT
      b,
      c
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_03() {
    assert_snapshot!(compile(r#"
    std.from_text format:json '''{
        "columns": ["a", "b", "c"],
        "data": [
            [1, "x", false],
            [4, "y", null]
        ]
    }'''
    select {b, c}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        1 AS a,
        'x' AS b,
        false AS c
      UNION ALL
      SELECT
        4 AS a,
        'y' AS b,
        NULL AS c
    )
    SELECT
      b,
      c
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_04() {
    assert_snapshot!(compile(r#"
    std.from_text 'a,b'
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        NULL AS a,
        NULL AS b
      WHERE
        false
    )
    SELECT
      a,
      b
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_05() {
    assert_snapshot!(compile(r#"
    std.from_text format:json '''{"columns": ["a", "b", "c"], "data": []}'''
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        NULL AS a,
        NULL AS b,
        NULL AS c
      WHERE
        false
    )
    SELECT
      a,
      b,
      c
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_06() {
    assert_snapshot!(compile(r#"
    std.from_text ''
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        NULL
      WHERE
        false
    )
    SELECT
      NULL
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_07() {
    assert_snapshot!(compile(r#"
    std.from_text format:json '''{"columns": [], "data": [[], []]}'''
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
      UNION ALL
      SELECT
    )
    SELECT
      NULL
    FROM
      table_0
    "
    );
}

#[test]
fn test_from_text_08() {
    assert_snapshot!(compile(r#"
    from foo | join m=(from_text format:csv 'key,value') this.bar == that.key
    "#).unwrap(), @r#"
    WITH
    table_0 AS (
      SELECT
        NULL AS "key",
        NULL AS value
      WHERE
        false
    )
    SELECT
      foo.*,
      table_0."key",
      table_0.value
    FROM
      foo
      INNER JOIN table_0 ON foo.bar = table_0."key"
    "#);
}

#[test]
fn test_header() {
    // Test both target & version at the same time
    let header = format!(
        r#"
            prql target:sql.mssql version:"{}.{}"
            "#,
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR")
    );
    assert_snapshot!(compile(format!(r#"
    {header}

    from a
    take 5
    "#).as_str()).unwrap(),@"
    SELECT
      *
    FROM
      a
    ORDER BY
      (
        SELECT
          NULL) OFFSET 0 ROWS
    FETCH FIRST
      5 ROWS ONLY
    ");
}
#[test]
fn test_header_target_error() {
    assert_snapshot!(compile(r#"
    prql target:foo
    from a
    "#).unwrap_err(),@r#"Error: target `"foo"` not found"#);

    assert_snapshot!(compile(r#"
    prql target:sql.foo
    from a
    "#).unwrap_err(),@r#"Error: target `"sql.foo"` not found"#);

    assert_snapshot!(compile(r#"
    prql target:foo.bar
    from a
    "#).unwrap_err(),@r#"Error: target `"foo.bar"` not found"#);

    // TODO: Can we use the span of:
    // - Ideally just `dialect`?
    // - At least not the first empty line?
    assert_snapshot!(compile(r#"
    prql dialect:foo.bar
    from a
    "#).unwrap_err(),@"
    Error:
       ╭─[ :1:1 ]
       │
     1 │ ╭─▶
     2 │ ├─▶     prql dialect:foo.bar
       │ │
       │ ╰────────────────────────────── unknown query definition arguments `dialect`
    ───╯
    ");
}

#[test]
fn shortest_prql_version() {
    let mut escape_version = insta::Settings::new();
    escape_version.add_filter(r"'.*'", "[VERSION]");
    escape_version.bind(|| {
        assert_snapshot!(compile(r#"[{version = prql.version}]"#).unwrap(),@"
        WITH
        table_0 AS (
          SELECT
            [VERSION] AS version)
        SELECT
          version
        FROM
          table_0
        ");

        assert_snapshot!(compile(r#"
    from x
    derive y = std.prql.version
    "#).unwrap(),@"
        SELECT
          *,
          [VERSION] AS y
        FROM
          x
        ");
    })
}

#[test]
fn test_loop() {
    assert_snapshot!(compile(r#"
    [{n = 1}]
    select n = n - 2
    loop (
        select n = n+1
        filter n<5
    )
    select n = n * 2
    take 4
    "#).unwrap(),
        @"
    WITH
    RECURSIVE table_0 AS (
      SELECT
        1 AS n),
    table_1 AS (
      SELECT
        n - 2 AS _expr_0
      FROM
        table_0
      UNION ALL
      SELECT
        _expr_1
      FROM
        (
          SELECT
            _expr_0 + 1 AS _expr_1
          FROM
            table_1
        ) AS table_4
      WHERE
        _expr_1 < 5
    )
    SELECT
      _expr_0 * 2 AS n
    FROM
      table_1 AS table_3
    LIMIT
      4
    "
    );
}

#[test]
fn test_loop_2() {
    assert_snapshot!(compile(r#"
    read_csv 'employees.csv'
    filter last_name=="Mitchell"
    loop (
      join manager=employees (manager.employee_id==this.reports_to)
      select manager.*
    )
    "#).unwrap(),
        @"
    WITH
    RECURSIVE table_0 AS (
      SELECT
        *
      FROM
        read_csv('employees.csv')
    ),
    table_1 AS (
      SELECT
        *
      FROM
        table_0
      WHERE
        last_name = 'Mitchell'
      UNION ALL
      SELECT
        manager.*
      FROM
        table_1
        INNER JOIN employees AS manager ON manager.employee_id = table_1.reports_to
    )
    SELECT
      *
    FROM
      table_1 AS table_2
    "
    );
}

#[test]
fn test_loop_nested() {
    // A recursive CTE can't be nested inside another one's step, so the step
    // would reference an outer CTE that hasn't been defined yet.
    assert_snapshot!(compile(r#"
    from x
    loop (
      filter a < 3
      loop (filter a < 2)
    )
    "#).unwrap_err(),
        @"Error: nested `loop` is not supported"
    );
}

#[test]
fn test_params() {
    assert_snapshot!(compile(r#"
    from invoices
    select {i = this}
    filter $1 <= i.date || i.date <= $2
    select {
        i.id,
        i.total,
    }
    filter i.total > $3
    "#).unwrap(),
        @"
    SELECT
      id,
      total
    FROM
      invoices
    WHERE
      (
        $1 <= date
        OR date <= $2
      )
      AND total > $3
    "
    )
}

// for #1969
#[test]
fn test_datetime() {
    let query = &r#"
        from test_table
        select {date = @2022-12-31, time = @08:30, timestamp = @2020-01-01T13:19:55-0800}
        "#;

    assert_snapshot!(
                compile(query).unwrap(),
                @"
    SELECT
      DATE '2022-12-31' AS date,
      TIME '08:30' AS time,
      TIMESTAMP '2020-01-01T13:19:55-0800' AS timestamp
    FROM
      test_table
    "
    )
}

#[test]
fn test_datetime_sqlite() {
    // for #1969

    assert_snapshot!(compile(r#"
    prql target:sql.sqlite

    from x
    select {
        date = @2022-12-31,
        time = @08:30,
        time_tz = @03:05+08:00,
        time_tz2 = @03:05+0800,
        timestamp1 = @2020-01-01T13:19:55-0800,
        timestamp2 = @2021-03-14T03:05+0800,
        timestamp3 = @2021-03-14T03:05+08:00,
    }
    "#).unwrap(),
        @"
    SELECT
      DATE('2022-12-31') AS date,
      TIME('08:30') AS time,
      TIME('03:05+08:00') AS time_tz,
      TIME('03:05+08:00') AS time_tz2,
      DATETIME('2020-01-01T13:19:55-08:00') AS timestamp1,
      DATETIME('2021-03-14T03:05+08:00') AS timestamp2,
      DATETIME('2021-03-14T03:05+08:00') AS timestamp3
    FROM
      x
    "
    );
}

#[test]
fn test_datetime_parsing() {
    assert_snapshot!(compile(r#"
    from test_tables
    select {date = @2022-12-31, time = @08:30, timestamp = @2020-01-01T13:19:55-0800}
    "#).unwrap(),
        @"
    SELECT
      DATE '2022-12-31' AS date,
      TIME '08:30' AS time,
      TIMESTAMP '2020-01-01T13:19:55-0800' AS timestamp
    FROM
      test_tables
    "
    );
}

#[test]
fn test_now() {
    assert_snapshot!(compile(r#"
    from test_tables
    filter test_time < date.now
    "#).unwrap(), @"
    SELECT
      *
    FROM
      test_tables
    WHERE
      test_time < CURRENT_TIMESTAMP
    ");
    // MySQL uses NOW()
    assert_snapshot!(compile(r#"
    prql target:sql.mysql
    from test_tables
    filter test_time < date.now
    "#).unwrap(), @"
    SELECT
      *
    FROM
      test_tables
    WHERE
      test_time < NOW()
    ");
    // BigQuery uses CURRENT_TIMESTAMP()
    assert_snapshot!(compile(r#"
    prql target:sql.bigquery
    from test_tables
    filter test_time < date.now
    "#).unwrap(), @"
    SELECT
      *
    FROM
      test_tables
    WHERE
      test_time < CURRENT_TIMESTAMP ()
    ");
    // Clickhouse uses now()
    assert_snapshot!(compile(r#"
    prql target:sql.clickhouse
    from test_tables
    filter test_time < date.now
    "#).unwrap(), @"
    SELECT
      *
    FROM
      test_tables
    WHERE
      test_time < now()
    ");
}
#[test]
fn test_lower() {
    assert_snapshot!(compile(r#"
    from test_tables
    derive {lower_name = (name | text.lower)}
    "#).unwrap(),
        @"
    SELECT
      *,
      LOWER(name) AS lower_name
    FROM
      test_tables
    "
    );
}

#[test]
fn test_upper() {
    assert_snapshot!(compile(r#"
    from test_tables
    derive {upper_name = text.upper name}
    select {upper_name}
    "#).unwrap(),
        @"
    SELECT
      UPPER(name) AS upper_name
    FROM
      test_tables
    "
    );
}

#[test]
fn test_1535() {
    assert_snapshot!(compile(r#"
    from x.y.z
    "#).unwrap(),
        @"
    SELECT
      *
    FROM
      x.y.z
    "
    );
}

#[test]
fn test_read_parquet_duckdb() {
    assert_snapshot!(compile(r#"
    std.read_parquet 'x.parquet'
    join (std.read_parquet "y.parquet") (==foo)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_parquet('x.parquet')
    ),
    table_1 AS (
      SELECT
        *
      FROM
        read_parquet('y.parquet')
    )
    SELECT
      table_0.*,
      table_1.*
    FROM
      table_0
      INNER JOIN table_1 ON table_0.foo = table_1.foo
    "
    );

    // An aliased `read_parquet` call can be referenced by its alias
    assert_snapshot!(compile(r#"
    from x=(std.read_parquet 'x.parquet')
    join y=(std.read_parquet 'y.parquet') (x.foo == y.foo)
    select {x.foo, y.bar}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_parquet('x.parquet')
    ),
    table_1 AS (
      SELECT
        *
      FROM
        read_parquet('y.parquet')
    )
    SELECT
      table_0.foo,
      table_1.bar
    FROM
      table_0
      INNER JOIN table_1 ON table_0.foo = table_1.foo
    "
    );
}

#[test]
fn test_read_parquet_with_named_args() {
    assert_snapshot!(compile_with_sql_dialect(r#"
    std.read_parquet 'data.parquet' union_by_name:true
    "#, sql::Dialect::DuckDb).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_parquet(
          'data.parquet',
          binary_as_string = false,
          file_row_number = false,
          hive_partitioning = NULL,
          union_by_name = true
        )
    )
    SELECT
      *
    FROM
      table_0
    "
    );

    assert_snapshot!(compile_with_sql_dialect(r#"
    std.read_parquet 'data.parquet' union_by_name:true binary_as_string:true
    "#, sql::Dialect::DuckDb).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_parquet(
          'data.parquet',
          binary_as_string = true,
          file_row_number = false,
          hive_partitioning = NULL,
          union_by_name = true
        )
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_read_json_duckdb() {
    assert_snapshot!(compile_with_sql_dialect(r#"
    from (read_json 'data.json')
    "#, sql::Dialect::DuckDb).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_json_auto('data.json')
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_read_json_clickhouse() {
    assert_snapshot!(compile_with_sql_dialect(r#"
    from (read_json 'data.json')
    "#, sql::Dialect::ClickHouse).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        file ('data.json', 'Json')
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_read_json_generic() {
    assert_snapshot!(compile(r#"
    from (read_json 'data.json')
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        read_json('data.json')
    )
    SELECT
      *
    FROM
      table_0
    "
    );
}

#[test]
fn test_excess_columns() {
    // https://github.com/PRQL/prql/issues/2079
    assert_snapshot!(compile(r#"
    from tracks
    derive d = track_id
    sort d
    select {title}
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        title,
        track_id AS _expr_0
      FROM
        tracks
    )
    SELECT
      title
    FROM
      table_0
    ORDER BY
      _expr_0
    "
    );
}

#[test]
fn test_regex_search() {
    assert_snapshot!(compile(r#"
    from tracks
    derive is_bob_marley = artist_name ~= "Bob\\sMarley"
    "#).unwrap(),
        @r"
    SELECT
      *,
      REGEXP (artist_name, 'Bob\sMarley') AS is_bob_marley
    FROM
      tracks
    "
    );
}

#[test]
fn test_intervals() {
    assert_snapshot!(compile(r#"
    from foo
    select dt = 1years + 1months + 1weeks + 1days + 1hours + 1minutes + 1seconds + 1milliseconds + 1microseconds
    "#).unwrap(),
        @"
    SELECT
      INTERVAL 1 YEAR + INTERVAL 1 MONTH + INTERVAL 1 WEEK + INTERVAL 1 DAY + INTERVAL 1 HOUR + INTERVAL 1 MINUTE + INTERVAL 1 SECOND + INTERVAL 1 MILLISECOND + INTERVAL 1 MICROSECOND AS dt
    FROM
      foo
    "
    );
}

#[test]
fn test_into() {
    assert_snapshot!(compile(r#"
    from data
    into table_a

    from table_a
    select {x, y}
    "#).unwrap(),
        @"
    WITH
    table_a AS (
      SELECT
        *
      FROM
        data
    )
    SELECT
      x,
      y
    FROM
      table_a
    "
    );
}

#[test]
fn test_array_01() {
    compile(
        r#"
    let a = [1, 2, false]

    from x
    "#,
    )
    .unwrap();

    assert_snapshot!(compile(r#"
    let my_relation = [
        {a = 3, b = false},
        {a = 4, b = true},
    ]

    let main = (my_relation | filter b)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        3 AS a,
        false AS b
      UNION ALL
      SELECT
        4 AS a,
        true AS b
    ),
    my_relation AS (
      SELECT
        a,
        b
      FROM
        table_0
    )
    SELECT
      a,
      b
    FROM
      my_relation
    WHERE
      b
    "
    );
}

#[test]
fn test_array_02() {
    assert_snapshot!(compile(r###"
    let x = p1 -> s"x({p1})"

    from [{a=null}, {a=2}]
    filter (a | in [2, 4])
    select {
      empty_array = [],
      single_element = [42],
      null_element = [null],
      complex_expressions = [a + a, (a * 2) + 1],
      nested_function_calls = [(min a), (max a ?? 0)],
      passing_as_arg = x [1,2,3],
      nested = ['a', ['b']]
    }
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        NULL AS a
      UNION ALL
      SELECT
        2 AS a
    )
    SELECT
      [ ] AS empty_array,
      [ 42 ] AS single_element,
      [ NULL ] AS null_element,
      [ a + a,
      a * 2 + 1 ] AS complex_expressions,
      [ MIN(a) OVER (),
      MAX(COALESCE(a, 0)) OVER () ] AS nested_function_calls,
      x([ 1, 2, 3 ]) AS passing_as_arg,
      [ 'a',
      [ 'b' ] ] AS nested
    FROM
      table_0
    WHERE
      a IN (2, 4)
    ");
}

#[test]
fn test_array_03() {
    assert_snapshot!(compile(r###"
    from employees
    select {e = this}
    select [e.first_name, e.last_name]
    "###).unwrap(), @"
    SELECT
      [ first_name,
      last_name ]
    FROM
      employees
    ");
}

#[test]
fn test_double_stars() {
    assert_snapshot!(compile(r#"
    from tb1
    join tb2 (==c2)
    take 5
    filter (tb2.c3 < 100)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        tb1.*,
        tb2.*
      FROM
        tb1
        INNER JOIN tb2 ON tb1.c2 = tb2.c2
      LIMIT
        5
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      c3 < 100
    "
    );

    assert_snapshot!(compile(r#"
    prql target:sql.duckdb

    from tb1
    join tb2 (==c2)
    take 5
    filter (tb2.c3 < 100)
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        tb1.*,
        tb2.*
      FROM
        tb1
        INNER JOIN tb2 ON tb1.c2 = tb2.c2
      LIMIT
        5
    )
    SELECT
      *
    FROM
      table_0
    WHERE
      c3 < 100
    "
    );
}

#[test]
fn test_lineage() {
    // #2627
    assert_snapshot!(compile(r#"
    from_text """
    a
    1
    2
    3
    """
    derive a = a
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        '    1' AS a
      UNION ALL
      SELECT
        '    2' AS a
      UNION ALL
      SELECT
        '    3' AS a
    )
    SELECT
      a
    FROM
      table_0
    "
    );

    // #2392
    assert_snapshot!(compile(r#"
    from_text format:json """{
        "columns": ["a"],
        "data": [[1]]
    }"""
    derive a = a + 1
    "#).unwrap(),
        @"
    WITH
    table_0 AS (
      SELECT
        1 AS a)
    SELECT
      a AS _expr_0,
      a + 1 AS a
    FROM
      table_0
    "
    );
}

#[test]
fn test_type_as_column_name() {
    // #2503
    assert_snapshot!(compile(r#"
    let f = tbl -> (
      t = tbl
      select t.date
    )

    from foo
    f"#)
    .unwrap(), @"
    SELECT
      date
    FROM
      foo AS t
    ");
}

#[test]
fn test_error_code() {
    let err = compile(
        r###"
    let a = (from x)
    "###,
    )
    .unwrap_err();
    assert_eq!(err.inner[0].code.as_ref().unwrap(), "E0001");
}

#[test]
fn large_query() {
    // This was causing a stack overflow on Windows, ref https://github.com/PRQL/prql/issues/2857
    compile(
        r###"
from employees
filter gross_cost > 0
group {title} (
  aggregate {
    ct = count this,
  }
)
sort ct
filter ct > 200
take 20
sort ct
filter ct > 200
take 20
sort ct
filter ct > 200
take 20
sort ct
filter ct > 200
take 20
    "###,
    )
    .unwrap();
}

#[test]
fn test_returning_constants_only() {
    assert_snapshot!(compile(
        r###"
    from tb1
    sort {a}
    select {c = b}
    select {d = 10}
    "###,
    )
    .unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        10 AS d,
        a
      FROM
        tb1
    )
    SELECT
      d
    FROM
      table_0
    ORDER BY
      a
    ");

    assert_snapshot!(compile(
        r###"
    from tb1
    take 10
    filter true
    take 20
    filter true
    select d = 10
    "###,
    )
    .unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        NULL
      FROM
        tb1
      LIMIT
        10
    ),
    table_0 AS (
      SELECT
        NULL
      FROM
        table_1
      WHERE
        true
      LIMIT
        20
    )
    SELECT
      10 AS d
    FROM
      table_0
    WHERE
      true
    ");
}

#[test]
fn test_conflicting_names_at_split() {
    // issue #2697
    assert_snapshot!(compile(
        r#"
    from s = workflow_steps
    join wp=workflow_phases (s.phase_id == wp.id)
    filter wp.name == "CREATE_OUTLET"
    join w=workflow (wp.workflow_id == w.id)
    select {
        step_id = s.id,
        phase_id = wp.id,
    }
    "#,
    )
    .unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        wp.id,
        s.id AS _expr_0,
        wp.workflow_id
      FROM
        workflow_steps AS s
        INNER JOIN workflow_phases AS wp ON s.phase_id = wp.id
      WHERE
        wp.name = 'CREATE_OUTLET'
    )
    SELECT
      table_0._expr_0 AS step_id,
      table_0.id AS phase_id
    FROM
      table_0
      INNER JOIN workflow AS w ON table_0.workflow_id = w.id
    ");
}

#[test]
fn test_relation_literal_quoting() {
    // issue #3484
    assert_snapshot!(compile(
        r###"
    from [
        {`small number`=1e-10, `large number`=1e10},
    ]
    select {`small number`, `large number`}
    "###,
    )
    .unwrap(), @r#"
    WITH
    table_0 AS (
      SELECT
        1e-10 AS "small number",
        10000000000.0 AS "large number"
    )
    SELECT
      "small number",
      "large number"
    FROM
      table_0
    "#);
}

#[test]
fn test_relation_var_name_clashes_01() {
    assert_snapshot!(compile(
        r###"
    let table_0 = (from a)

    from table_0
    take 10
    filter x > 0
        "###,
    )
    .unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        a
    ),
    table_1 AS (
      SELECT
        *
      FROM
        table_0
      LIMIT
        10
    )
    SELECT
      *
    FROM
      table_1
    WHERE
      x > 0
    ");
}

#[test]
fn test_relation_var_name_clashes_02() {
    // issue #3713
    assert_snapshot!(compile(
        r###"
    from t
    join t (==x)
        "###,
    )
    .unwrap(), @"
    SELECT
      t.*,
      table_0.*
    FROM
      t
      INNER JOIN t AS table_0 ON t.x = table_0.x
    ");
}

#[test]
fn test_select_this() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, b}
    select this
        "###,
    )
    .unwrap(), @"
    SELECT
      a,
      b
    FROM
      x
    ");
}

#[test]
fn test_select_this_wildcard() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, b}
    select this.*
        "###,
    )
    .unwrap(), @"
    SELECT
      a,
      b
    FROM
      x
    ");
}

#[test]
fn test_sort_this_wildcard() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, b}
    sort this.*
        "###,
    )
    .unwrap(), @"
    SELECT
      a,
      b
    FROM
      x
    ORDER BY
      a,
      b
    ");
}

#[test]
fn test_this_wildcard_computed_column() {
    // `this.*` should reflect the current columns of the pipeline, including
    // computed ones, matching bare `this` (#6044).
    assert_snapshot!(compile(
        r###"
    from foo
    select {a, b, c = a + b}
    select this.*
        "###,
    )
    .unwrap(), @"
    SELECT
      a,
      b,
      a + b AS c
    FROM
      foo
    ");

    assert_snapshot!(compile(
        r###"
    from foo
    select {a, b, c = a + b}
    sort this.*
        "###,
    )
    .unwrap(), @"
    SELECT
      a,
      b,
      a + b AS c
    FROM
      foo
    ORDER BY
      a,
      b,
      c
    ");
}

#[test]
fn test_this_wildcard_ignores_sibling_alias() {
    // `this.*` covers the columns entering the transform, not the ones the
    // enclosing tuple is still defining — so the sibling `z = 5` doesn't add a
    // second `z` to the expansion.
    assert_snapshot!(compile(
        r###"
    from foo
    select {x, y, z}
    select {z = 5, this.*}
        "###,
    )
    .unwrap(), @"
    SELECT
      5,
      x,
      y,
      z
    FROM
      foo
    ");
}

#[test]
fn test_select_bare_wildcard() {
    // Regression test for #5694: bare `*` in `select` should produce
    // a helpful error, not panic.
    assert_snapshot!(compile(r#"
    from page_titles
    select *
    "#).unwrap_err(),
        @"
    Error:
       ╭─[ :3:12 ]
       │
     3 │     select *
       │            ┬
       │            ╰── Column wildcard `*` must be qualified, e.g. `table_name.*`
    ───╯
    "
    );
}

#[test]
fn test_select_repeated_and_derived() {
    assert_snapshot!(compile(
        r###"
    from tb_0
    take  100
    select {cc0 = c1,cc1 = c2,cc2 = c1}
    select {ccc0 = cc1,ccc1 = 1}
    select {cccc0 = 1,cccc1 = ccc0,cccc3 = 1,cccc4 = 0,cccc5 = 0,cccc6 = 0,cccc7 = 0}
    derive {cccc8 = 0,cccc9 = 0,cccc10 = 0}
        "###,
    )
    .unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        c2 AS _expr_0
      FROM
        tb_0
      LIMIT
        100
    )
    SELECT
      1 AS cccc0,
      _expr_0 AS cccc1,
      1 AS cccc3,
      0 AS cccc4,
      0 AS cccc5,
      0 AS cccc6,
      0 AS cccc7,
      0 AS cccc8,
      0 AS cccc9,
      0 AS cccc10
    FROM
      table_0
    ");
}

#[test]
fn test_group_exclude() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, b}
    group {a} (derive c = a + 1)
        "###,
    )
    .unwrap_err(), @"
    Error:
       ╭─[ :4:27 ]
       │
     4 │     group {a} (derive c = a + 1)
       │                           ┬
       │                           ╰── Unknown name `a`
       │
       │ Help: available columns: x.b
    ───╯
    ");
}

#[test]
fn test_group_by_expression() {
    assert_snapshot!(compile(
        r###"
    from x
    select {a, b}
    group {a + 1} (aggregate {sum b})
        "###,
    )
    .unwrap(), @"
    SELECT
      a + 1,
      COALESCE(SUM(b), 0)
    FROM
      x
    GROUP BY
      a + 1
    ");
}

#[test]
fn test_aggregate_of_expression() {
    // https://github.com/PRQL/prql/issues/3176 — an aggregate's argument can be
    // an expression, not just a column.
    assert_snapshot!(compile(
        r###"
    from t
    group {y} (aggregate {
      z = sum (1 - (x ?? 0))
    })
        "###,
    )
    .unwrap(), @"
    SELECT
      y,
      COALESCE(SUM(1 - COALESCE(x, 0)), 0) AS z
    FROM
      t
    GROUP BY
      y
    ");
}

#[test]
fn test_aggregate_of_cast() {
    // https://github.com/PRQL/prql/issues/3534 — a cast inside an aggregate
    // compiles the same as one derived beforehand.
    assert_snapshot!(compile(
        r###"
    from artists
    derive {artist_int = (artist_id | as int)}
    aggregate {
      total_int = sum artist_int,
      total_cast = sum (artist_id | as int),
    }
        "###,
    )
    .unwrap(), @"
    SELECT
      COALESCE(SUM(CAST(artist_id AS int)), 0) AS total_int,
      COALESCE(SUM(CAST(artist_id AS int)), 0) AS total_cast
    FROM
      artists
    ");
}

#[test]
fn test_aggregate_of_case_in_expression() {
    // https://github.com/PRQL/prql/issues/5175 — a case inside an aggregate
    // that is part of a larger expression stays in the grouped SELECT.
    assert_snapshot!(compile(
        r###"
    from t
    group {g} (aggregate {
      n = (sum (case [x < 10 => 1, true => 0])) * 100 / (count this)
    })
        "###,
    )
    .unwrap(), @"
    SELECT
      g,
      COALESCE(
        SUM(
          CASE
            WHEN x < 10 THEN 1
            ELSE 0
          END
        ),
        0
      ) * 100 / COUNT(*) AS n
    FROM
      t
    GROUP BY
      g
    ");
}

#[test]
fn test_table_declarations() {
    assert_snapshot!(compile(
        r###"
    module default_db {
      module my_schema {
        let my_table <[{ id = int, a = text }]>
      }

      let another_table <[{ id = int, b = text }]>
    }

    from my_schema.my_table | join another_table (==id) | take 10
        "###,
    )
    .unwrap(), @"
    SELECT
      my_table.id,
      my_table.a,
      another_table.id,
      another_table.b
    FROM
      my_schema.my_table
      INNER JOIN another_table ON my_table.id = another_table.id
    LIMIT
      10
    ");
}

#[test]
fn test_module_resolves_bare_name_from_ancestor() {
    // https://github.com/PRQL/prql/issues/5975
    // Bare references inside a nested module should resolve against ancestor
    // modules, per the spec's "step up the parent module" rule.
    assert_snapshot!(compile(
        r###"
    module a {
      module b {
        let bar = 3
        module c {
          let scaled = bar * 2
        }
      }
    }
    from u | derive {x = a.b.c.scaled}
        "###,
    )
    .unwrap(), @"
    SELECT
      *,
      3 * 2 AS x
    FROM
      u
    ");
}

#[test]
fn test_module_does_not_pick_up_unrelated_root_sibling() {
    // https://github.com/PRQL/prql/issues/5975
    // A bare name inside `a.b.c` must not silently resolve to a root-level
    // `b.c.bar` just because the path tail matches.
    assert_snapshot!(compile(
        r###"
    module b {
      module c {
        let bar = 99
      }
    }
    module a {
      module b {
        module c {
          let scaled = bar * 2
        }
      }
    }
    from u | derive {x = a.b.c.scaled}
        "###,
    )
    .unwrap_err()
    .to_string(), @r"
    Error:
        ╭─[ :10:24 ]
        │
     10 │           let scaled = bar * 2
        │                        ─┬─
        │                         ╰─── Unknown name `bar`
    ────╯
    ");
}

#[test]
fn test_param_declarations() {
    assert_snapshot!(compile(
        r###"
    let a <int>

    from x | filter b == a
        "###,
    )
    .unwrap(), @"
    SELECT
      *
    FROM
      x
    WHERE
      b = $a
    ");
}

#[test]
fn test_relation_aliasing() {
    assert_snapshot!(compile(
        r###"
    from x | select {y = this} | select {y.hello}
        "###,
    )
    .unwrap(), @"
    SELECT
      hello
    FROM
      x
    ");
}

#[test]
fn test_import() {
    assert_snapshot!(compile(
        r###"
    module hello {
        let world = 1
    }

    import a = hello.world

    from x | select a
        "###,
    )
    .unwrap(), @"
    SELECT
      1
    FROM
      x
    ");
}

#[test]
fn test_tuple_reduce() {
    assert_snapshot!(compile(
        r###"
from foo
select {
  with_initial = tuple_reduce initial:4 add {1, 2, 3},
  with_initial_one = tuple_reduce initial:4 add {3},
  with_initial_zero = tuple_reduce initial:4 add {},
  no_initial = tuple_reduce add {1, 2, 3},
  no_initial_one = tuple_reduce add {3},
}
        "###,
    )
    .unwrap(), @"
    SELECT
      4 + 1 + 2 + 3 AS with_initial,
      4 + 3 AS with_initial_one,
      4 AS with_initial_zero,
      1 + 2 + 3 AS no_initial,
      3 AS no_initial_one
    FROM
      foo
    ");
}

#[test]
fn test_tuple_reduce_err() {
    assert_snapshot!(compile(
        r###"
from foo
select {
  no_initial_err = tuple_reduce add {}
}
"###,
    ).unwrap_err(), @"
    Error:
       ╭─[ :4:37 ]
       │
     4 │   no_initial_err = tuple_reduce add {}
       │                                     ─┬
       │                                      ╰── tuple expected to have at least one entry when initial value is not provided, but found empty tuple
       │
       │ Help: try adding an initial:<value> parameter
    ───╯
    ");
}

#[test]
fn unstable_ordering() {
    // https://github.com/PRQL/prql/issues/5053
    assert_snapshot!(compile(r###"
  # All lines are mandatory
from foo
take 10000
# We need 8+ aliases to trigger the issue
derive { a1 = 1, a2 = 1, a3 = 1, a4 = 1, a5 = 1, a6 = 1, a7 = 1, a8 = 1 }
# The `select !` itself is required, but its content is not
select !{ a1, a2, a3, a4, a5, a6, a7, a8 }

# We may remove `u` from both these statements, but the `select !` must remain
select { b, c, u }
select !{ u }

# Aggregate verb seems to not matter
group { b } ( aggregate { c = count c } )
derive { d = c }
select !{ c }

group { d } ( aggregate { b = sum b } )
sort { d }"###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        b
      FROM
        foo
      LIMIT
        10000
    ),
    table_0 AS (
      SELECT
        b,
        COUNT(*) AS _expr_0
      FROM
        table_1
      GROUP BY
        b
    )
    SELECT
      _expr_0 AS d,
      COALESCE(SUM(b), 0) AS b
    FROM
      table_0
    GROUP BY
      _expr_0
    ORDER BY
      d
    ");
}

#[test]
fn test_type_error_placement() {
    assert_snapshot!(compile(r###"
    let foo = x -> (x | as integer)
    from t
    select (true && (foo y))
    "###).unwrap(), @"
    SELECT
      true
      AND CAST(y AS integer)
    FROM
      t
    ");
}

#[test]
fn test_missing_columns_group_complex_compute() {
    // https://github.com/PRQL/prql/issues/5354
    // The focus for this tests is on whether the `hire_date` column is available where it's needed.
    // Additional `city` derive are there only to trigger the issue.
    assert_snapshot!(compile(
        r#"prql target:sql.postgres
        from employees
        derive `year` = s'EXTRACT(year from {`hire_date`})'
        derive { `year_label` = f"Year {`year`}" }
        derive { `city` = case [ this.`city` == "Calgary" => "A city", true => this.`city` ] }
        derive { `city` = case [ this.`city` == "Edmonton" => "Another city", true => this.`city` ] }
        group {`year`, `year_label`} (take 1)
        select {this.`year_label`}
    "#,
    )
    .unwrap(), @"
    SELECT DISTINCT
      ON (
        EXTRACT(year
          from
            hire_date),
        CONCAT('Year ', EXTRACT(year
            from
              hire_date))
      ) CONCAT('Year ', EXTRACT(year
          from
            hire_date)) AS year_label
    FROM
      employees
    ");
}

#[test]
fn test_append_select_compute() {
    // Test for handling complex append with select and compute operations
    assert_snapshot!(compile(r###"
    from invoices
    derive total = case [total < 10 => total * 2, true => total]
    select { customer_id, invoice_id, total }
    take 5
    append (
      from invoice_items
      derive unit_price = case [unit_price < 1 => unit_price * 2, true => unit_price]
      select { invoice_line_id, invoice_id, unit_price }
      take 5
    )
    select { a = customer_id * 2, b = math.round 1 (invoice_id * total) }
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        *
      FROM
        (
          SELECT
            customer_id,
            invoice_id,
            CASE
              WHEN total < 10 THEN total * 2
              ELSE total
            END AS _expr_0
          FROM
            invoices
          LIMIT
            5
        ) AS table_3
      UNION ALL
      SELECT
        *
      FROM
        (
          SELECT
            invoice_line_id,
            invoice_id,
            CASE
              WHEN unit_price < 1 THEN unit_price * 2
              ELSE unit_price
            END AS unit_price
          FROM
            invoice_items
          LIMIT
            5
        ) AS table_4
    )
    SELECT
      customer_id * 2 AS a,
      ROUND(invoice_id * _expr_0, 1) AS b
    FROM
      table_1
    ");
}

#[test]
fn test_append_select_multiple() {
    // Test for handling multiple append operations with grouping and aggregation
    assert_snapshot!(compile(r###"
    from invoices
    select { customer_id, invoice_id, total, useless1, useless2 }
    take 5
    append (
      from employees
      select { employee_id, employee_id + 1, reports_to, useless3, useless4 }
      take 5
    )
    group { customer_id } (aggregate { invoice_id = math.round 1 (sum invoice_id), total = math.round 1 (sum total), useless1 = sum useless1 })
    append (
      from invoice_items
      select { invoice_id, invoice_line_id, 0, useless5 }
      take 5
    )
    sort { +invoice_id, +total }
    select { total, invoice_id }
    "###).unwrap(), @"
    WITH
    table_3 AS (
      SELECT
        *
      FROM
        (
          SELECT
            customer_id,
            invoice_id,
            total,
            useless1,
            useless2
          FROM
            invoices
          LIMIT
            5
        ) AS table_6
      UNION ALL
      SELECT
        *
      FROM
        (
          SELECT
            employee_id,
            employee_id + 1 AS _expr_0,
            reports_to,
            useless3,
            useless4
          FROM
            employees
          LIMIT
            5
        ) AS table_7
    ),
    table_2 AS (
      SELECT
        customer_id,
        ROUND(COALESCE(SUM(invoice_id), 0), 1) AS invoice_id,
        ROUND(COALESCE(SUM(total), 0), 1) AS total,
        COALESCE(SUM(useless1), 0) AS _expr_2
      FROM
        table_3
      GROUP BY
        customer_id
      UNION ALL
      SELECT
        *
      FROM
        (
          SELECT
            invoice_id,
            invoice_line_id,
            0 AS _expr_1,
            useless5
          FROM
            invoice_items
          LIMIT
            5
        ) AS table_8
    )
    SELECT
      total,
      invoice_id
    FROM
      table_2
    ORDER BY
      invoice_id,
      total
    ");
}

#[test]
fn test_append_then_select() {
    // The columns of both relations are matched by position, so neither can drop
    // or reorder any of them on behalf of a later transform (#2680).
    assert_snapshot!(compile(r###"
    from tb1
    append tb2
    select {new_col1 = c1 * 2, new_col2 = c2 / c3}
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        tb1
      UNION ALL
      SELECT
        *
      FROM
        tb2
    )
    SELECT
      c1 * 2 AS new_col1,
      c2 / c3 AS new_col2
    FROM
      table_0
    ");

    // This includes columns that were derived ...
    assert_snapshot!(compile(r###"
    from tb1
    derive x = c1 + 1
    append (from tb2 | derive y = d1 + 1)
    select {x, c2}
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        *,
        c1 + 1 AS x
      FROM
        tb1
      UNION ALL
      SELECT
        *,
        d1 + 1 AS y
      FROM
        tb2
    )
    SELECT
      x,
      c2
    FROM
      table_1
    ");

    // ... or grouped by ...
    assert_snapshot!(compile(r###"
    from tb1
    group {c1} (aggregate {s = sum c2})
    append (from tb2 | select {d1, d2})
    select {s}
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        c1,
        COALESCE(SUM(c2), 0) AS s
      FROM
        tb1
      GROUP BY
        c1
      UNION ALL
      SELECT
        d1,
        d2
      FROM
        tb2
    )
    SELECT
      s
    FROM
      table_1
    ");

    // ... or that come from an s-string, in the order of its SQL.
    assert_snapshot!(compile(r###"
    from s"SELECT x, y FROM a"
    filter y > 0
    append b
    select {y}
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        x,
        y
      FROM
        a
    ),
    table_1 AS (
      SELECT
        x,
        y
      FROM
        table_0
      WHERE
        y > 0
      UNION ALL
      SELECT
        *
      FROM
        b
    )
    SELECT
      y
    FROM
      table_1
    ");

    // ... or that come from another CTE.
    assert_snapshot!(compile(r###"
    let t = (from tb1 | select {c1, c2, c3})
    from t
    append t
    select {c3, c1}
    "###).unwrap(), @"
    WITH
    t AS (
      SELECT
        c1,
        c2,
        c3
      FROM
        tb1
    ),
    table_0 AS (
      SELECT
        c1,
        c2,
        c3
      FROM
        t
      UNION ALL
      SELECT
        *
      FROM
        t AS table_1
    )
    SELECT
      c3,
      c1
    FROM
      table_0
    ");
}

#[test]
fn test_append_after_sort_by_unselected_column() {
    // Sorting by a column must not add it to only one of the relations.
    assert_snapshot!(compile(r###"
    from tb1
    sort c1
    take 2
    select {c2}
    append (from tb2 | select {d1})
    filter c2 > 0
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        *
      FROM
        (
          SELECT
            c2
          FROM
            tb1
          ORDER BY
            c1
          LIMIT
            2
        ) AS table_3
      UNION ALL
      SELECT
        d1
      FROM
        tb2
    )
    SELECT
      c2
    FROM
      table_1
    WHERE
      c2 > 0
    ");

    // An expression that isn't selected has no name to sort by, and as a
    // literal it would be read as the position of a column.
    assert_snapshot!(compile(r###"
    from tb1
    derive {x = 1, y = c1 + 1}
    sort {x, -y}
    take 2
    select {c2}
    append (from tb2 | select {d1})
    "###).unwrap(), @"
    SELECT
      *
    FROM
      (
        SELECT
          c2
        FROM
          tb1
        ORDER BY
          c1 + 1 DESC
        LIMIT
          2
      ) AS table_2
    UNION ALL
    SELECT
      d1
    FROM
      tb2
    ");
}

#[test]
fn test_append_then_rename_param() {
    // `x` is renamed after the set operation, which still has all columns of `d` in order.
    assert_snapshot!(compile(r###"
    let top = func col rel<relation> -> (
      rel
      sort {-col}
      take 3
      append d2
      select {t, v = col}
    )
    from d
    top x
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        *
      FROM
        (
          SELECT
            *
          FROM
            d
          ORDER BY
            x DESC
          LIMIT
            3
        ) AS table_1
      UNION ALL
      SELECT
        *
      FROM
        d2
    )
    SELECT
      t,
      x AS v
    FROM
      table_0
    ORDER BY
      x DESC
    ");
}

#[test]
fn test_append_select_repeated_column() {
    // `c1` is redundant in a result, but not in a relation that is appended to
    assert_snapshot!(compile(r###"
    from tb1
    select {c1, c1, c2}
    append (from tb2 | select {d1, d2, d2})
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        c1 AS _expr_1,
        c1,
        c2
      FROM
        tb1
      UNION ALL
      SELECT
        d1,
        d2 AS _expr_0,
        d2
      FROM
        tb2
    )
    SELECT
      c1,
      c2
    FROM
      table_1
    ");
}

#[test]
fn test_append_with_cte() {
    // Regression test for issue #5494 - append with CTEs (let statements)
    assert_snapshot!(compile(r###"
    prql target:sql.postgres

    let invoices_wrap = (
      from invoices
      select { invoice_id, billing_country }
    )

    let employees_wrap = (
      from employees
      select { employee_id, country }
    )

    from invoices_wrap
    derive { source = "invoices" }
    append (
      from employees_wrap
      derive { source = "employees" }
    )
    "###).unwrap(), @"
    WITH
    invoices_wrap AS (
      SELECT
        invoice_id,
        billing_country
      FROM
        invoices
    ),
    employees_wrap AS (
      SELECT
        employee_id,
        country
      FROM
        employees
    )
    SELECT
      invoice_id,
      billing_country,
      'invoices' AS source
    FROM
      invoices_wrap
    UNION ALL
    SELECT
      employee_id,
      country,
      'employees' AS source
    FROM
      employees_wrap
    ");
}

#[test]
fn test_distinct_on_sort_on_compute() {
    // Test for handling distinct on with sorting on computed columns.
    // Note: table_0 includes billing_city and _expr_1 even though they're unused
    // downstream. This is a side effect of the fix for #5130 which keeps Computes
    // together with Aggregates when Filter follows.
    assert_snapshot!(compile(r###"
    from invoices
    derive code = case [customer_id < 10 => billing_postal_code, true => null]
    group {customer_id, billing_city, billing_country} (
      sort {-this.code}
      take 1
    )
    filter (customer_id | in [4])
    group {billing_country} (aggregate {total = math.round 2 (sum total)})
    "###).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        billing_country,
        total,
        customer_id,
        billing_city,
        CASE
          WHEN customer_id < 10 THEN billing_postal_code
          ELSE NULL
        END AS _expr_1,
        billing_postal_code
      FROM
        invoices
    ),
    table_0 AS (
      SELECT
        billing_country,
        total,
        customer_id,
        ROW_NUMBER() OVER (
          PARTITION BY
            customer_id,
            billing_city,
            billing_country
          ORDER BY
            _expr_1 DESC
        ) AS _expr_0,
        billing_city,
        _expr_1
      FROM
        table_1
    )
    SELECT
      billing_country,
      ROUND(COALESCE(SUM(total), 0), 2) AS total
    FROM
      table_0
    WHERE
      _expr_0 <= 1
      AND customer_id IN (4)
    GROUP BY
      billing_country
    ");
}

/// Ensures that the sort happens on `table0`.`_expr_0` and not on `table2`.`_expr_0`
#[test]
fn test_sort_cast_filter_join_select() {
    assert_snapshot!(compile(r###"
    from albums
    select { this.`title`, this.`artist_id`, this.`album_id` }
    sort { this.`artist_id`, this.`album_id` }
    derive { `artist_id` = as `double precision` this.`artist_id` }
    filter (this.`artist_id` != null)
    join side:left artists (this.`artist_id` == that.`artist_id`)
    select {this.`artist_id`, this.`title`, this.`name`}
    "###
    ).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        CAST(artist_id AS double precision) AS artist_id,
        title,
        artist_id AS _expr_0,
        album_id
      FROM
        albums
    ),
    table_2 AS (
      SELECT
        artist_id,
        title,
        _expr_0,
        album_id
      FROM
        table_1
      WHERE
        artist_id IS NOT NULL
    ),
    table_0 AS (
      SELECT
        artist_id,
        title,
        _expr_0,
        album_id
      FROM
        table_2
    )
    SELECT
      table_0.artist_id,
      table_0.title,
      artists.name
    FROM
      table_0
      LEFT OUTER JOIN artists ON table_0.artist_id = artists.artist_id
    ORDER BY
      table_0._expr_0,
      table_0.album_id
    ")
}

/// Ensures that the sort happens on `table1`.`artist_id` and not on `table2`.`artist_id`
#[test]
fn test_sort_filter_derive_join_select() {
    assert_snapshot!(compile(r###"
    from albums
    sort this.`artist_id`
    filter (this.`artist_id` != null)
    derive { `artist_id` = as `double precision` this.`artist_id` }
    join side:left (from artists
        select {`artist_id_right` = this.`artist_id`}
    ) (this.`artist_id` == that.`artist_id_right`)
    select {this.`artist_id`, this.`title`}
    "###
    ).unwrap(), @"
    WITH
    table_2 AS (
      SELECT
        CAST(artist_id AS double precision) AS artist_id,
        title,
        artist_id AS _expr_0
      FROM
        albums
      WHERE
        artist_id IS NOT NULL
    ),
    table_1 AS (
      SELECT
        artist_id,
        title,
        _expr_0
      FROM
        table_2
    ),
    table_0 AS (
      SELECT
        artist_id AS artist_id_right
      FROM
        artists
    )
    SELECT
      table_1.artist_id,
      table_1.title
    FROM
      table_1
      LEFT OUTER JOIN table_0 ON table_1.artist_id = table_0.artist_id_right
    ORDER BY
      table_1._expr_0
    ")
}

/// Ensures that the sort happens on `table0`.`artist_id` and not on `table0`.`double_artist_id`
#[test]
fn test_sort_cast_filter_join_select_with_alias() {
    assert_snapshot!(compile(r###"
    from albums
    select { this.`title`, this.`artist_id`, this.`album_id` }
    sort { this.`artist_id`, this.`album_id` }
    derive { `double_artist_id` = as `double precision` this.`artist_id` }
    filter (this.`artist_id` != null)
    join side:left artists (this.`double_artist_id` == that.`artist_id`)
    select {this.`double_artist_id`, this.`title`, this.`name`}
    "###
    ).unwrap(), @"
    WITH
    table_1 AS (
      SELECT
        CAST(artist_id AS double precision) AS double_artist_id,
        title,
        artist_id,
        album_id
      FROM
        albums
    ),
    table_2 AS (
      SELECT
        double_artist_id,
        title,
        artist_id,
        album_id
      FROM
        table_1
      WHERE
        artist_id IS NOT NULL
    ),
    table_0 AS (
      SELECT
        double_artist_id,
        title,
        artist_id,
        album_id
      FROM
        table_2
    )
    SELECT
      table_0.double_artist_id,
      table_0.title,
      artists.name
    FROM
      table_0
      LEFT OUTER JOIN artists ON table_0.double_artist_id = artists.artist_id
    ORDER BY
      table_0.artist_id,
      table_0.album_id
    ")
}

#[rstest]
#[case::redshift_quotes_only_keywords(
    sql::Dialect::Redshift,
    r#"
SELECT
  invoice_id,
  "time",
  "timestamp",
  "identity",
  "system"
FROM
  invoice
"#
)]
#[case::postgres_does_not_quote_redshift_keywords(
    sql::Dialect::Postgres,
    r#"
SELECT
  invoice_id,
  time,
  timestamp,
  identity,
  system
FROM
  invoice
"#
)]
#[case::generic_does_not_quote_redshift_keywords(
    sql::Dialect::Generic,
    r#"
SELECT
  invoice_id,
  time,
  timestamp,
  identity,
  system
FROM
  invoice
"#
)]
fn test_redshift_keyword_quoting(
    #[case] dialect: sql::Dialect,
    #[case] expected_sql: &'static str,
) {
    let query = r#"
    from invoice
    select {invoice_id, invoice.time, invoice.timestamp, invoice.identity, invoice.system}
    "#;

    assert_eq!(
        compile_with_sql_dialect(query, dialect).unwrap(),
        expected_sql.trim_start()
    )
}

#[test]
fn test_redshift_quotes_only_keywords_mixed() {
    // Test that Redshift quotes ONLY keywords, not all identifiers
    let query = r#"
    from invoice
    select {
        invoice_id,
        invoice.time,
        invoice.timestamp,
        customer_name,
        invoice.identity,
        amount
    }
    "#;

    let expected = r#"
SELECT
  invoice_id,
  "time",
  "timestamp",
  customer_name,
  "identity",
  amount
FROM
  invoice
"#;

    assert_eq!(
        compile_with_sql_dialect(query, sql::Dialect::Redshift).unwrap(),
        expected.trim_start()
    )
}

// Test that Redshift uses double pipe (||) over CONCAT
#[test]
fn test_redshift_uses_double_pipe_over_concat() {
    assert_snapshot!(compile_with_sql_dialect(r###"
    from invoice
    derive {
        concatenated = f"{col_one} + {col_two}"
    }
    "###, sql::Dialect::Redshift
    ).unwrap(), @"
    SELECT
      *,
      col_one || ' + ' || col_two AS concatenated
    FROM
      invoice
    ");
}

#[rstest]
#[case(
    "from t | select { inter = 2weeks }",
    "SELECT\n  INTERVAL '2 WEEK' AS inter\nFROM\n  t\n"
)]
#[case(
    "from t | select { inter = 2months }",
    "SELECT\n  INTERVAL '2' MONTH AS inter\nFROM\n  t\n"
)]
#[case(
    "from t | select { inter = 2hours }",
    "SELECT\n  INTERVAL '2' HOUR AS inter\nFROM\n  t\n"
)]
fn test_redshift_interval_quoting(#[case] query: &str, #[case] expected: &str) {
    assert_eq!(
        compile_with_sql_dialect(query, sql::Dialect::Redshift).unwrap(),
        expected
    )
}

#[test]
fn test_redshift_text_contains_uses_double_pipe() {
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        name,
        has_substring = (name | text.contains "pika")
    }
    "###, sql::Dialect::Redshift
    ).unwrap(), @"
    SELECT
      name,
      name LIKE '%' || 'pika' || '%' AS has_substring
    FROM
      employees
    ");
}

#[test]
fn test_oracle_text_contains_uses_double_pipe() {
    // https://github.com/PRQL/prql/issues/5751
    // Oracle's CONCAT takes exactly two arguments before 23ai, so the generic
    // three-argument form is invalid.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        name,
        has_substring = (name | text.contains "pika")
    }
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "name",
      "name" LIKE '%' || 'pika' || '%' AS "has_substring"
    FROM
      "employees"
    "#);
}

#[test]
fn test_oracle_text_contains_parenthesizes_additive_argument() {
    // Oracle ranks binary `+`/`-` at the same precedence as `||`, evaluated
    // left to right, so an unparenthesized argument would parse as
    // `((('%' || first_name) + last_name) || '%')`.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        name,
        has_substring = (name | text.contains (first_name + last_name))
    }
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "name",
      "name" LIKE '%' || ("first_name" + "last_name") || '%' AS "has_substring"
    FROM
      "employees"
    "#);
}

#[test]
fn test_oracle_table_alias_omits_as() {
    // https://github.com/PRQL/prql/issues/6305
    // Oracle's `table_reference` grammar is `table_reference [ t_alias ]` — there
    // is no `AS` keyword for table aliases, so `FROM "bar" AS "a"` is rejected.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from a = bar
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      *
    FROM
      "bar" "a"
    "#);

    // Aliases on a joined relation go through the same path.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from bar
    take 10
    join c = baz (==id)
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        *
      FROM
        "bar" OFFSET 0 ROWS
      FETCH FIRST
        10 ROWS ONLY
    )
    SELECT
      "table_0".*,
      "c".*
    FROM
      "table_0"
      INNER JOIN "baz" "c" ON "table_0"."id" = "c"."id"
    "#);

    // So do the aliases the compiler generates for derived tables.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from bar
    take 10
    append (from baz | take 5)
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      *
    FROM
      (
        SELECT
          *
        FROM
          "bar" OFFSET 0 ROWS
        FETCH FIRST
          10 ROWS ONLY
      ) table_2
    UNION ALL
    SELECT
      *
    FROM
      (
        SELECT
          *
        FROM
          "baz" OFFSET 0 ROWS
        FETCH FIRST
          5 ROWS ONLY
      ) table_3
    "#);
}

#[test]
fn test_oracle_qualifies_wildcard_beside_columns() {
    // On Oracle a bare `*` must be the whole select list: `SELECT *, x` is
    // ORA-00923, `SELECT t.*, x` is fine.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from s.t
    derive {y = x + 1}
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "t".*,
      "x" + 1 AS "y"
    FROM
      "s"."t"
    "#);

    assert_snapshot!(compile_with_sql_dialect(r###"
    from a = t
    take 3
    derive {y = x + 1}
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "a".*,
      "x" + 1 AS "y"
    FROM
      "t" "a" OFFSET 0 ROWS
    FETCH FIRST
      3 ROWS ONLY
    "#);

    // A lone `*` stays bare.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from t
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      *
    FROM
      "t"
    "#);
}

#[test]
fn test_oracle_loop_lists_cte_columns() {
    // Oracle's recursive subquery factoring has no `RECURSIVE` keyword, and the
    // recursive query must name its columns.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {id = employee_id, boss = reports_to, depth = 0}
    filter boss == null
    loop (
        join e = employees (this.id == that.reports_to)
        select {id = e.employee_id, boss = e.reports_to, depth = depth + 1}
    )
    sort id
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_1" AS (
      SELECT
        "employee_id" AS "id",
        "reports_to" AS "boss",
        0 AS "depth"
      FROM
        "employees"
    ),
    "table_0" ("id", "boss", "depth") AS (
      SELECT
        "id",
        "boss",
        "depth"
      FROM
        "table_1"
      WHERE
        "boss" IS NULL
      UNION ALL
      SELECT
        "e"."employee_id" AS "_expr_0",
        "e"."reports_to" AS "_expr_1",
        "table_0"."depth" + 1
      FROM
        "table_0"
        INNER JOIN "employees" "e" ON "table_0"."id" = "e"."reports_to"
    )
    SELECT
      "id",
      "boss",
      "depth"
    FROM
      "table_0" "table_2"
    ORDER BY
      "id"
    "#);
}

#[test]
fn test_oracle_loop_lists_cte_columns_of_wrapped_initial() {
    // A `take` wraps the initial query in a derived table, so its SELECT is a
    // wildcard; the column list comes from the columns the loop is referenced by.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {employee_id, reports_to}
    take 5
    loop (
        join x = employees (this.employee_id == that.reports_to)
        select {x.employee_id, x.reports_to}
    )
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" ("employee_id", "reports_to") AS (
      SELECT
        *
      FROM
        (
          SELECT
            "employee_id",
            "reports_to"
          FROM
            "employees" OFFSET 0 ROWS
          FETCH FIRST
            5 ROWS ONLY
        ) table_2
      UNION ALL
      SELECT
        "x"."employee_id" AS "_expr_0",
        "x"."reports_to" AS "_expr_1"
      FROM
        "table_0"
        INNER JOIN "employees" "x" ON "table_0"."employee_id" = "x"."reports_to"
    )
    SELECT
      "employee_id",
      "reports_to"
    FROM
      "table_0" "table_1"
    "#);

    // Without a `select`, the columns aren't known.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    filter reports_to == null
    loop (
        join x = employees (this.employee_id == that.reports_to)
        select {x.employee_id, x.reports_to}
    )
    "###, sql::Dialect::Oracle
    ).unwrap_err(), @"
    Error: the columns of a `loop` must be known on this dialect, which lists them on the recursive query
    ↳ Hint: add a `select` before the `loop`
    ");
}

#[test]
fn test_oracle_relation_literal_selects_from_dual() {
    // Before 23ai, Oracle's `SELECT` requires a `FROM` clause; `DUAL` is its
    // one-row table for selecting constants.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from [{n = 1}, {n = 2}]
    select {m = n + 1}
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        1 AS "n"
      FROM
        DUAL
      UNION ALL
      SELECT
        2 AS "n"
      FROM
        DUAL
    )
    SELECT
      "n" + 1 AS "m"
    FROM
      "table_0"
    "#);

    assert_snapshot!(compile_with_sql_dialect(r###"
    from [{track_id = 0, album_id = 1}]
    join side:left [{album_id = 1, title = "Songs"}] (==album_id)
    aggregate {c = count this}
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        0 AS "track_id",
        1 AS "album_id"
      FROM
        DUAL
    ),
    "table_1" AS (
      SELECT
        1 AS "album_id",
        'Songs' AS "title"
      FROM
        DUAL
    )
    SELECT
      COUNT(*) AS "c"
    FROM
      "table_0"
      LEFT OUTER JOIN "table_1" ON "table_0"."album_id" = "table_1"."album_id"
    "#);
}

#[test]
fn test_oracle_set_operations() {
    // Before 21c Oracle has `INTERSECT` and `MINUS` but no `EXCEPT`, no
    // `DISTINCT` quantifier, and no `INTERSECT ALL` / `EXCEPT ALL`.
    assert_snapshot!(compile_with_sql_dialect(r###"
    let distinct = rel -> (from t = _param.rel | group {t.*} (take 1))
    from a
    select {x}
    distinct
    remove (from b | select {x} | distinct)
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT DISTINCT
        "x"
      FROM
        "b"
    )
    SELECT
      "x"
    FROM
      "a"
    MINUS
    SELECT
      *
    FROM
      "table_0"
    "#);

    assert_snapshot!(compile_with_sql_dialect(r###"
    let distinct = rel -> (from t = _param.rel | group {t.*} (take 1))
    from a
    select {x}
    distinct
    intersect (from b | select {x} | distinct)
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT DISTINCT
        "x"
      FROM
        "b"
    )
    SELECT
      "x"
    FROM
      "a"
    INTERSECT
    SELECT
      *
    FROM
      "table_0"
    "#);

    // Without `distinct`, the multiset forms fall back to joins.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from a
    select {x}
    remove (from b | select {x})
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        "x"
      FROM
        "b"
    )
    SELECT
      "a"."x"
    FROM
      "a"
      LEFT OUTER JOIN "table_0" ON "a"."x" = "table_0"."x"
    WHERE
      "table_0"."x" IS NULL
    "#);
}

#[test]
fn test_oracle_math_functions() {
    // Oracle has no `PI`, `LOG10`, `DEGREES`, `RADIANS`, `POW` or `%`, and its
    // `LOG` takes the base first.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from t
    select {
        a = math.pi,
        b = math.log10 x,
        c = math.log 2 x,
        d = math.degrees (x + y),
        e = math.radians x,
        f = (x | math.pow 2),
        g = x % (y + 1),
        h = (x + 1) % 2 * 3,
    }
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      ACOS(-1) AS "a",
      LOG(10, "x") AS "b",
      LOG(2, "x") AS "c",
      (("x" + "y") * 180 / ACOS(-1)) AS "d",
      ("x" * ACOS(-1) / 180) AS "e",
      POWER("x", 2) AS "f",
      MOD("x", "y" + 1) AS "g",
      MOD("x" + 1, 2) * 3 AS "h"
    FROM
      "t"
    "#);
}

#[test]
fn test_relation_literal_without_dummy_table() {
    // Dialects that accept a `SELECT` without `FROM` are unchanged.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from [{n = 1}]
    "###, sql::Dialect::Postgres
    ).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        1 AS n)
    SELECT
      n
    FROM
      table_0
    ");
}

#[test]
fn test_oracle_text_functions() {
    // `CHAR_LENGTH` and `SUBSTRING` don't exist on Oracle, and its `CONCAT`
    // takes two arguments before 23ai.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from t
    filter (n | text.starts_with (p + q)) || (n | text.ends_with "os")
    select {
        a = (n | text.length),
        b = (n | text.extract 2 5),
    }
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      LENGTH("n") AS "a",
      SUBSTR("n", 2, 5) AS "b"
    FROM
      "t"
    WHERE
      "n" LIKE ("p" + "q") || '%'
      OR "n" LIKE '%' || 'os'
    "#);
}

#[test]
fn test_oracle_regex_and_concat_array() {
    assert_snapshot!(compile_with_sql_dialect(r###"
    from t
    filter (n ~= "Lo.e")
    group g (aggregate {s = concat_array n})
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "g",
      COALESCE(LISTAGG("n", ''), '') AS "s"
    FROM
      "t"
    WHERE
      REGEXP_LIKE("n", 'Lo.e')
    GROUP BY
      "g"
    "#);
}

#[test]
fn test_oracle_fstring_uses_double_pipe() {
    // Oracle's `CONCAT` takes two arguments before 23ai. `||` ranks with
    // binary `+`/`-`, evaluated left to right, so an additive operand on the
    // right needs parentheses: `'-' || x - y` would be `('-' || x) - y`.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from t
    derive {s = x + y, d = x - y, p = x * y}
    select {
        a = f"{s}-{d}-{p}",
        b = f"  {n}  ",
        c = f"{x}{y}" + 1,
    }
    "###, sql::Dialect::Oracle
    ).unwrap(), @r#"
    SELECT
      "x" + "y" || '-' || ("x" - "y") || '-' || "x" * "y" AS "a",
      '  ' || "n" || '  ' AS "b",
      ("x" || "y") + 1 AS "c"
    FROM
      "t"
    "#);
}

#[test]
fn test_sqlite_text_pattern_parenthesizes_compound_argument() {
    // SQLite ranks `||` above both `*`/`/`/`%` and `+`/`-`, so an
    // unparenthesized argument binds to the surrounding `'%'` literals instead
    // of to itself: `'%' || a + b || '%'` parses as `('%' || a) + (b || '%')`.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        c = (name | text.contains (first_name + last_name)),
        s = (name | text.starts_with (first_name + last_name)),
        e = (name | text.ends_with (first_name * last_name)),
    }
    "###, sql::Dialect::SQLite
    ).unwrap(), @r"
    SELECT
      name LIKE '%' || (first_name + last_name) || '%' AS c,
      name LIKE (first_name + last_name) || '%' AS s,
      name LIKE '%' || (first_name * last_name) AS e
    FROM
      employees
    ");
}

#[test]
fn test_sqlite_text_pattern_leaves_simple_argument_unwrapped() {
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        c = (name | text.contains "pika"),
        s = (name | text.starts_with first_name),
    }
    "###, sql::Dialect::SQLite
    ).unwrap(), @r"
    SELECT
      name LIKE '%' || 'pika' || '%' AS c,
      name LIKE first_name || '%' AS s
    FROM
      employees
    ");
}

#[test]
fn test_snowflake_row_number_requires_order_by() {
    // https://github.com/PRQL/prql/issues/5580
    // Snowflake requires ORDER BY for ROW_NUMBER() in window specification
    assert_snapshot!(compile_with_sql_dialect(r###"
    from invoices
    group { customer_id } (take 1)
    "###, sql::Dialect::Snowflake
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            "customer_id"
          ORDER BY
            1
        ) AS "_expr_0"
      FROM
        "invoices"
    )
    SELECT
      * EXCLUDE ("_expr_0")
    FROM
      "table_0"
    WHERE
      "_expr_0" <= 1
    "#);
}

#[test]
fn test_snowflake_row_number_with_explicit_sort() {
    // When user provides explicit sort, it should be used instead of the fallback
    assert_snapshot!(compile_with_sql_dialect(r###"
    from invoices
    group { customer_id } (sort invoice_date | take 1)
    "###, sql::Dialect::Snowflake
    ).unwrap(), @r#"
    WITH
    "table_0" AS (
      SELECT
        *,
        ROW_NUMBER() OVER (
          PARTITION BY
            "customer_id"
          ORDER BY
            "invoice_date"
        ) AS "_expr_0"
      FROM
        "invoices"
    )
    SELECT
      * EXCLUDE ("_expr_0")
    FROM
      "table_0"
    WHERE
      "_expr_0" <= 1
    "#);
}

#[test]
fn test_snowflake_text_length_uses_length() {
    // Snowflake should use LENGTH instead of CHAR_LENGTH
    assert_snapshot!(compile_with_sql_dialect(r###"
    from employees
    select {
        name_length = (name | text.length)
    }
    "###, sql::Dialect::Snowflake
    ).unwrap(), @r#"
    SELECT
      LENGTH("name") AS "name_length"
    FROM
      "employees"
    "#);
}

#[test]
fn test_group_with_only_sort() {
    // Issue #5092: group with only sort (no take) should not cause ICE.
    // The sort inside a group without take is semantically a no-op,
    // so it should compile to just the table.
    assert_snapshot!(compile(r###"
    from a = employees
    group { a.department } (
        sort a.salary
    )
    "###).unwrap(), @"
    SELECT
      *
    FROM
      employees AS a
    ");
}

#[test]
fn test_group_with_only_sort_then_transform() {
    // A group whose only step is `sort` drops the sort, but the group's `by`
    // columns must still be lowered: the group's lineage, and so every later
    // transform, references them.
    assert_snapshot!(compile(r###"
    from t
    group a (sort b)
    take 1
    "###).unwrap(), @"
    SELECT
      *
    FROM
      t
    LIMIT
      1
    ");

    assert_snapshot!(compile(r###"
    from t
    group a (sort b)
    derive {c = 1}
    "###).unwrap(), @"
    SELECT
      *,
      1 AS c
    FROM
      t
    ");

    assert_snapshot!(compile(r###"
    from t
    group a (sort b)
    select {a, b}
    "###).unwrap(), @"
    SELECT
      a,
      b
    FROM
      t
    ");

    // Also when the group's input is itself a transform.
    assert_snapshot!(compile(r###"
    from t
    select {a, b}
    group a (sort b)
    "###).unwrap(), @"
    SELECT
      a,
      b
    FROM
      t
    ");

    assert_snapshot!(compile(r###"
    from t
    derive {c = 1}
    group a (sort b)
    take 1
    "###).unwrap(), @"
    SELECT
      *,
      1 AS c
    FROM
      t
    LIMIT
      1
    ");
}

#[test]
fn test_group_empty_preserves_sort() {
    // Issue #5100: Empty group {} should preserve inner sort.
    assert_snapshot!(compile(r###"
    from foo
    group {} (
        sort a
        take 1
    )
    "###).unwrap(), @"
    SELECT
      *
    FROM
      foo
    ORDER BY
      a
    LIMIT
      1
    ");
}

#[test]
fn test_source_column_name() {
    // Issue #5094: Using `source` as a column name should not cause
    // "Ambiguous name" error.
    assert_snapshot!(compile(r###"
    let table1 = (
        from ScrapedData
        select { sd=SD_Land_Use_Code }
        derive source="SD"
        group { sd } (take 1)
        sort { sd }
    )

    let table2 = (
        from SpecialLand
        select { sd = SL_Code }
        derive source = "SL"
        group { sd } (take 1)
        sort { sd }
    )

    from table1
    append table2
    "###).unwrap(), @r#"
    WITH
    table_0 AS (
      SELECT
        "SD_Land_Use_Code" AS sd,
        'SD' AS source,
        ROW_NUMBER() OVER (
          PARTITION BY
            "SD_Land_Use_Code") AS _expr_0
      FROM
        "ScrapedData"
    ),
    table1 AS (
      SELECT
        sd,
        source
      FROM
        table_0
      WHERE
        _expr_0 <= 1
    ),
    table_1 AS (
      SELECT
        "SL_Code" AS sd,
        'SL' AS source,
        ROW_NUMBER() OVER (
          PARTITION BY
            "SL_Code") AS _expr_1
      FROM
        "SpecialLand"
    )
    SELECT
      sd,
      source
    FROM
      table1
    UNION ALL
    SELECT
      *
    FROM
      (
        SELECT
          sd,
          source
        FROM
          table_1
        WHERE
          _expr_1 <= 1
        ORDER BY
          sd
      ) AS table_2
    "#);
}

#[test]
fn test_column_inference_with_into() {
    // Issue #4723: Column inference should work correctly with `into`.
    assert_snapshot!(compile(r###"
    from data
    join side:left other (other.id == data.id)
    into A

    from A
    select {
        A.val
    }
    "###).unwrap(), @r#"
    WITH
    "A" AS (
      SELECT
        data.*,
        other.*
      FROM
        data
        LEFT OUTER JOIN other ON other.id = data.id
    )
    SELECT
      val
    FROM
      "A"
    "#);
}

#[test]
fn test_distinct_on_columns_propagated() {
    // Issue #4432: DISTINCT ON should propagate all necessary columns to the CTE.
    assert_snapshot!(compile(r###"
    prql target:sql.postgres

    from src
    group {grouped_field} (
        sort {sort_1}
        take 2..3
        sort {sort_2}
        take 1
    )
    select { foo }
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        foo,
        grouped_field,
        sort_2,
        ROW_NUMBER() OVER (
          PARTITION BY
            grouped_field
          ORDER BY
            sort_1
        ) AS _expr_0
      FROM
        src
    )
    SELECT DISTINCT
      ON (grouped_field) foo
    FROM
      table_0
    WHERE
      _expr_0 BETWEEN 2 AND 3
    ORDER BY
      grouped_field,
      sort_2
    ");
}

#[test]
fn test_sort_take_before_aggregate() {
    // Issue #5401: sort|take before an aggregation should enforce the sort in the CTE.
    // Previously, the ORDER BY was lost because the sort was embedded in the Take struct
    // but not emitted before the LIMIT.
    assert_snapshot!(compile(r###"
    from my_table
    sort {-this.Total}
    take 7
    group { this.network } ( aggregate { total_sum = sum this.Total } )
    sort {-this.total_sum}
    "###).unwrap(), @r#"
    WITH
    table_0 AS (
      SELECT
        network,
        "Total"
      FROM
        my_table
      ORDER BY
        "Total" DESC
      LIMIT
        7
    )
    SELECT
      network,
      COALESCE(SUM("Total"), 0) AS total_sum
    FROM
      table_0
    GROUP BY
      network
    ORDER BY
      total_sum DESC
    "#);
}

#[test]
fn test_aggregate_with_operations_and_filter() {
    // Issue #5130: Filtering on combined aggregates was generating invalid SQL.
    // The CTE was missing GROUP BY when aggregate expressions had operations.
    // Previously, this produced a CTE with SUM() but no GROUP BY clause.
    assert_snapshot!(compile(r###"
    from invoices
    group billing_city (
      aggregate{
        sum_c = (sum customer_id) + (sum customer_id)
      }
    )
    filter sum_c > 0
    "###).unwrap(), @"
    SELECT
      billing_city,
      COALESCE(SUM(customer_id), 0) + COALESCE(SUM(customer_id), 0) AS sum_c
    FROM
      invoices
    GROUP BY
      billing_city
    HAVING
      COALESCE(SUM(customer_id), 0) + COALESCE(SUM(customer_id), 0) > 0
    ");

    // Also test with scalar operations
    assert_snapshot!(compile(r###"
    from invoices
    group billing_city (
      aggregate{
        sum_c = (sum customer_id) * 2
      }
    )
    filter sum_c > 0
    "###).unwrap(), @"
    SELECT
      billing_city,
      COALESCE(SUM(customer_id), 0) * 2 AS sum_c
    FROM
      invoices
    GROUP BY
      billing_city
    HAVING
      COALESCE(SUM(customer_id), 0) * 2 > 0
    ");
}

/// Regression test for issue #5661: partial application of transforms in
/// user-defined functions.
///
/// When a user defines a function that wraps a transform with fewer parameters
/// than the transform requires (e.g., `let foo = a -> take a`), the missing
/// parameters should be propagated to the wrapper function, allowing it to work
/// correctly in pipelines.
#[test]
fn test_partial_application_of_transform() {
    // Basic case: wrapping `take` with a single parameter
    assert_snapshot!(compile(r#"
    let foo = a -> take a
    from invoices | foo 10
    "#).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    LIMIT
      10
    ");

    // Same behavior as explicit two-parameter version
    assert_snapshot!(compile(r#"
    let foo = a r -> take a r
    from invoices | foo 10
    "#).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    LIMIT
      10
    ");
}

/// Regression test for issue #5978: currying a function through more than two
/// `let`-bound wrappers produced the wrong result, because the wrapper params
/// synthesized during partial-application materialization were named by a
/// per-materialization index (`_partial_0`, `_partial_1`, …) and collided
/// across nested partial applications sharing the `NS_PARAM` namespace.
#[test]
fn test_nested_currying() {
    // `y` (curried one arg at a time) must match `z` (curried directly).
    assert_snapshot!(compile(r#"
    let f1 = func a b c -> a + b + c
    let f2 = func a b -> f1 a b
    let f3 = func a -> f2 a

    from t | derive {
      y = (((f3 100) 20) 3),
      z = ((f2 100 20) 3),
    }
    "#).unwrap(), @"
    SELECT
      *,
      100 + 20 + 3 AS y,
      100 + 20 + 3 AS z
    FROM
      t
    ");
}

#[test]
fn test_tuple_map() {
    assert_snapshot!(compile(r###"
    let add_four = func a -> a + 4

    from foo
    select {x, y}
    derive (tuple_map add_four foo.*)
    "###).unwrap(), @"
    SELECT
      x,
      y,
      x + 4,
      y + 4
    FROM
      foo
    ");
}

#[test]
fn test_tuple_map_aliases() {
    assert_snapshot!(compile(r###"
    let add_four = func a -> a + 4

    from foo
    select {x, y}
    derive (tuple_map add_four {c = x, d = y})
    "###).unwrap(), @r###"
    SELECT
      x,
      y,
      x + 4 AS c,
      y + 4 AS d
    FROM
      foo
    "###);
}

#[test]
fn test_enum_1() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = 0, Unpaid = 1, Canceled = 2 }

    from invoices
    filter status == InvoiceStatus.Paid
    "###).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    WHERE
      status = 0
    ");
}

#[test]
fn test_enum_1b() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = 0, Unpaid = 1, Canceled = 2 }

    from invoices
    select { status = InvoiceStatus.Paid }
    "###).unwrap(), @"
    SELECT
      0 AS status
    FROM
      invoices
    ");
}

#[test]
fn test_enum_2() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = "paid", Unpaid = "unpaid", Canceled = "canceled" }

    let filter_status = func status <InvoiceStatus> tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    from invoices
    filter_status InvoiceStatus.Unpaid
    "###).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    WHERE
      status = 'unpaid'
    ");
}

#[test]
fn test_enum_3() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = "paid", Unpaid = "unpaid", Canceled = "canceled" }

    let filter_status = func status <InvoiceStatus> tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    from invoices
    filter_status Canceled
    "###).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    WHERE
      status = 'canceled'
    ");
}

#[test]
fn test_enum_4() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = "paid", Unpaid = "unpaid", Canceled = "canceled" }

    let filter_status = func status <InvoiceStatus> tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    let expected_status = InvoiceStatus.Paid

    from invoices
    filter_status expected_status
    "###).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    WHERE
      status = 'paid'
    ");
}

#[test]
fn test_enum_5() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = "paid", Unpaid = "unpaid", Canceled = "canceled" }

    let filter_status = func status <InvoiceStatus> tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    from invoices
    select { id, status }
    join (
      from invoice_history
      select { id, hist_stat }
    ) (==id)
    filter_status hist_stat
    "###).unwrap(), @"
    WITH
    table_0 AS (
      SELECT
        id,
        hist_stat
      FROM
        invoice_history
    )
    SELECT
      invoices.id,
      invoices.status,
      table_0.id,
      table_0.hist_stat
    FROM
      invoices
      INNER JOIN table_0 ON invoices.id = table_0.id
    WHERE
      invoices.status = table_0.hist_stat
    ");
}

#[test]
fn test_enum_6() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = "paid", Unpaid = "unpaid", Canceled = "canceled" }

    let filter_status = func status <InvoiceStatus>:Paid tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    from invoices
    filter_status
    "###).unwrap(), @"
    SELECT
      *
    FROM
      invoices
    WHERE
      status = 'paid'
    ");
}

#[test]
fn test_tuple_reverse() {
    assert_snapshot!(compile(r###"
    from foo
    select {x, y, z}
    select (tuple_reverse this.*)
    "###).unwrap(), @r###"
    SELECT
      z,
      y,
      x
    FROM
      foo
    "###);
}

#[test]
fn test_tuple_uniq() {
    assert_snapshot!(compile(r###"
    from foo
    select {x, y, z}
    select (tuple_uniq {z = 5, this.*})
    "###).unwrap(), @r###"
    SELECT
      5 AS z,
      x,
      y
    FROM
      foo
    "###);

    assert_snapshot!(compile(r###"
    from foo
    select {x, y, z}
    select (tuple_uniq take:late {z = 5, this.*})
    "###).unwrap(), @r###"
    SELECT
      z,
      x,
      y
    FROM
      foo
    "###);
}

#[test]
fn test_tuple_uniq_no_alias() {
    assert_snapshot!(compile(r###"
    from foo
    select (tuple_uniq {x, 4, 5})
    "###).unwrap(), @r###"
    SELECT
      x
    FROM
      foo
    "###);
}

#[test]
fn test_wildcard_func_param() {
    assert_snapshot!(compile(r###"
    let _my_func = func top <relation> -> select {top.*, b = 4} top

    from foo
    select {x, y}
    _my_func
    "###).unwrap(), @r###"
    SELECT
      x,
      y,
      4 AS b
    FROM
      foo
    "###);
}

#[test]
fn test_append_by_name() {
    assert_snapshot!(compile(r###"
    from foo
    select {x, y, b = 4}
    append by:name (from bar | select {y, z, b = 5, c = 7})
    "###).unwrap(), @"
    SELECT
      x,
      y,
      4 AS b,
      NULL AS z,
      NULL AS c
    FROM
      foo
    UNION ALL
    SELECT
      NULL AS x,
      y,
      5 AS b,
      z,
      7 AS c
    FROM
      bar
    ");
}

#[test]
fn test_sqlite_concat_parenthesizes_compound_operands() {
    // SQLite emits `||` rather than `CONCAT`, and ranks `||` above both
    // `*`/`/`/`%` and `+`/`-`, so an unparenthesized operand binds to the
    // neighbouring pieces of the f-string instead of to itself:
    // `'pre' || a * b || 'post'` parses as `('pre' || a) * (b || 'post')`.
    // `BETWEEN` binds looser than `||` in both dialects, so it needs the same
    // treatment: `a BETWEEN 1 AND 5 || 'x'` parses as
    // `a BETWEEN 1 AND ('5' || 'x')`.
    //
    // An operand that is itself a `||` chain (`nest`) stays unparenthesized —
    // `||` is associative, so it never needs wrapping against itself.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive {m = a * b, n = a + b, p = a == b, t = (a >= 1 && a <= 5), s = f"{a}{b}"}
    select {
        y = f"pre{m}post",
        z = f"{n}x",
        q = f"{p}x",
        bt = f"{t}x",
        w = f"{a}{b}{c}",
        nest = f"{s}!",
    }
    "###, sql::Dialect::SQLite
    ).unwrap(), @"
    SELECT
      'pre' || (a * b) || 'post' AS y,
      (a + b) || 'x' AS z,
      (a = b) || 'x' AS q,
      (a BETWEEN 1 AND 5) || 'x' AS bt,
      a || b || c AS w,
      a || b || '!' AS nest
    FROM
      x
    ");
}

#[test]
fn test_redshift_concat_parenthesizes_comparison_operand() {
    // Redshift inherits PostgreSQL's precedence, where `||` sits below binary
    // `+`/`-` but above the comparison operators — so arithmetic operands need
    // no parentheses while a comparison or a `BETWEEN` does.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive {m = a * b, n = a + b, p = a == b, t = (a >= 1 && a <= 5)}
    select {
        y = f"pre{m}post",
        z = f"{n}x",
        q = f"{p}x",
        bt = f"{t}x",
    }
    "###, sql::Dialect::Redshift
    ).unwrap(), @"
    SELECT
      'pre' || a * b || 'post' AS y,
      a + b || 'x' AS z,
      (a = b) || 'x' AS q,
      (a BETWEEN 1 AND 5) || 'x' AS bt
    FROM
      x
    ");
}

#[test]
fn test_sqlite_concat_parenthesizes_text_pattern_operand() {
    // The `text.*` definitions compile to a top-level `LIKE`, which binds
    // looser than `||`. Without a `binding_strength` annotation they reported
    // the s-string default of `100`, so an f-string operand was emitted bare
    // and the trailing piece was swallowed into the pattern:
    // `nm LIKE '%' || 'z' || '%' || '!'` matches `%z%!` rather than
    // concatenating `'!'` onto the result.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive {c = (nm | text.contains "z"), s = (nm | text.starts_with "z"), e = (nm | text.ends_with "z")}
    select {
        y = f"{c}!",
        z = f"{s}!",
        w = f"{e}!",
    }
    "###, sql::Dialect::SQLite
    ).unwrap(), @"
    SELECT
      (nm LIKE '%' || 'z' || '%') || '!' AS y,
      (nm LIKE 'z' || '%') || '!' AS z,
      (nm LIKE '%' || 'z') || '!' AS w
    FROM
      x
    ");
}

#[test]
fn test_redshift_concat_parenthesizes_text_pattern_operand() {
    // Redshift emits `||` too, and only overrides `text.contains` — so
    // `starts_with` and `ends_with` reach the same chain through the generic
    // `CONCAT`-based definitions and need the annotation just as much.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive {c = (nm | text.contains "z"), s = (nm | text.starts_with "z"), e = (nm | text.ends_with "z")}
    select {
        y = f"{c}!",
        z = f"{s}!",
        w = f"{e}!",
    }
    "###, sql::Dialect::Redshift
    ).unwrap(), @"
    SELECT
      (nm LIKE '%' || 'z' || '%') || '!' AS y,
      (nm LIKE CONCAT('z', '%')) || '!' AS z,
      (nm LIKE CONCAT('%', 'z')) || '!' AS w
    FROM
      x
    ");
}

#[test]
fn test_postgres_concat_leaves_text_pattern_operand_unwrapped() {
    // Dialects with a `CONCAT` function pass operands as function arguments,
    // where precedence is irrelevant — the annotation must not add parentheses
    // there.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive c = (nm | text.contains "z")
    select y = f"{c}!"
    "###, sql::Dialect::Postgres
    ).unwrap(), @"
    SELECT
      CONCAT(nm LIKE CONCAT('%', 'z', '%'), '!') AS y
    FROM
      x
    ");
}

#[test]
fn test_div_i_parenthesized_as_a_multiplication_operand() {
    // The generic `div_i` body ends in `* SIGN(...) * SIGN(...)`, so its
    // top-level operation is a multiplication, not the `FLOOR` call. It
    // declared `100` anyway, so it was emitted bare and the trailing factors
    // escaped the operand: `1 / FLOOR(...) * SIGN(a) * SIGN(b)` multiplies by
    // the signs instead of dividing by the whole quotient.
    assert_snapshot!(compile(r###"
    from x
    select {q = 1 / (a // b), plain = a // b}
    "###).unwrap(), @r"
    SELECT
      1 / (FLOOR(ABS(a / b)) * SIGN(a) * SIGN(b)) AS q,
      FLOOR(ABS(a / b)) * SIGN(a) * SIGN(b) AS plain
    FROM
      x
    ");
}

#[test]
fn test_sqlite_div_i_parenthesized_in_f_string() {
    // SQLite overrides `div_i` with a body of the same shape, and ranks `||`
    // above `*` — so an unparenthesized result binds its trailing `SIGN(b)` to
    // the next f-string piece.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive d = (a // b)
    select r = f"{d}!"
    "###, sql::Dialect::SQLite
    ).unwrap(), @r"
    SELECT
      (
        CAST(ABS(a * 1.0 / b) AS INTEGER) * SIGN(a) * SIGN(b)
      ) || '!' AS r
    FROM
      x
    ");
}

#[test]
fn test_postgres_div_i_left_unwrapped() {
    // Postgres wraps its `div_i` in `TRUNC(...)` and declares `100` to match,
    // so no parentheses should appear. (DuckDB has the same body but declares
    // `11`, so it still gets a redundant pair — pre-existing, not covered here.)
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    select q = 1 / (a // b)
    "###, sql::Dialect::Postgres
    ).unwrap(), @r"
    SELECT
      (1 * 1.0 / TRUNC(a / b)) AS q
    FROM
      x
    ");
}

#[test]
fn test_math_log_parenthesized_as_a_division_operand() {
    // `math.log` compiles to a top-level `/` but declared no
    // `binding_strength`, so it reported the s-string default of `100`:
    // `1 / LOG10(a) / LOG10(2)` is `1 / (log₁₀a · log₁₀2)`, not
    // `1 / (log₁₀a / log₁₀2)`. This is dialect-independent.
    assert_snapshot!(compile(r###"
    from x
    select {q = 1 / (a | math.log 2), plain = (a | math.log 2)}
    "###).unwrap(), @r"
    SELECT
      1 / (LOG10(a) / LOG10(2)) AS q,
      LOG10(a) / LOG10(2) AS plain
    FROM
      x
    ");
}

#[test]
fn test_sqlite_math_log_parenthesized_in_f_string() {
    // On SQLite the same gap reaches the `||` chain, where the result would
    // otherwise be evaluated as a bare number.
    assert_snapshot!(compile_with_sql_dialect(r###"
    from x
    derive l = (a | math.log 2)
    select r = f"{l}!"
    "###, sql::Dialect::SQLite
    ).unwrap(), @r"
    SELECT
      (LOG10(a) / LOG10(2)) || '!' AS r
    FROM
      x
    ");
}
