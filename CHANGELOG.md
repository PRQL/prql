# PRQL Changelog

## [unreleased]

**Language**:

- Report duplicate `import` definitions as an error rather than silently keeping
  the last one. `import a.b` followed by `import c.b` now reports
  `duplicate declarations of b`, matching `let` and `type`; use `import d = c.b`
  to bring in both. The same applies to a multi-file project, where `import a.b`
  previously discarded a sibling `b.prql`. This is a small breaking change —
  programs that relied on the last declaration winning now fail to compile.
  (@prql-bot, #6150)
- Binary, hex and octal literals accept `_` between digits, as decimal literals
  do: `0b1111_0000` previously failed to compile with `Unknown name _0000`.
  Number literals of every kind now require each `_` to sit between two digits,
  as in Python and JavaScript, so `0xff_`, `1__000`, `1_` and `1_.5` are lexer
  errors. This is a small breaking change — decimal literals like these
  previously compiled with the underscores ignored, and now fail to compile.
  (@prql-bot, #6520)
- Move all standard types into a dedicated `std.types` submodule in order to
  disambiguate between `type text` - `module text` and `type date` -
  `module date`. (@kgutwin, #6155)
- _Breaking_: The compile target `sql.glaredb` has been removed, since it was
  never tested after GlareDB's full rewrite, and GlareDB seems to be no longer
  maintained. (@eitsupi, #6172)

**Features**:

- Add simple enumeration type, and dedicated support for name resolution when an
  enum is used as a function parameter. (@kgutwin, #6104)
- Formatted SQL output changes with the upgrade of `sqlformat` to 0.5.0: a CTE's
  name now starts on the line after `WITH`, and `PARTITION BY` puts its columns
  on their own lines, as other clauses do. Pass `--no-format` for unformatted
  output. (@prql-bot, #6257)

**Fixes**:

- On `sql.sqlite`, `all` and `any` used as window functions, such as in
  `group g (derive {a = all b})`, compile to `MIN((b) > 0) OVER (...)` rather
  than `MIN(b) > 0 OVER (...)`, which SQLite rejects. (@prql-bot, #6795)
- A user function declared `internal` with a different number of parameters than
  the std declaration it names now reports an error instead of crashing the
  compiler. (@prql-bot, #6794)
- On `sql.sqlite`, a time plus or minus an interval, such as `@10:00 + 1hours`,
  compiles to `TIME(...)` rather than `DATETIME(...)`, so it stays a time.
  (@prql-bot, #6788)
- On `sql.mssql`, `loop` compiles to a plain `WITH` rather than
  `WITH RECURSIVE`, which SQL Server rejects. (@prql-bot, #6789)
- On `sql.bigquery` and `sql.mssql`, `date.trunc` reports an error for a unit
  that isn't a single word or a word with an argument, such as `week(monday)`,
  rather than writing it into the SQL unquoted. (@prql-bot, #6790)
- The compiler no longer panics on a relation literal, s-string or `read_csv` in
  a query with a `module default_db { ... }` block, or on an aliased tuple
  passed to `as` or `date.diff`, such as `as {b = int}`, or on an empty pipeline
  in PL JSON. (@prql-bot, #6783)
- `prqlc lex` and `prqlc experimental highlight` show a lex error with its
  source location, as `prqlc compile` does, rather than a bare message.
  (@prql-bot, #6781)
- `prqlc experimental doc` lists only `let`s bound to a function under
  Functions, links Markdown index entries to their headings' anchors (`#my-f`
  for `` `my f` ``), and writes types as PRQL, such as `{a = int}`, rather than
  as their internal debug form. (@prql-bot, #6780)
- The `prqlc compile --debug-log` HTML page no longer drops a named argument
  called `ty`. (@prql-bot, #6782)
- `prqlc fmt` no longer panics on a statement longer than about 44,000
  characters, and keeps the backticks on a declared or aliased name `` `*` ``.
  (@prql-bot, #6775)
- A parse error at the end of input, such as an unclosed `{`, is labelled where
  the input ends rather than over the whole source. (@prql-bot, #6770)
- A `select` listing same-named columns of two inputs, such as
  `select {t.id, u.id, u.z}`, keeps both columns for later steps:
  `select !{u.z}` no longer drops `t.id`, and `t.id` no longer reports
  `Unknown name`. An unqualified `id` still refers to the later column.
  (@prql-bot, #6747)
- A relation that repeats a column, such as two wildcards or a named column
  repeating another input's, no longer has that column output twice when it is
  read through a `let` or a joined subquery. A wildcard over a joined subquery
  that excludes a column, as in `select !{t.b}`, no longer adds that column from
  the subquery's input table. (@prql-bot, #6768)
- On `sql.mssql`, a `take` with no upper bound (`take 3..`) now emits the
  `ORDER BY` that SQL Server requires before an `OFFSET`; it previously emitted
  a bare `OFFSET`, which SQL Server rejects. (@prql-bot, #6762)
- The C API, and the .NET and PHP bindings built on it, now return an error
  message that contains a NUL with the NUL written as `\u{0}`, rather than an
  empty message. (@prql-bot, #6763)
- A joined subquery that selects the wildcards of several of its inputs, or the
  wildcard of an input other than its first, now compiles: such a join failed
  with an internal compiler error, or referenced the subquery's inner table
  alias in its `ON` clause. (@prql-bot, #6758)
- The C bindings report an error when the compiled SQL contains a NUL character
  (from a `\u{0}` escape), rather than returning an empty string with no error.
  (@prql-bot, #6750)
- `take` with no upper bound compiles to `LIMIT 9223372036854775807 OFFSET n` on
  the `sql.sqlite`, `sql.mysql`, `sql.bigquery` and `sql.snowflake` targets,
  which reject an `OFFSET` without a `LIMIT`. (@prql-bot, #6746)
- `select !{…}` and `this.*` emit columns in their input order. A computed
  column placed between a relation's columns previously moved after them
  (`select {x, k = 1, y} | select !{x}` gave `y, k`), and after a `join` the
  columns of one input could move ahead of other columns, in an order that
  varied between compiles. (@prql-bot, #6744)
- A `*` next to other columns is qualified with its table on the `sql.oracle`
  target, as Oracle requires (`SELECT "t".*, ...`). (@calin2k, #6456)
- f-strings compile to `||` rather than a variadic `CONCAT` on the `sql.oracle`
  target, parenthesizing operands for Oracle's precedence, where `||` ranks with
  `+` and `-`. (@calin2k, #6453)
- `remove` and `intersect` compile to `MINUS` and `INTERSECT`, or to joins for
  their multiset forms, on the `sql.oracle` target. Oracle has no `EXCEPT`,
  `DISTINCT` quantifier, `EXCEPT ALL` or `INTERSECT ALL` before 21c. (@calin2k,
  #6452)
- `loop` compiles to Oracle's recursive subquery factoring on the `sql.oracle`
  target: no `RECURSIVE` keyword, and the recursive CTE lists its columns.
  (@calin2k, #6451)
- Relation literals select `FROM DUAL` on the `sql.oracle` target, since Oracle
  requires a `FROM` clause before 23ai. (@calin2k, #6450)
- On the `sql.oracle` target, `math.pi`, `math.log10`, `math.log`,
  `math.degrees`, `math.radians`, `math.pow`, `%`, `text.length`,
  `text.extract`, `text.starts_with`, `text.ends_with`, `~=` and `concat_array`
  compile to functions Oracle has: `ACOS(-1)`, `LOG`, `POWER`, `MOD`, `LENGTH`,
  `SUBSTR`, `||`, `REGEXP_LIKE` and `LISTAGG`. (@calin2k, #6449)
- `prqlc watch` no longer wraps a Jinja interpolation in identifier quotes on
  Snowflake and Oracle. (@prql-bot, #6689)
- Columns excluded with `select !{...}` stay excluded after a later `select` or
  `group`, rather than coming back in the star. (@jayspyroyale, #6678)
- A column excluded with `select !{...}` stays excluded when a later `derive`
  reuses its name, rather than appearing twice. (@prql-bot, #6690)
- Selecting from a relation that joins two tables no longer repeats its wildcard
  as `SELECT *, *`. (@jayspyroyale, #6680)
- A `case` inside an aggregate that is part of a larger expression, such as
  `(sum (case [...])) * 100`, stays in the grouped `SELECT` rather than moving
  into a CTE without a `GROUP BY`, which produced invalid SQL. (@jayspyroyale,
  #6677)
- On `sql.mssql`, date, time and timestamp literals compile to
  `CAST('…' AS DATE)`, `TIME`, `DATETIME2` or (with an offset) `DATETIMEOFFSET`,
  and adding an interval to a date compiles to `DATEADD`. On `sql.sqlite`,
  adding an interval compiles to `DATETIME(d, '+3 days')`. Both previously
  emitted `INTERVAL` and typed literals these databases reject. (@prql-bot,
  #6662)
- Window functions after `group {}` keep an earlier `sort`, matching the final
  `ORDER BY` and `take`, rather than compiling to an unordered `OVER ()`.
  (@prql-bot, #6661)
- Window functions after an `aggregate` no longer order by a column that the
  aggregate removed, which produced invalid SQL. (@prql-bot, #6661)
- An exclusion such as `select !{a + 1}` or `select !{a, 3}` reports that
  columns to exclude must be referenced by name, rather than silently ignoring
  the parts that aren't column names. (@prql-bot, #6635)
- `select x = sum salary` reports too many arguments to `select`, with a hint to
  parenthesize the call, rather than ``Unknown name `salary` ``; and
  `filter foo | in 5..10` points at the step that turns the relation into a
  value rather than claiming the query doesn't begin with `from`. (@prql-bot,
  #6622)
- The book and website syntax highlighters and the playground highlight numbers
  with a signed exponent or a `0x`/`0b`/`0o` prefix, intervals with `_`
  separators such as `1_0days`, and times with a zone such as `@12:30+05:30` as
  single literals, as the lexer reads them, and highlight.js treats `r'…'` as a
  raw string. The lezer and Raku grammars parse those intervals and zoned times
  too, and the GtkSourceView grammar highlights decimals and intervals that
  contain `_`. (@prql-bot, #6767)
- The Kate grammar highlights dates, times and intervals such as `@2020-01-01`,
  `@08:30` and `5days` as single literals rather than marking parts of them as
  errors. (@prql-bot, #6769)
- The Kate, nano and Emacs grammars highlight the `append`, `intersect`, `loop`
  and `remove` transforms, and the CodeMirror demo no longer offers `every`,
  `map` or `zip`, which aren't in the standard library, as completions.
  (@prql-bot, #6611)
- The book and website syntax highlighters, and the CotEditor and GtkSourceView
  grammars, highlight the `intersect`, `remove` and `loop` transforms and
  `tuple_map`/`tuple_zip`, and no longer highlight `union`, `every`, `map` or
  `zip`, which aren't in the standard library. (@prql-bot, #6600)
- An unknown name or a non-type in a type annotation, such as `let x <zzz> = 1`
  or `type a = zzz`, now reports an error pointing at the annotation rather than
  one with no location. (@prql-bot, #6597)
- `prqlc fmt` keeps non-ASCII characters in a string literal as written, rather
  than rewriting `"日本"` as `"\u{65e5}\u{672c}"`. (@prql-bot, #6596)
- `prqlc fmt` on a file without a `.prql` extension, or a directory with no
  `.prql` files, reports that no `.prql` files were found. It previously exited
  successfully without formatting anything. `lex`, `debug annotate` and
  `experimental highlight` report the same rather than claiming to have found
  multiple sources. (@prql-bot, #6587)
- An interval too large for a 64-bit integer, such as
  `99999999999999999999days`, and a number that overflows a float, such as
  `1e400`, are now errors. They previously compiled to `INTERVAL 1 DAY` and
  `inf`. (@prql-bot, #6595)
- `prqlc watch` keeps a Jinja interpolation intact when digits directly follow
  it. (@prql-bot, #6567)
- `prqlc compile` on a directory with more than one root-level file starting
  with an uppercase letter reports the candidates as an error. It previously
  picked one of them at random as the root module. Files inside an uppercase
  directory, such as `Sales/orders.prql`, are no longer treated as the root.
  (@prql-bot, #6584)
- `sql.mysql` compiles a milliseconds interval such as `5milliseconds` to
  `INTERVAL 5000 MICROSECOND`, since MySQL has no `MILLISECOND` unit, and
  `sql.postgres` compiles a timestamp or time with an offset or `Z` to
  `TIMESTAMPTZ '…'` or `TIMETZ '…'`, which keep the offset that `TIMESTAMP '…'`
  and `TIME '…'` dropped. (@prql-bot, #6593)
- A `case` expression piped into `in`, such as
  `(case [a => 1, true => 2]) | in [1, 3]`, compiles to `CASE ... END IN (...)`.
  It previously raised
  ``args to `std.array_in` must be an expression and an array``. (@prql-bot,
  #6591)
- A `group` whose only step is `sort`, such as `group a (sort b)`, no longer
  raises an internal compiler error when another transform follows it or when
  its input is itself a transform. (@prql-bot, #6586)
- `append`, `remove` and `intersect` keep the columns of both relations when a
  later step selects, reorders or sorts them. The columns of only one could
  change, which gave an error or values in the wrong column. (@max-sixty, #6731)
- A query on an s-string returns its columns in the SQL's order. A column that a
  later step used came first. (@max-sixty, #6731)
- A literal passed as a transform's input, such as `5 | select a` or
  `from t | derive x 5`, reports `expected a table or query` at the literal. It
  previously gave an internal compiler error with no location. (@prql-bot,
  #6585)
- `from_text format:json` with `columns` and `data` reports an error when a row
  has a different number of values than `columns`. It previously compiled to a
  `UNION ALL` with mismatched column counts. (@prql-bot, #6580)
- `prqlc compile --debug-log` no longer panics on a call with a named argument
  called `id`. (@prql-bot, #6578)
- `date.to_text` on ClickHouse escapes an apostrophe inside a word in the format
  string, such as `"%H o'clock"`. It previously ended the quoted Joda section
  early, so the rest of the word was read as pattern letters. (@prql-bot, #6568)
- `date.to_text` on Postgres, Redshift and MSSQL escapes a `"` or `\` that sits
  next to letters in the format string, such as `"%Y x\"y %d"`. It previously
  closed the quoted section early, producing a wrong date or, on MSSQL, an
  error. MSSQL also escapes a `\` elsewhere in the format string, such as
  `"%Y \" %d"`. (@prql-bot, #6560)
- `group {a} (take 1)` no longer compiles to `SELECT DISTINCT` when a step after
  it reads another column, such as
  `group {a} (take 1) | filter b > 0 | select {a}`. DISTINCT then compared
  `(a, b)` and returned more than one row per `a`. (@prql-bot, #6547)
- Selecting a column that isn't declared from a CTE that joins two tables now
  compiles when only the second table has a wildcard. Previously the column was
  attributed to the first table, which failed with `does not have wildcard`.
  (@prql-bot, #6558)
- A join against a table with unknown columns, such as
  `from a | join b (==id) | select {a.id}`, stays a join instead of compiling to
  `INTERSECT ALL SELECT * FROM b` (or `EXCEPT ALL` for the anti-join form),
  which had mismatched column counts. (@prql-bot, #6556)
- `prqlc fmt` keeps the parentheses around a function call or a `func` used as a
  parameter default or an annotation, such as `func x y:(math.abs 1) -> x` or
  `@(binding_strength 1)`. Dropping them produced output that failed to parse or
  compile. (@prql-bot, #6537)
- `prqlc fmt` keeps the parentheses around an aliased parameter default, such as
  `func x y:(a = 1) -> x + y`. Dropping them produced output that failed to
  parse. (@prql-bot, #6539)
- A `$` with no parameter name after it, as in `filter id == $`, is now a lexer
  error rather than compiling to invalid SQL. (@prql-bot, #6536)
- A table variable that isn't joined into the relation, used as a value in
  `derive`, `select`, `group`, `sort` or a `case` branch, reports
  `table variable cannot be used as a scalar value`, as it already did as an
  operator argument. `derive x = t` previously compiled to the bare name `t`.
  (@prql-bot, #6525)
- Joining a pipeline that selects two or more unnamed expressions references its
  later columns through the joined CTE: `x` in
  `join (from u | select {a + 1, b + 1, x}) (==x)` previously compiled to the
  out-of-scope `u.x`. (@prql-bot, #6527)
- A new column keeps the name it takes from a selected one, as in
  `select a | derive a = a * 2`. With a `sort` or a later `filter`, it was
  dropped or returned as `_expr_0`. (@max-sixty, #6736)
- Joining a pipeline that selects an unnamed expression no longer panics when
  the joined columns are selected implicitly, as in
  `from t | join (from u | select {a + 1, x}) (==x)`; the expression is now
  given a generated name in the CTE. (@prql-bot, #6528)
- `prqlc fmt` writes an unpacked tuple-type field as `..text` and an untyped
  field as `*`, as they are written in source: `{a = int, ..text}` was
  previously formatted to `{a = int, text..}`, which doesn't parse. (@prql-bot,
  #6524)
- Hex and octal literals longer than 12 digits, and binary literals longer than
  32, compile as one number rather than splitting into two tokens. A literal too
  large for an `i64` is reported as an error instead of compiling to `0`.
  (@prql-bot, #6490)
- Negating a value that already starts with `-`, whether with `-` or in an
  s-string such as `s"-{x}"`, no longer emits `--`, which SQL reads as a line
  comment: `-(-y)` previously compiled to `--y`. (@prql-bot, #6479)
- `==` and `!=` between two time, timestamp or interval literals are left to the
  database instead of being decided at compile time by comparing how the values
  are written: `@10:00 == @10:00:00` and `24hours == 1days` previously compiled
  to `false`. (@prql-bot, #6485)
- `prqlc experimental highlight` keeps the `$` on parameters and the backticks
  on quoted identifiers: `take $1` was previously printed as `take 1`, and
  `` from `my tbl` `` as `from my tbl`. (@prql-bot, #6468)
- A comparison keeps parentheses around an `IN`, `LIKE` or `BETWEEN` operand,
  SQLite's `REGEXP`, or a nested comparison: `a == (b | in [1, 2])` previously
  compiled to `a = b IN (1, 2)`, which SQLite evaluates as `(a = b) IN (1, 2)`.
  (@prql-bot, #6467)
- The error for unknown arguments in a `prql` header lists them in the order
  written; the order previously changed from one compile to the next.
  (@prql-bot, #6486)
- `prqlc watch` no longer pastes the preceding PRQL into the generated SQL when
  a Jinja interpolation starts a line, and no longer adds an extra space before
  each interpolation. (@prql-bot, #6459)
- A tuple type with `..` before another field, such as `type t = {.., a = int}`,
  reports "unpacking must come after all other fields" instead of a generic
  `expected type expression` error. (@prql-bot, #6508)
- Passing something other than a tuple to `tuple_map`, `tuple_reduce`,
  `tuple_zip`, `tuple_uniq` or `tuple_reverse` reports an error instead of
  crashing the compiler. (@prql-bot, #6471)
- `first` and `last` respect the window frame: an explicit `window rows:...` was
  previously dropped, and `last` inside `group (sort ...)` returned the current
  row's value rather than the group's last. (@prql-bot, #6435)
- `date.trunc` on the `sql.mysql` target now raises a compile error rather than
  emitting `DATE_TRUNC`, which MySQL doesn't have. (@prql-bot, #6434)
- A `loop` directly inside another `loop`'s step is reported as an error instead
  of compiling to two recursive CTEs that reference each other, which databases
  reject. (@prql-bot, #6432)
- A join is no longer compiled to `INTERSECT ALL` or `EXCEPT ALL` when its
  condition has terms beyond the column equalities, or pairs the columns in a
  different order. Joining `{a, b}` to `{x, y}` on
  `this.a == that.x && this.b == that.y && this.a > 3` previously lost the
  `a > 3`. (@prql-bot, #6443)
- A table s-string no longer drops the character after `SELECT` when no space
  follows the keyword: `from s"select*from x"` previously compiled to
  `SELECT from x`. (@prql-bot, #6447)
- On the `sql.mysql` target, `%` no longer rounds a fractional remainder:
  `13.5 % 5` now returns `3.5` rather than `4`. (@prql-bot, #6426)

- A modulo or division on the right of a multiplication keeps its parentheses:
  `19 * (year % 19)` previously compiled to `19 * year % 19`, which SQL
  evaluates as `(19 * year) % 19`. (@prql-bot, #6418)
- Report malformed relation literals — an unnamed column such as `from [{1}]`,
  or a row that isn't a tuple — as compile errors instead of panicking.
  (@prql-bot, #6413)
- `take` bounds at the extremes of `i64` no longer produce a panic or invalid
  SQL. Combining nested ranges (`take 9223372036854775807.. | take 2..`)
  overflowed while re-basing the inner bounds, panicking in a debug build and
  silently emitting a wrapped `OFFSET` in a release one; it now reports a
  compile error. Separately, a `LIMIT` at or above 2^32 was rendered with
  sqlparser's `long` flag, so `take 5000000000` compiled to
  `LIMIT 5000000000 L`, which no dialect parses. (@prql-bot, #6347)
- Keep a malformed `\x` or `\u{...}` string escape as written rather than
  changing the string: `"\x4g"` previously compiled to `'xg'`, and `"\u{}"` to a
  NUL byte. (@prql-bot, #6383)
- Report a repeated argument in the `prql` query header as an error rather than
  silently keeping the last one. `prql target:sql.mssql target:sql.postgres`
  previously compiled for Postgres, and a repeated `version` discarded all but
  the last requirement. (@prql-bot, #6384)
- Error labels after non-ASCII text now point at the right column, rather than
  drifting right or crashing `prqlc` when a label ran past the end of the query.
  (@prql-bot, #6378)
- `date.to_text` errors now name the format specifier the target dialect
  rejected — `format specifier %P is not supported for Postgres` rather than
  `PRQL doesn't support this format specifier`, whose span covers the whole
  format string. An escape chrono doesn't recognize at all, such as `%Q`, now
  reports an unrecognized specifier instead of BigQuery's
  `format specifier Error is not supported for BigQuery`. (@prql-bot, #6351)
- Parenthesize a compound bound of `BETWEEN` or operand of `IN` in the generated
  SQL. `x >= 1 && x <= (y && z)` previously compiled to
  `x BETWEEN 1 AND y AND z`, and `(a || b) | in [true]` to `a OR b IN (true)`,
  both of which change the query's meaning. (@prql-bot, #6381)
- An operator that can't be translated is now reported as an error rather than
  aborting the compiler with `called Option::unwrap() on a None value`. Three
  queries hit this: `date.to_text` on `sql.redshift`, which had no
  implementation for that dialect; a query declaring its own
  `internal std.<name>` for a name that doesn't exist; and one declaring an
  `internal std.<name>` with fewer parameters than the operator reads. Redshift
  also gains a `to_text` implementation, so the first now compiles to `TO_CHAR`,
  supporting the same format specifiers as Postgres. (@prql-bot, #6352)
- Report an `internal std.<name>` declaration that names a module, such as
  `std.date`, as an unsupported operator rather than aborting the compiler with
  `called Option::unwrap() on a None value`. (@prql-bot, #6388)
- `prqlc debug lineage` on a query with no main pipeline, such as `let x = 5`,
  now reports the same `E0001` error as `prqlc compile` rather than panicking.
  (@prql-bot, #6389)
- Keep the outer frame after a nested `window`; transforms following the inner
  `window` previously compiled with an unbounded `OVER ()`. (@prql-bot, #6375)
- Report a circular `import` as an error rather than crashing with a stack
  overflow. (@prql-bot, #6376)
- `prqlc experimental doc --format=html` now escapes HTML in the page it
  generates. A doc comment containing `<`, `>` or `&` — as ordinary prose such
  as `a < b` does — was interpolated verbatim, so a browser parsed it as markup
  and the text around it vanished from the rendered page; the same path let a
  doc comment inject arbitrary markup. (@prql-bot, #6327)

- `prqlc compile --debug-log=<file>` no longer truncates the file it writes
  without reporting an error. The HTML renderer used `Write::write`, which may
  consume only part of the slice it is handed, and both formats left the
  `BufWriter`'s final flush to `drop`, which discards its error — so a partial
  write or a failure while flushing produced a short file and a successful exit.
  A failure in the HTML branch now names the file it was writing and the I/O
  error behind it, rather than reporting
  `an error occurred when formatting an argument`. (@prql-bot, #6365)

- `prqlc compile --debug-log=<file>.html` now escapes HTML in the page it
  generates. Query source, generated SQL, log text, declaration names and the
  labels in the AST views were interpolated verbatim, so a query as ordinary as
  `filter a < b` lost text from the rendered page, and a string literal could
  inject arbitrary markup. (@prql-bot, #6327)

- A relation defined by a table s-string now keeps the column order of the SQL
  it wraps, rather than sorting the columns by name. A `from` over
  `s"SELECT b, a FROM t"` compiled to `SELECT a, b`, returning the columns in an
  order the query never asked for. (@prql-bot, #6297)

- `prqlc lsp` now reports that `prqlc` was built without the `lsp` feature,
  rather than panicking with `internal error: entered unreachable code`. The
  subcommand is registered in every build, but the feature is off by default, so
  the released binaries were affected. (@prql-bot, #6221)

- Deserializing an ident with an empty path now reports an error rather than
  panicking. A document containing `{"Ident":[]}` passed to `json::to_pl` or
  `json::to_rq` — reachable from the Python and JS bindings — hit
  `path.pop().unwrap()`; it now reports
  `invalid length 0, expected an ident with at least one part`. (@prql-bot,
  #6223)

- `prqlc experimental highlight` now preserves the whitespace around `..`. It
  previously printed a bare `..` for every range token, which could turn the
  highlighted output into a different program than the input — `take 1 .. 5` is
  a compile error, but it was rendered as `take 1..5`, which compiles to
  `LIMIT 5`. (@prql-bot, #6232)

- `prqlc lsp` now answers a request for an unimplemented method with a
  `MethodNotFound` error rather than dropping it. Only `textDocument/definition`
  and `shutdown` are handled, and every other request fell through the match
  with no reply at all — LSP requires a response to every request, so a client
  that waits on one hung. (@prql-bot, #6282)

- The two errors from the self-equality operator — `==5` and `==x.y` in a `join`
  — now report a source location. They were raised without a span, so they
  printed as a bare `Error: self-equality operator requires a column name` with
  no snippet pointing at the offending expression. (@prql-bot, #6283)

- `text.contains` now compiles to `||` concatenation on the `sql.oracle` target,
  rather than a three-argument `CONCAT`. Oracle's `CONCAT` takes exactly two
  arguments before 23ai, so the generated query was rejected outright. This
  matches the existing `sql.redshift` override. (@prql-bot, #6267)

- `text.contains`, `text.starts_with` and `text.ends_with` now parenthesize
  their argument on the `sql.sqlite` target. SQLite ranks `||` above both
  `*`/`/`/`%` and `+`/`-`, so an arithmetic argument bound to the surrounding
  `'%'` literals instead of to itself — `text.contains (a + b)` compiled to
  `col LIKE '%' || a + b || '%'`, which SQLite parses as
  `('%' || a) + (b || '%')` and evaluates to a number rather than a pattern.
  (@prql-bot, #6272)

- f-strings now parenthesize operand expressions on the `sql.sqlite` and
  `sql.redshift` targets, which emit `||` rather than `CONCAT`. Operands were
  passed through without any precedence check, so `f"pre{a * b}post"` compiled
  to `'pre' || a * b || 'post'`, which SQLite parses as
  `('pre' || a) * (b || 'post')` and evaluates to a number rather than a string.
  `BETWEEN` operands, which bind looser than `||` in both dialects, are
  parenthesized too. Operands that expand from an s-string still follow that
  s-string's declared binding strength. (@prql-bot, #6273)

- `text.contains`, `text.starts_with` and `text.ends_with` now parenthesize
  their _result_ when it is used inside an f-string on the `sql.sqlite` and
  `sql.redshift` targets. The definitions compile to a top-level `LIKE`, but
  declared no `binding_strength`, so they reported the s-string default of `100`
  and were emitted bare into the `||` chain. With
  `c = (nm | text.contains 'z')`, `f"{c}!"` compiled to
  `nm LIKE '%' || 'z' || '%' || '!'`, which tests `nm` against the pattern
  `%z%!` rather than appending `'!'` to the result. They now declare `7`, where
  `LIKE` ranks. (@prql-bot, #6285)

- `math.log` and integer division (`//`) now declare the binding strength of the
  operator they compile to, so they are parenthesized when used as an operand.
  `math.log` compiles to a top-level `/` but declared none, so it reported the
  s-string default of `100`: `1 / (a | math.log 2)` compiled to
  `1 / LOG10(a) / LOG10(2)`, which divides by the product of the two logarithms
  rather than by their quotient. The generic and `sql.sqlite` `div_i`
  definitions end in `* SIGN(...) * SIGN(...)`, so their top-level operation is
  a multiplication, but they declared `100` as though the leading `FLOOR`/`CAST`
  call wrapped the whole body — `1 / (a // b)` compiled to
  `1 / FLOOR(ABS(a / b)) * SIGN(a) * SIGN(b)`, multiplying by the signs instead
  of dividing by the quotient. Both now declare `11`, where `*` and `/` rank.
  (@prql-bot, #6286)

- `take` now compiles to `OFFSET n ROWS FETCH FIRST n ROWS ONLY` on the
  `sql.oracle` target, rather than `LIMIT n OFFSET n`. Oracle has no `LIMIT`
  clause, so `take 15..20` produced a query that the database rejects outright.
  (@prql-bot, #6292)

- Table aliases no longer carry an `AS` keyword on the `sql.oracle` target.
  Oracle's `table_reference` grammar is `table_reference [ t_alias ]`, so
  `from a = bar` compiled to `SELECT * FROM "bar" AS "a"`, which the database
  rejects; it now compiles to `SELECT * FROM "bar" "a"`. Column aliases, which
  Oracle does accept `AS` for, are unchanged. (@prql-bot, #6306)

- `prqlc fmt` now keeps the type annotation on a function parameter that has a
  default value. `func x <int>:5 -> x` was formatted as `func x:5 -> x`, which
  still parses but drops a constraint the compiler was enforcing, so a mistyped
  argument that was rejected before formatting compiled clean after it. A
  parameter whose default disagrees with the list it is stored in — only
  reachable through a PL AST deserialized by `json::to_pl` — is now written as
  what it holds rather than panicking or silently dropping the default.
  (@prql-bot, #6311)

- `prqlc fmt` now keeps the backticks on a name containing `$`. A name written
  as `` `a$b` `` was formatted bare, and the lexer reads the result as `a`
  applied to the parameter `$b`, so the formatted output no longer compiled. The
  codegen's "needs backticks" rule accepted `$` because it was copied from the
  SQL side, where Postgres does allow it in an identifier. (@prql-bot, #6322)

- `prqlc watch` no longer exits when a `.prql` file in the watched tree fails to
  compile. The initial pass aborted on the first error, so the command never
  reached the watch loop — precisely the state watch mode exists to iterate out
  of. Both the initial pass and the watch loop now print the failing path
  alongside the error and carry on. The loop previously discarded every error it
  hit, so a failure that produces no compiler diagnostic — an unwritable `.sql`
  output path, say — left the watcher running silently and writing nothing.
  (@prql-bot, #6313)
- Allow a derived column to share its name with the source relation (e.g.
  `from sales.sales | derive {sales = ...}`), which previously failed to resolve
  the remaining columns. (@lukapeschke, #6020)

- `prqlc debug annotate` no longer prints a blank line after each line that
  follows the last annotated line, such as trailing comments. (@prql-bot, #6477)
- `prqlc fmt` keeps the decimal point on a float with a whole value. It printed
  `1.0 / 2` as `1 / 2`, turning a float division into an integer division.
  (@prql-bot, #6481)

**Documentation**:

- The book's parameters page states which characters a parameter name can
  contain, rather than calling it an arbitrary alphanumeric string. (@prql-bot,
  #6536)
- The book documents the `.*` wildcard: `rel.*` selects all of a relation's
  columns, and `this.*` all columns of the current relation, including ones
  computed earlier in the pipeline. The tutorial's `select` section links to it.
  (@kevinhongzl, #6475)
- The literals reference page lists `@2022-12-31T16:54+02:00` and
  `@2022-12-31T16:54+0200`, not `@2022-12-31T16:54+02`, as timestamps in UTC+2,
  since a timezone offset must include minutes, and lists `@16:54+02:00` as a
  valid time with a timezone rather than as invalid. (@prql-bot, #6671)
- The identifiers reference page describes the `.` lookup operator as retrieving
  a field from a tuple, rather than a tuple from a field. (@prql-bot, #6646)
- The Prefect integration page runs the compiled query through
  `prefect-sqlalchemy`'s `SqlAlchemyConnector` rather than Prefect 1.x's
  `PostgresExecute`, which current Prefect no longer ships. (@prql-bot, #6629)
- The Python binding README lists the `display` option of `CompileOptions` and
  marks `color` as deprecated. (@prql-bot, #6460)
- The JavaScript binding README documents an error's `span` as the
  `"{source_id}:{start}-{end}"` string it is serialized as, rather than a pair
  of numbers. (@prql-bot, #6530)
- The book's null-handling page no longer claims SQL's `DISTINCT` can return
  several `NULL`s, or lists that as a difference from PRQL; `DISTINCT` treats
  nulls as equal in both. (@prql-bot, #6504)
- The strings reference lists the `\/` escape, says `\u{...}` takes one to six
  hex digits, and explains that a backslash before any other character is
  dropped, so `"\d+"` compiles to `'d+'`. (@prql-bot, #6510)
- The FAQ's `SELECT` example aliases the computed column
  (`SELECT x * 2 AS two_x FROM y`) rather than the table, and the book's syntax
  summary links `|` to the Pipes page rather than Function calls. (@prql-bot,
  #6505)
- The C, C++ and PHP bindings describe `Message.hint` as a single string holding
  the suggestions one per line, or null when there are none, rather than as a
  list. (@prql-bot, #6446)

- The book's modules page shows the multi-file `prqlc compile` interface as it
  works: the root module is the file starting with an uppercase letter, and the
  pipeline identifier is the third argument, after the output. (@prql-bot,
  #6499)

- The book's `group` page says its `sort | take 1` example finds the first
  employee in each role, matching its `group role`, rather than in each
  department. (@prql-bot, #6487)

- The book's transforms reference lists `append` in its table of transforms.
  (@prql-bot, #6444)
- The playground's default query and the book's annotated example refer to the
  playground's "Compiled SQL" and "Query Results" tabs by their labels rather
  than as "output.sql" and "output.arrow". (@prql-bot, #6511)
- The book's `this` & `that` join example joins `tracks.artist_id` to
  `artists.id` rather than `tracks.id` to `artists.artist_id`. (@prql-bot,
  #6478)

- The website's `og:image` meta tag points at the served
  `/img/favicon-32x32.png` rather than `/static/img/favicon-32x32.png`, which
  returns 404, so link previews of prql-lang.org can show the image. (@prql-bot,
  #6430)

- The Elixir bindings' README installs the package from a local checkout of the
  repo rather than from Hex, where it isn't published. The book's VS Code page
  points to the Extensions view (<kbd>Ctrl</kbd>-<kbd>Shift</kbd>-<kbd>X</kbd>)
  rather than the Command Palette to find the extension. (@prql-bot, #6429)

- The `prqlc-js` README lists `get_targets()` among the exported functions, and
  describes a thrown error's message as a JSON object whose `inner` field holds
  the error array, as its own example reads it, rather than as a bare array.
  (@prql-bot, #6424)

- The .NET binding's README now documents the actual API. It advertised `ToJson`
  and `ToSql` static methods, which `PrqlCompiler` has never had — the binding
  exposes `Compile`, `PrqlToPl`, `PlToRq` and `RqToSql`, each returning a
  `Result` — and its usage example printed the `Result` object rather than its
  `Output`. The XML doc comments had the same mismatch, and documented a
  `FormatException` on every method that nothing throws — a query that cannot be
  compiled is reported in the returned `Result`'s `Messages`. (@prql-bot, #6344)

- The `loop` reference page now shows the transform's real signature. It read
  `loop {step_function} {initial_relation}`, but `{...}` is tuple syntax and
  `std.loop` takes a pipeline plus the relation piped into it, so a query
  written as documented failed to compile. (@prql-bot, #6342)

- The `prql-java` README now documents the actual API. It advertised a
  single-argument `toSql(String query)` in package `org.prqllang.prql4j`; the
  binding really exposes `toSql(query, target, format, signature)`, `toJson` and
  `format` in package `org.prql.prql4j`, so the usage example as written would
  not compile. `DEVELOPMENT.md` also described publishing to Maven as a working
  step, but the `publish-prql-java` release job has been commented out since
  #850 and no `org.prqllang` artifact exists on Maven Central. (@prql-bot,
  #6281)

- The `prqlc` npm README no longer documents a template-literal tag function
  that silently discarded everything after the first interpolation — a query
  containing any `${...}` compiled only the text before it. The two examples
  using it are replaced by a direct `compile` call on a plain template literal.
  (@prql-bot, #6309)
- The syntax-highlighting page names highlight.js, rather than Handlebars, as
  the highlighter the book's and website's PRQL grammars are written for.
  (@prql-bot, #6548)
- The syntax-highlighting page lists Prism.js, whose v2 branch has a PRQL
  grammar. (@prql-bot, #6577)

**Web**:

- The playground editor's highlighting treats `\"` and `\'` inside a string as
  escapes, so a string containing an escaped quote no longer ends early.
  (@prql-bot, #6565)
- The book's and website's PRQL syntax highlighting treats `\"`, `\'` and `\/`
  as escapes, so a string containing an escaped quote no longer ends early.
  (@prql-bot, #6488)
- The playground's results table shows a NULL timestamp as `null` rather than
  `1970-01-01T00:00:00.000Z`. (@prql-bot, #6489)
- The playground's results table shows decimal values with their decimal point,
  such as `1.23` rather than `123`. (@prql-bot, #6675)
- The playground no longer depends on `web-vitals`. `reportWebVitals` was called
  with no argument, and its body is guarded on that argument being a function —
  so the dynamic `import("web-vitals")` inside it never ran. It was Create React
  App boilerplate that outlived the migration to Vite. (@prql-bot, #6233)
- The playground's manifest and `apple-touch-icon` link no longer point at
  `icon192.png`, which was deleted in #543 and returned 404. (@prql-bot, #6448)

**Integrations**:

- The lezer grammar in `grammars/prql-lezer/` now parses the exponent forms the
  compiler accepts: an uppercase `E`, and a sign on a decimal's exponent.
  `1.5e-3` previously parsed as `1.5` minus an identifier `e`, and `1E5` as `1`
  followed by an identifier `E5`. (@prql-bot, #6700)
- The lezer grammar in `grammars/prql-lezer/` parses a parenthesized pipeline
  into a call with arguments, such as `derive x = (distance | in 0..20)`, and no
  longer treats `in` as an infix operator, which PRQL doesn't have. (@prql-bot,
  #6509)
- The KSyntaxHighlighting (Kate) grammar in `grammars/KSyntaxHighlighting/` ends
  a raw string at its closing quote, as the compiler does: it no longer treats
  `\'` or `\\` inside `r'...'` as escapes, or `r'''` as a triple-quoted raw
  string, either of which could carry the string highlight on past the end of
  the string. (@prql-bot, #6501)

- The `prqlc` JS/wasm package now reports an error for an unknown `target`,
  rather than silently compiling to generic SQL. A typo such as
  `opts.target = "sql.postgrez"` previously fell back to `sql.any`, so the
  caller got working-but-wrong SQL with no signal. The C binding already
  propagated this error, as did Python's `rq_to_sql` (but not Python's `compile`
  — see #6303); an unset (empty) `target` still means `sql.any`. (@prql-bot,
  #6238)

- `prqlc.compile` in the Python package now reports which option was invalid,
  rather than a bare `Invalid options`. A typo such as `target="sql.postgrez"`
  raises ``ValueError: Error: target `"sql.postgrez"` not found``, and an
  unknown `display` names both the rejected value and the accepted ones:
  `Invalid display option: "rainbow"; expected one of: plain, ansi_color`.
  `rq_to_sql` already propagated the underlying error through the same
  `convert_options`, so both entry points now surface it. (@prql-bot, #6303)

- The `prqlc` Python package now declares `requires-python = ">=3.10"`. Python
  3.9 reached end-of-life in October 2025 and was never exercised by the test
  matrix, which runs 3.10 and 3.12. The stale `>=3.9` claim also blocked every
  Dependabot update to the binding's Python dependencies, because a pinned
  candidate that itself requires 3.10+ leaves the 3.9 resolution fork
  unsatisfiable. Users still on 3.9 continue to resolve the last release that
  declared support for it. (@prql-bot, #6225)

- The Raku grammar in `grammars/raku/` now parses the exponent forms the
  compiler accepts: an uppercase `E`, and a sign on a decimal's exponent. Its
  `integer` and `float` tokens each spelled the exponent out separately and the
  two had drifted, so `1.5e-3`, `1.5e+3`, `1E10` and `1.5E10` did not parse.
  Both now share one `exponent` token. (@prql-bot, #6366)

- The Raku grammar in `grammars/raku/` now parses a triple-quoted string
  containing the quote character, such as `"""I said "hello"!"""`, and a string
  containing an escaped quote, such as `"\"hello\""` — including the f-string
  and s-string forms, which share the same `escape` token. Both are documented
  PRQL, but the grammar ran a triple-quoted body only up to the first quote
  character, and its `escape` token covered neither `\\` nor an escaped quote.
  (@prql-bot, #6288)

- The lezer grammar in `grammars/prql-lezer/` now parses the bracketed
  `case [...]` form documented in the book, and comparisons such as
  `city == "Calgary" => 0` as a branch condition in either `case [...]` or
  `case {...}`. (@prql-bot, #6621)

- The lezer grammar in `grammars/prql-lezer/` now parses a triple-quoted string
  containing the quote character, such as `"""I said "hello"!"""`, and a string
  containing an escaped quote, such as `"\"hello\""` — including the f-string
  and s-string forms. Both are documented PRQL, but the triple-quoted body ran
  only up to the first quote character, and the `Escape` token covered neither
  `\\` nor an escaped quote. This is the same pair of bugs fixed for the Raku
  grammar in #6288. An escape sequence that directly follows a quote inside a
  triple-quoted string, such as `"""a"\nb"""`, no longer highlights as an error,
  and an r-string holding an unmatched brace, such as `r"{a"`, now highlights as
  an r-string rather than an identifier followed by a plain string. A backslash
  followed by something the compiler doesn't recognize as an escape, such as
  `"\z"`, parses rather than erroring — `prqlc` compiles it to `'z'` — but is
  not highlighted as an escape sequence. (@prql-bot, #6289)

- The lezer grammar in `grammars/prql-lezer/` now parses the unary `!` operator,
  such as `filter !a`, and highlights it as a logic operator. Previously the
  expression parsed to an error node. (@prql-bot, #6425)

- [Prism.js](https://prismjs.com/) (v2 branch) has syntax highlighting for PRQL.
  (@vanillajonathan, #6576)

- `prqlc-c` can now be built for `wasm32-unknown-emscripten`. It previously
  compiled to an empty library on all wasm targets, so C/C++ programs built with
  Emscripten could not use it. (@ywelsch, #6506)

**Internal changes**:

**New Contributors**:

## 0.13.14 — 2026-07-24

0.13.14 has 80 commits from 7 contributors. Selected changes:

**Features**:

- Add a PRQL-native implementation of `append by:name`, which aligns columns by
  name rather than position and works on any dialect. Columns present in one
  relation but not the other are filled with NULL. Supporting this added
  wildcard expansion of relations via their lineage, plus `tuple_uniq` and
  `tuple_reverse`. (@kgutwin, #6046)

**Fixes**:

- Generate `BETWEEN` again. The optimization compared whole `rq::Expr` values,
  including their spans, so the same column referenced at two source positions
  never compared equal and `a >= 5 && a <= 10` was left unoptimized. (@queelius,
  #5738)
- Don't leak a joined branch's sort into the implicit `ORDER BY` that `take`
  generates. A join now retains the left side's order, as documented, rather
  than emitting a column that is no longer in scope once the joined branch is
  materialized as a CTE. (@lukapeschke, #6015)
- Return a compile error instead of panicking when `append` is given relations
  with different numbers of columns, or with incompatible column types.
  (@prql-bot, #6025)
- Set the relation type of `from_text` earlier in the resolver, fixing a crash
  in `infer_type_of_special_func`. (@kgutwin, #6066)
- Give wrapper params unique names when currying through nested `let`-bound
  functions, which previously bound a curried argument to the wrong parameter.
  (@prql-bot, #5979)
- Escape quotes when a string contains both quote characters and one sits at
  each boundary, so formatted output lexes back to the original. (@prql-bot,
  #5987)
- Say "identifier" rather than "string literal" in the `target` error message.
  (@prql-bot, #6081)
- Sync the KSyntaxHighlighting and book highlighters with the std lib, and drop
  a stray sub-rule that wrongly highlighted f-strings. (@prql-bot, #6028, #6095)

**Documentation**:

- Numerous typo, grammar, and stale-content fixes across the book, tutorials,
  bindings docs, and code comments.

**Integrations**:

- Sync the `prqlc` Python type stub with the binding signatures. (@prql-bot,
  #6058)
- Correct `ArgumentException` constructor usage in the .NET binding. (@prql-bot,
  #5954)
- Bump the Elixir NIF's `rustler` crate to 0.38, matching the hex library.
  (@prql-bot, #6078)

**Internal changes**:

- Publish to crates.io with Trusted Publishing. `publish-to-cargo` mints a
  short-lived credential per run through GitHub Actions OIDC instead of reading
  a stored token, so no long-lived publish credential exists. (@max-sixty,
  #6100)
- Update the tend (Claude-powered CI) workflows; most of this release's
  bot-authored fixes were filed by tend.
- Update the Rust toolchain version. (#6073)

## 0.13.13 — 2026-06-14

0.13.13 has 127 commits from 5 contributors. Selected changes:

**Fixes**:

- Correctly resolve wildcards on `this` and carry column aliases through natural
  joins, by fixing how the compiler's internal `tuple_map` applies redirects,
  folds expressions, and propagates aliases. (@kgutwin, #5875, #5877, #5980)
- Resolve identifiers up the parent module chain. (@prql-bot, #5976)
- Return a compiler error instead of panicking in `lookup_cid`. (@prql-bot,
  #5938)
- Catch a panic in the CLI's compile path so the debug log is still written.
  (@kgutwin, #5869)
- Set the minimum `chrono` version to `0.4.40` for compatibility with
  `arrow-arith`. (@prql-bot, #5841)

**Documentation**:

- Numerous typo, grammar, and stale-content fixes across the book, tutorials,
  bindings docs, and code comments.

**Integrations**:

- Fix several FFI defects in the .NET binding that prevented it from working
  correctly on 64-bit platforms or returning more than one diagnostic: map
  `size_t` as `UIntPtr` (was `int`), advance the pointer when iterating the
  messages array, dereference indirect string fields and `Span` / `Location`
  pointers, call `result_destroy` to free native memory, and tighten exception
  types and doc references. Also guard `result_destroy` in `prqlc-c` against a
  null `messages` pointer, which is set on the success path. (@prql-bot, #5848)
- Modernize the .NET binding to net10.0 using `LibraryImport` source generators.
  (@prql-bot, #5850)
- Throw a Java exception instead of panicking in the JNI bindings. (@prql-bot,
  #5934)
- Exit the LSP server only on the `exit` notification, matching the LSP spec.
  (@prql-bot, #6001)

**Internal changes**:

- Update the tend (Claude-powered CI) workflows; most of this release's
  bot-authored fixes were filed by tend.
- Scope release secrets to a protected GitHub environment. (@max-sixty, #5910)
- Replace the internal `tuple_every` helper with a more general `tuple_reduce`.
  (@kgutwin, #5878)
- Update the Rust toolchain version. (#5966)

## 0.13.12 — 2026-04-27

0.13.12 has 81 commits from 10 contributors. Selected changes:

**Language**:

- Remove the deprecated `std.prql_version` function. Use `prql.version` instead,
  which has been the supported replacement since 0.11.1. (@prql-bot, #5806)

**Features**:

- Add a very early `sql.oracle` dialect. It currently only forces identifier
  quoting to accommodate Oracle's case-folding rules; most other features fall
  back to generic SQL. (@julien-pinchelimouroux, #5821)
- Add `date.trunc` function for date truncation. (@happyso, #5729)
- Add `date.now` function for current timestamp. (@happyso, #5721)
- Add `date.diff` function for date differences. (@happyso, #5726)
- Add DuckDB target to the Elixir bindings. (@prql-bot, #5817)

**Fixes**:

- Loosen the `chrono` constraint from `0.4.44` to `0.4` to avoid version
  conflicts with downstream crates such as polars. (@lukapeschke, #5834)
- Correct the SQLite `div_i` formula so integer division returns the right
  result when `|dividend| < |divisor|` (e.g., `1 // 2` now returns `0` instead
  of `-1`). (@queelius, #5736)
- Return an error rather than emitting invalid SQL when `date.trunc` is used
  against SQLite. (@prql-bot, #5733)
- Sync `:duckdb` into the Elixir `PRQL.Native.CompileOptions` target typespec so
  `target: :duckdb` actually reaches the DuckDB dialect. (@prql-bot, #5823)
- Correct the `Vec::from_raw_parts` element type in `prqlc-c` to fix undefined
  behavior in `result_destroy`. (@prql-bot, #5732)
- Prevent panic in `prqlc-macros` by correcting a stale macro name in the panic
  message. (@prql-bot, #5811)
- Align Emacs grammar keywords and regex with the lexer. (@prql-bot, #5795)
- Correct the playground's decimal regex and transforms list in syntax
  highlighting. (@prql-bot, #5788)
- Correct the `aarch64` target path in the Java cross-compilation script.
  (@prql-bot, #5781)

**Documentation**:

- Numerous typo, grammar, and stale-content fixes across the book, tutorials,
  bindings docs, and code comments.

**Integrations**:

- [Kakoune](https://kakoune.org/) 2026.04.12 has syntax highlighting for PRQL.
  (@vanillajonathan)

**Internal changes**:

- Add tend (Claude-powered CI) workflows for autonomous PR review, issue triage,
  CI-failure fixes, and a nightly code-quality sweep. Most of this release's
  bot-authored fixes were filed by tend. (#5727)
- Update the Rust toolchain version. (#5807)
- Switch from mypy to ty for Python type checking. (#5761)

**New Contributors**:

- @happyso, with #5721
- @queelius, with #5736

## 0.13.11 — 2026-03-19

0.13.11 has 75 commits from 7 contributors. Selected changes:

**Features**:

- Add support for `date.to_text` for BigQuery (@segv, #5712)

**Fixes**:

- Prevent panic on bare `*` in `select` (@max-sixty, #5696)
- Handle partial application of transforms in user-defined functions
  (@max-sixty, #5663; reported by @Rafferty97)
- Keep Computes with Aggregate when Filter follows (@max-sixty, #5639; reported
  by @matiastoro)
- Preserve sort before take in CTE (@max-sixty, #5638; reported by @lukapeschke)
- Preserve sort with empty group `{}` (@max-sixty, #5635)
- Return proper error for bare lambda expressions (@max-sixty, #5634)
- Prevent DISTINCT ON internal sorting from leaking past joins (@max-sixty,
  #5633; reported by @annashmatko)
- Fix invalid MSSQL SQL when DISTINCT and FETCH are combined (@max-sixty, #5630)

**Documentation**:

- Editorial tweaks (@richb-hanover, #5645)

**Integrations**:

- [micro](https://micro-editor.github.io/) 2.0.15 has syntax highlighting for
  PRQL. (@vanillajonathan)

**Internal changes**:

- Use chumsky 0.12.0 for all targets (#5659)
- Update rust toolchain version (#5673)
- Fix mdbook admonition syntax for mdBook 0.5 native support (#5649)

**New Contributors**:

- @segv, with #5712

## 0.13.10 — 2025-12-16

0.13.10 completes the npm OIDC publishing fix from 0.13.9.

**Features**:

- Add `read_json` support for DuckDB and ClickHouse (@adamnemecek, #5608)

**Fixes**:

- Fix `text.length` on Snowflake (@priithaamer, #5614)

**Internal changes**:

- Fix npm OIDC publishing by upgrading to Node 24 (@max-sixty, #5619)
- Fix push-web-branch workflow permissions (@max-sixty, #5620)

## 0.13.9 — 2025-12-12

0.13.9 is a re-release of 0.13.8 with fixed npm publishing.

**Internal changes**:

- Use OIDC for npm publishing (@max-sixty, #5609)

## 0.13.8 — 2025-12-12

0.13.8 has 47 commits from 6 contributors. Selected changes:

**Features**:

- Add named parameter support for DuckDB read_parquet (@max-sixty, #5563)

**Fixes**:

- Snowflake interval quoting style (@priithaamer, #5604)
- Return error instead of panicking when window rows/range is not a range
  (@max-sixty, #5603)
- Add ORDER BY fallback for Snowflake window functions (@max-sixty, #5583)
- DISTINCT ON to include wildcard when projection is empty (@max-sixty, #5562)
- Lineage traces through CTEs to source tables (@nightscape, #5581)
- Lineage works with unions (@nightscape, #5550)
- Handle lineage correctly when group pipeline simplifies to non-TransformCall
  (@max-sixty, #5584)
- Return error for join referencing inaccessible table (@max-sixty, #5587)
- Error when table variable used in scalar context (@max-sixty, #5585)
- Improve error messages for missing main pipeline (@max-sixty, #5565)
- Provide clear error for empty tuple/array in from (@max-sixty, #5564)
- Improve error message for negative numbers in transforms (@max-sixty, #5566)

**Documentation**:

- Close HTML comment in sort.md documentation (@max-sixty, #5597)

**Integrations**:

- Add grammar file for Raku (@vanillajonathan, #5576)

**Internal changes**:

- Upgrade mdbook to 0.5.0 (#5568)
- Update macOS runners to version 15 (#5596)
- Remove 2nd person from error messages (#5567)

**New Contributors**:

- @nightscape, with #5550

## 0.13.7 — 2025-11-08

0.13.7 has 8 commits from 6 contributors. Selected changes:

**Fixes**:

- Fix INTERVAL quoting in Redshift (@lukapeschke, #5545)
- Fix support for text.contains in sql.redshift target (@dimtion, #5549)
- Fix division in Redshift produces float (@priithaamer, #5546)
- Use || operator over CONCAT for std.concat in Redshift (@lukapeschke, #5540)

**Web**:

- Bump vite from 7.1.11 to 7.2.0 in playground (#5547)

## 0.13.6 — 2025-11-01

0.13.6 has 40 commits from 6 contributors. Selected changes:

**Features**:

- Add support for Redshift dialect (@priithaamer, #5537)

**Fixes**:

- Fix append regression in 0.13.5 (@priithaamer, #5495)
- Fix s-string escaping (@priithaamer, #5497)
- Filter out attestation manifests in platform verification (@max-sixty, #5509)

**Internal changes**:

- Migrate devcontainer build from QEMU to native ARM64 runners (@max-sixty,
  #5506)
- Migrate from markdown-link-check to lychee (@max-sixty, #5519)
- Use zero-copy slice for binary/hex/octal number parsing (perf improvement,
  @max-sixty, #5488)
- Update rust toolchain version (#5536)
- Do not allow incompatible rust-version dependencies (@eitsupi, #5493)
- Pin typos to v1.37.2 (@max-sixty, #5510)

## 0.13.5 — 2025-10-09

0.13.5 has 237 commits from 14 contributors. Selected changes:

**Features**:

- Support for SQL arrays as `s[...]` syntax (@Robert Valek, #5312)
- Extract SQL column names from s-string tables when possible (@lukapeschke,
  #5310)

**Fixes**:

- Sort step before an aggregate step no longer requires its columns to avoid a
  group by clause error (@julien-pinchelimouroux, #5347)
- Always add quotes on identifiers for Snowflake dialect
  (@julien-pinchelimouroux, #5461)
- Join with table containing column named "source" now works correctly (@Priit
  Haamer, #5468)
- Columns required by sorting are properly redirected (@lukapeschke, #5464)
- Ensure sorts are done on columns of the right table (@lukapeschke, #5338)
- Deduplicate selected items in gen_projection (@lukapeschke, #5305)
- Handle complex append cases (@Elouan Poupard-Cosquer, #5366)
- Improve requirement logic (@Elouan Poupard-Cosquer, #5357)
- Avoid type mismatch with Postgres in append (@Elouan Poupard-Cosquer, #5343)
- Apply column order on CTEs in append (@Elouan Poupard-Cosquer, #5323)

**Documentation**:

- Fix binary literal example (@ftsfranklin, #5475)
- Use correct table in grouping tutorial (@fnuttens, #5332)

**Integrations**:

- TEA 63.3.1, a Qt-based text editor has syntax highlighting for PRQL
  (@vanillajonathan, #5220)
- Micro text editor grammar is now upstream (@vanillajonathan, #5353)
- Add LSP stub (@vanillajonathan, #5197)

**Internal changes**:

- Upgrade parser and lexer to chumsky 0.11, providing a 7x performance
  improvement (#5223, #5476, #5477)
- Set Rust linker on win64, fix build crash (@kgutwin, #5345)
- Integration tests compile all dialects and diff (@kgutwin, #5344)

**New Contributors**:

- @Elouan Poupard-Cosquer, with #5366
- @Priit Haamer, with #5468
- @Robert Valek, with #5312
- @fnuttens, with #5332
- @ftsfranklin, with #5475
- @julien-pinchelimouroux, with #5347

## 0.13.4 — 2025-03-26

0.13.4 is a small bugfix release.

It has 57 commits from 10 contributors. Selected changes (in particular, a few
bugfixes aren't listed here):

**Integrations**:

- Add syntax highlight file for KSyntaxHighlighting. (@vanillajonathan, #5177)
- Add syntax highlight file for Vim. (@vanillajonathan, #5185)
- Add syntax highlight file for GNU Emacs. (@vanillajonathan, #5189)
- [Kakoune](https://kakoune.org/), a terminal-based text editor has syntax
  highlighting for PRQL. (@vanillajonathan)
- [Neovim](https://neovim.io/) 0.11 has syntax highlighting for PRQL.
  (@vanillajonathan)

## 0.13.3 — 2025-01-25

0.13.3 is a small release containing a few bug fixes and improvements. It has 86
commits from 10 contributors. Selected changes:

**Fixes**:

- Sort steps in sub-pipelines no longer cause a column lookup error
  (@lukapeschke, #5066)
- Dereferencing of sort columns when rendering SQL now done in context of main
  pipeline (@kgutwin, #5098)

**New Contributors**:

- @lukapeschke, with #5066

## 0.13.2

0.13.2 is a tiny release to fix an issue publishing 0.13.1 to crates.io.

## 0.13.1

0.13.1 is a small release containing a few bug fixes and improvements. Velocity
has slowed down a bit in recent months, we're still hoping to finish the new
resolver and the new formatter in the near future.

It has 97 commits from 10 contributors. Selected changes:

**Features**:

- Add a option to the experimental documentation generator to output the docs in
  HTML format. The option is given using the `--format=html` option.
  (@vanillajonathan, 4791)

- The version of the library is now read from `git describe`. This doesn't
  affect libraries built on git tags (such as our releases), only those built
  when developing. When reporting bugs, this helps identify the exact version.
  (@max-sixty & @m-span, #4804)

**Fixes**:

- Raw strings (`r"..."`) are retained through `prqlc fmt` (@max-sixty, #4848)

- Strings containing an odd contiguous number of quotes are now delimited by an
  odd number of quotes when being formatted. The previous implementation would
  use an even number, which is invalid PRQL. (@max-sixty, #4850)

- A few more keywords are quoted, such as `user`, which is a reserved keyword in
  PostgreSQL. (@max-sixty)

## 0.13.0 — 2024-07-25

0.13.0 brings a new debug logging framework, a big refactor of the parser, a new
highlighter, an `**` operator for exponentiation, a few bug fixes, and lots of
other changes. It has 153 commits from 11 contributors.

Our work continues on rewriting the resolver and completing `prqlc fmt`.

Selected changes:

**Language**:

- Parentheses are always required around pipelines, even within tuples. For
  example:

  ```prql no-eval
  from artists
  # These parentheses are now required
  derive {a=(b | math.abs)}
  # No change — doesn't affect expressions or function calls without pipelines
  derive {x = 3 + 4}
  ```

  This is a small breaking change. The new behavior matches the existing
  documentation. (@max-sixty, #4775)

- A new `**` operator for exponentiation. (@aljazerzen & @max-sixty, #4125)

**Features**:

- `prqlc compile --debug-log=log.html` will generate an HTML file with a
  detailed log of the compilation process. (@aljazerzen, #4646)
- Added `prqlc debug json-schema` command to auto-generate JSON Schema
  representations of commonly exposed IR types such as PL and RQ. (@kgutwin,
  #4698)
- Add documentation comments to the output of the documentation generator.
  (@vanillajonathan, #4729)
- Add CLI syntax highlighting to `prqlc`. You can try it as
  `prqlc experimental highlight example.prql`. (@vanillajonathan, #4755)

**Fixes**:

- Using `in` with an empty array pattern (e.g. `expr | in []`) will now output a
  constant `false` condition instead of an `expr IN ()`, which is syntactically
  invalid in some SQL dialects (@Globidev, #4598)

**Integrations**:

- The Snap package previously released on the edge channel is now released on
  the stable channel. (@vanillajonathan, #4784)

**Internal changes**:

- Major reorganization of `prqlc-parser` — `prqlc-ast` is merged into
  `prqlc-parser`, and `prqlc-parser`'s files are rearranged, including its
  exports. This is part of an effort to modularize the compiler by stage,
  reducing the amount of context that's required to understand a single stage.
  There will likely be some further changes (more detail in the PR description).
  (@m-span, #4634)
  - This is a breaking change for any libraries that depend on `prqlc-parser`
    (which should be fairly rare).

- Renamed `prql-compiler-macros` to `prqlc-macros` for consistency with other
  crates (@max-sixty, #4565)

- `prql-compiler`, the old name for `prqlc`, is removed as a facade to `prqlc`.
  It had been deprecated for a few versions and will no longer be updated.
  (@max-sixty)

- New benchmarks (@max-sixty, #4654)

**New Contributors**:

- @Globidev, with #4598

## 0.12.2 — 2024-06-10

0.12.2 is a very small release which renames `prql-js` to `prqlc-js` to match
our standard naming scheme. Within node the package is imported as `prqlc`.

It also fixes a mistake in the `prqlc-python` release pipeline.

## 0.12.1 — 2024-06-09

0.12.1 is a tiny hotfix release which fixes how intra-prql crate dependencies
were specified.

## 0.12.0 — 2024-06-08

0.12.0 contains a few months of smaller features. Our focus has been on
rewriting the resolver, an effort that is still ongoing.

It has 239 commits from 12 contributors. Selected changes (most are not listed
here, possibly we should be more conscientious about adding them...):

**Features**:

- Add `prqlc lex` command to the CLI (@max-sixty)
- Add `prqlc debug lineage` command to the CLI, creating an expression lineage
  graph from a query (@kgutwin, #4533)
- Initial implementation of an experimental documentation generator that
  generates Markdown documentation from `.prql` files. (@vanillajonathan,
  #4152).
- Join's `side` parameter can take a reference that resolves to a literal (note:
  this is an experimental feature which may change in the future) (@kgutwin,
  #4499)

**Fixes**:

- Support expressions on left hand side of `std.in` operator. (@kgutwin, #4498)
- Prevent panic for `from {}` and `std` (@m-span, #4538)

**Web**:

- The `browser` dist files are now built with `wasm-pack`'s `web` target. As a
  result, they should be usable as ES Modules, through JS CDNs, and for example
  with Observable Framework (@srenatus, #4274).

**Integrations**:

- The syntax highlighter package for Sublime Text is now
  [published](https://packagecontrol.io/packages/PRQL) (@vanillajonathan).
- The
  [VSCode Great Icons](https://marketplace.visualstudio.com/items?itemName=emmanuelbeziat.vscode-great-icons)
  icon pack extension shows a database icon for `.prql` files. (@EmmanuelBeziat)
- [Tokei](https://github.com/XAMPPRocky/tokei), a source lines of code counter
  now has support for `.prql` files. (@vanillajonathan)
- Add syntax highlight file for the [micro](https://micro-editor.github.io/)
  text editor. (@vanillajonathan)

**New Contributors**:

- @srenatus, with #4274
- @jacquayj, with #4332
- @pdelewski, with #4337
- @m-span, with #4422
- @kgutwin, with #4498

## 0.11.4 — 2024-02-25

0.11.4 is a hotfix release, fixing a CI issue that caused the CLI binaries to be
built without the `cli` feature.

## 0.11.3 — 2024-02-10

0.11.3 is a very small release, mostly a rename of the Python bindings.

The release has 13 commits from 4 contributors.

**Internal changes**:

- As part of making our names more consistent, the Python bindings are renamed.
  `prql-python` becomes a package published and importable as `prqlc`. The
  internal Rust crate is named `prqlc-python`.

## 0.11.2 — 2024-02-07

0.11.2 contains lots of internal changes, lots of syntax highlighting, and the
beginning of `lutra`, a query runner.

This release has 122 commits from 9 contributors. Selected changes:

**Features**:

- Initial implementation of `lutra`, a query runner. (@aljazerzen, #4182, #4174,
  #4134)
- `prqlc fmt` works on projects with multiple files. (@max-sixty, #4028)

**Fixes**:

- Reduce stack memory usage (@aljazerzen, #4103)

**Integrations**:

- Add syntax highlight file for GtkSourceView. (@vanillajonathan, #4062)
- Add syntax highlight file for CotEditor. (@vanillajonathan)
- Add syntax highlight file for Sublime Text. (@vanillajonathan, #4127)
- [sloc](https://github.com/flosse/sloc), a source lines of code counter now has
  support for `.prql` files. (@vanillajonathan)

**Internal changes**:

- `prql-compiler` has been renamed to `prqlc`, and we've established a more
  consistent naming scheme. The existing crate will still be published,
  re-exporting `prqlc`, so no dependencies will break. A future version will add
  a deprecation warning.
- The `prqlc-clib` crate was renamed to `prqlc-c`, and associated artifacts were
  renamed. We're trying to make names consistent (ideally for the final time!),
  and have a plan to rename some other bindings. (@max-sixty, #4077)
- Add lots of whitespace items to the lexer, in preparation for the completion
  of `prqlc fmt` (@max-sixty, #4109, #4105)
- Table declarations (@aljazerzen, #4126)

**New Contributors**:

- @kaspermarstal, with #4124

## 0.11.1 — 2023-12-26

0.11.1 fixes a couple of small bugs; it comes a few days after 0.11.

This release has 16 commits from 6 contributors. Selected changes:

**Features**:

- Infer the type of array literals to be the union of types of its items.
  (@aljazerzen, #3989)
- `prql` module is added and the `prql_version` function is renamed to the
  `prql.version` function. The old `prql_version` function is deprecated and
  will be removed in the future release. (@eitsupi, #4006)

**Fixes**:

- Do not compile to `DISTINCT ON` when `take n` is used with `group` for the
  targets `clickhouse`, `duckdb` and `postgres`. (@PrettyWood, #3988)
- Fix `take` n rows for `mssql` dialect by switching from TOP to FETCH
  (@PrettyWood, #3994)

## 0.11.0 — 2023-12-19

0.11.0 introduces new `date`, `text` & `math` modules with lots of standard
functions, including a new `date.to_text` function. It contains a few bugs
fixes, and lots of internal improvements to the compiler.

This release has 119 commits from 9 contributors. Selected changes:

**Language**:

- _Breaking_: `group`'s `by` columns are now excluded from the partition.
  (#3490)
- _Breaking_: `round` is now in the `math` module and needs to be called via
  `math.round`. (#3928)
- _Breaking_: `lower` and `upper` are now in the `text` module and need to be
  called via `text.lower` and `text.upper`. (#3913, #3973)

**Features**:

- The `std.in` function now supports a list of values (@PrettyWood, #3883)
- Most standard mathematical functions are now supported: `abs`, `floor`,
  `ceil`, `pi`, `exp`, `ln`, `log10`, `log`, `sqrt`, `degrees`, `radians`,
  `cos`, `acos`, `sin`, `asin`, `tan`, `atan`, `pow` and `round`.\
  Those functions are in the `math` module (@PrettyWood, #3909, #3916 & 3928)
- Most standard string functions are now supported: `ltrim`, `rtrim`, `trim`,
  `length`, `extract`, `replace`. Utility functions `starts_with`, `contains`
  and `ends_with` are also available.\
  Those functions are in the `text` module (@PrettyWood, #3913, #3973)
- Formatting a date to a text is now available for Clickhouse, DuckDB, MySQL,
  MSSQL and Postgres. A new `date` module has been added with the `to_text`
  function (@PrettyWood, #3951, #3954 & #3955)

**Fixes**:

- Fix an issue with arithmetic precedence (@max-sixty, #3846)
- `+` and `-` can be used after a cast (@PrettyWood, #3923)
- The [Lezer](https://lezer.codemirror.net/) grammar had plenty of improvements
  and fixes. (@vanillajonathan)

**Web**:

- The Playground now uses [Vite](https://vitejs.dev/). (@vanillajonathan)

**Internal changes**:

- Bump `prql-compiler`'s MSRV to 1.70.0 (@eitsupi, #3876)

**New Contributors**:

- @PrettyWood, with #3883

## 0.10.1 — 2023-11-14

0.10.1 is a small release containing some internal fixes of the compiler.

This release has 36 commits from 7 contributors. Selected changes:

**Features**:

- The `std.sql.read_csv` function and the `std.sql.read_parquet` function
  supports the `sql.glaredb` target. (@eitsupi, #3749)

**Fixes**:

- Fix the bug of compiling to `DISTINCT ON` when `take 1` is used with
  `group by` for the targets `sql.clickhouse`, `sql.duckdb` and `sql.postgres`.
  (@aljazerzen, #3792)

**Integrations**:

- Enable integration tests for GlareDB. (@eitsupi, #3749)
- [trapd00r/LS_COLORS](https://github.com/trapd00r/LS_COLORS), a collection of
  LS_COLORS definitions colorizes `.prql` files. (@vanillajonathan)
- [vivid](https://github.com/sharkdp/vivid), a themeable LS_COLORS generator
  colorizes `.prql` files. (@vanillajonathan)
- [colorls](https://github.com/athityakumar/colorls), displays `.prql` files
  with a database icon. (@vanillajonathan)
- [Emoji File Icons](https://marketplace.visualstudio.com/items?itemName=mightbesimon.emoji-icons),
  a VS Code extension displays `.prql` files with a database emoji icon.
  (@vanillajonathan)
- [eza](https://eza.rocks/), a modern ls replacement colorizes `.prql` files.
  (@vanillajonathan)
- [lsd](https://github.com/lsd-rs/lsd), next gen ls command displays `.prql`
  files with a database icon. (@vanillajonathan)

## 0.10.0 — 2023-10-26

0.10.0 contains lots of small improvements, including support for new types of
literal notation, support for `read_*` functions in more dialects, playground
improvements, and a better Lezer grammar (which we're planning on using for a
Jupyter extension).

This release has 155 commits from 9 contributors. Selected changes:

**Language**:

- _Breaking:_ Case syntax now uses brackets `[]` rather than braces `{}`. To
  convert previous PRQL queries to this new syntax simply change `case { ... }`
  to `case [ ... ]`. (@AaronMoat, #3517)

**Features**:

- _Breaking_: The `std.sql.read_csv` function is now compiled to `read_csv` by
  default. Please set the target `sql.duckdb` to use the DuckDB's
  `read_csv_auto` function as previously. (@eitsupi, #3599)
- _Breaking_: The `std.every` function is renamed to `std.all` (@aljazerzen,
  #3703)
- The `std.sql.read_csv` function and the `std.sql.read_parquet` function
  supports the `sql.clickhouse` target. (@eitsupi, #1533)
- Add `std.prql_version` function to return PRQL version (@hulxv, #3533)
- A new type `anytype` is added. (@aljazerzen, #3703)
- Add support for hex escape sequences in strings. Example `"Hello \x51"`.
  (@vanillajonathan, #3568)
- Add support for long Unicode escape sequences. Example `"Hello \u{01F422}"`.
  (@vanillajonathan, #3569)
- Add support for binary numerical notation. Example
  `filter status == 0b1111000011110000`. (@vanillajonathan, #3661)
- Add support for hexadecimal numerical notation. Example
  `filter status == 0xff`. (@vanillajonathan, #3654)
- Add support for octal numerical notation. Example `filter status == 0o777`.
  (@vanillajonathan, #3672)
- New compile target `sql.glaredb` for [GlareDB](https://docs.glaredb.com/) and
  integration tests for it (However, there is a bug in the test and it is
  currently not running). (@universalmind303, @scsmithr, @eitsupi, #3669)

**Web**:

- Allow cmd-/ (Mac) or ctrl-/ (Windows) to toggle comments in the playground
  editor (@AaronMoat, #3522)

- Limit maximum height of the playground editor's error panel to avoid taking
  over whole screen (@AaronMoat, #3524)

- The playground now uses [Vite](https://vitejs.dev/) (@vanillajonathan).

**Integrations**:

- Add a CLI command `prqlc collect` to collect a project's modules into a single
  file (@aljazerzen, #3739)
- Add a CLI command `prqlc debug expand-pl` to parse & and expand into PL
  without resolving (@aljazerzen, #3739)
- Bump `prqlc`'s MSRV to 1.70.0 (@eitsupi, #3521)
- [Pygments](https://pygments.org/), a syntax highlighting library now has
  syntax highlighting for PRQL. (@vanillajonathan, #3564)
- [chroma](https://github.com/alecthomas/chroma), a syntax highlighting library
  written in Go and used by the static website generator
  [Hugo](https://gohugo.io/). (@vanillajonathan, #3597)
- [scc](https://github.com/boyter/scc), a source lines of code counter now has
  support for `.prql` files. (@vanillajonathan)
- [gcloc](https://github.com/JoaoDanielRufino/gcloc) a source lines of code
  counter now has support for `.prql` files. (@vanillajonathan)
- [cloc](https://github.com/AlDanial/cloc) a source lines of code counter now
  has support for `.prql` files. (@AlDanial)
- [gocloc](https://github.com/hhatto/gocloc) a source lines of code counter now
  has support for `.prql` files. (@vanillajonathan)
- [The Quarto VS Code extension](https://marketplace.visualstudio.com/items?itemName=quarto.quarto)
  supports editing PRQL code blocks
  ([`prqlr`](https://prql-lang.org/book/project/bindings/r.html) is required to
  render Quarto Markdown with PRQL code blocks). (@jjallaire)

**Internal**:

- Rename some of the internal crates, and refactored their paths in the repo.
  (@aljazerzen, #3683).
- Add a `justfile` for developers who prefer that above our `Taskfile.yaml`
  (@aljazerzen, #3681)

**New Contributors**:

- @hulxv, with #3533
- @AaronMoat, with #3522
- @jangorecki, with #3634

## 0.9.5 — 2023-09-16

0.9.5 adds a line-wrapping character, fixes a few bugs, and improves our CI. The
release has 77 commits from 8 contributors. Selected changes are below.

Look out for some conference talks coming up over the next few weeks, including
[QCon SF on Oct 2](https://qconsf.com/presentation/oct2023/prql-simple-powerful-pipelined-sql-replacement)
and
[date2day on Oct 12](https://www.data2day.de/veranstaltung-21353-0-prql-a-modern-language-for-data-transformation.html).

**Language**:

- A new line-wrapping character, for lines that are long and we want to break up
  into multiple physical lines. This is slightly different from from many
  languages — it's on the subsequent line:

  ```prql no-eval
  from artists
  select is_europe =
  \ country == "DE"
  \ || country == "FR"
  \ || country == "ES"
  ```

  This allows for easily commenting out physical lines while maintaining a
  correct logical line; for example:

  ```diff
  from artists
  select is_europe =
  \ country == "DE"
  \ || country == "FR"
  \ || country == "FR"
  -\ || country == "ES"
  +#\ || country == "ES"
  ```

  (@max-sixty, #3408)

**Fixes**:

- Fix stack overflow on very long queries in Windows debug builds (@max-sixty,
  #2908)

- Fix panic when unresolved lineage appears in group or window (@davidot, #3266)

- Fix a corner-case in handling precedence, and remove unneeded parentheses in
  some outputs (@max-sixty, #3472)

**Web**:

- Compiler panics are now printed to the console (@max-sixty, #3446)

**Integrations**:

- [Ace](https://ace.c9.io/), the JavaScript code editor now has syntax
  highlighting for PRQL. (@vanillajonathan, #3493)

**Internal changes**:

- Simplify & speed up lexer (@max-sixty, #3426, #3418)

**New Contributors**:

- @davidot, with #3450

## 0.9.4 — 2023-08-24

0.9.4 is a small release with some improvements and bug fixes in the compiler
and `prqlc`. And, the documentation and CI are continually being improved.

This release has 110 commits from 9 contributors. Selected changes:

**Features**:

- Strings can be delimited with any odd number of quote characters. The logic
  for lexing quotes is now simpler and slightly faster. Escapes in
  single-quote-delimited strings escape single-quotes rather than double-quotes.
  (@max-sixty, #3274)

**Fixes**:

- S-strings within double braces now parse correctly (@max-sixty, #3265)

**Documentation**:

- New docs for strings (@max-sixty, #3281)

**Web**:

- Improve syntax highlighting for numbers in the book & website (@max-sixty,
  #3261)
- Add ClickHouse integration to docs (@max-sixty, #3251)

**Integrations**:

- `prqlc` no longer displays a prompt when piping a query into its stdin
  (@max-sixty, #3248).
- Add a minimal example for use `prql-lib` with Zig (@vanillajonathan, #3372)

**Internal changes**:

- Overhaul our CI to run a cohesive set of tests depending on the specific
  changes in the PR, and elide all others. This cuts CI latency to less than
  three minutes for most changes, and enables GitHub's auto-merge to wait for
  all relevant tests. It also reduces the CI time on merging to main, by moving
  some tests to only run on specific path changes or on our nightly run.

  We now have one label we can add to PRs to run more tests — `pr-nightly`.
  (@max-sixty, #3317 & others).

- Auto-merge PRs for backports or pre-commit updates (@max-sixty, #3246)
- Add a workflow to create an issue when the scheduled nightly workflow fails
  (@max-sixty, #3304)

**New Contributors**:

- @FinnRG, with #3292
- @sitiom, with #3353

## 0.9.3 — 2023-08-02

0.9.3 is a small release, with mostly documentation, internal, and CI changes.

This release has 85 commits from 10 contributors.

We'd like to welcome @not-my-profile as someone who has helped with lots of
internal refactoring in the past couple of weeks.

**New Contributors**:

- @vthriller, with #3171
- @postmeback, with #3216

## 0.9.2 — 2023-07-25

0.9.2 is a hotfix release to fix an issue in the 0.9.0 & 0.9.1 release
pipelines.

## 0.9.1 — 2023-07-25

0.9.1 is a hotfix release to fix an issue in the 0.9.0 release pipeline.

## 0.9.0 — 2023-07-24

0.9.0 is probably PRQL's biggest ever release. We have dialect-specific
standard-libraries, a regex operator, an initial implementation of multiple-file
projects & modules, lots of bug fixes, and many many internal changes.

We've made a few backward incompatible syntax changes. Most queries will work
with a simple find/replace; see below for details.

The release has 421 commits from 12 contributors.

A small selection of the changes:

**Language**:

- The major breaking change is a new syntax for lists, which have been renamed
  to _tuples_, and are now represented with braces `{}` rather than brackets
  `[]`.

  To convert previous PRQL queries to this new syntax simply change `[ ... ]` to
  `{ ... }`.

  We made the syntax change to incorporate arrays. Almost every major language
  uses `[]` for arrays. We are adopting that convention — arrays use `[]`,
  tuples will use `{}`. (Though we recognize that `{}` for tuples is also rare
  (Hi, Erlang!), but didn't want to further load parentheses with meaning.)

  Arrays are conceptually similar to columns — their elements have a single
  type. Array syntax can't contain assignments.

  As part of this, we've also formalized tuples as containing both individual
  items (`select {foo, baz}`), and assignments (`select {foo=bar, baz=fuz}`).

- Some significant changes regarding SQL dialects:
  - Operators and functions can be defined on per-dialect basis. (@aljazerzen,
    #2681)
  - _Breaking_: The `sql.duckdb` target supports DuckDB 0.8 (@eitsupi, #2810).
  - _Breaking_: The `sql.hive` target is removed (@eitsupi, #2837).

- New arithmetic operators. These compile to different function or operator
  depending on the target.
  - _Breaking_: Operator `/` now always performs floating division (@aljazerzen,
    #2684). See the
    [Division docs](https://prql-lang.org/book/reference/syntax/operators.html#division-and-integer-division)
    for details.

  - Truncated integer division operator `//` (@aljazerzen, #2684). See the
    [Division docs](https://prql-lang.org/book/reference/syntax/operators.html#division-and-integer-division)
    for details.

  - Regex search operator `~=` (@max-sixty, #2458). An example:

    ```prql no-eval
    from tracks
    filter (name ~= "Love")
    ```

    ...compiles to;

    ```sql
    SELECT
      *
    FROM
      tracks
    WHERE
      REGEXP(name, 'Love')
    ```

    ...though the exact form differs by dialect; see the
    [Regex docs](https://prql-lang.org/book/reference/syntax/operators.html#regex)
    for more details.

- New aggregation functions: `every`, `any`, `average`, and `concat_array`.
  _Breaking:_ Remove `avg` in favor of `average`.

- _Breaking:_ We've changed our function declaration syntax to match other
  declarations. Functions were one of the first language constructs in PRQL, and
  since then we've added normal declarations there's no compelling reason for
  functions to be different.

  ```prql no-eval
  let add = a b -> a + b
  ```

  Previously, this was:

  ```prql no-eval
  func add a b -> a + b
  ```

- Experimental modules, which allow importing declarations from other files.
  Docs are forthcoming.

- Relation literals create a relation (a "table") as an _array_ of _tuples_.
  This example demonstrates the new syntax for arrays `[]` and tuples `{}`.
  (@aljazerzen, #2605)

  ```prql no-eval
  from [{a=5, b=false}, {a=6, b=true}]
  filter b == true
  select a
  ```

- `this` can be used to refer to the current pipeline, for situations where
  plain column name would be ambiguous:

  ```prql no-eval
  from x
  derive sum = my_column
  select this.sum   # does not conflict with `std.sum`
  ```

  Within a `join` transform, there is also a reference to the right relation:
  `that`.

- _Breaking:_ functions `count`, `rank` and `row_number` now require an argument
  of the array to operate on. In most cases you can directly replace `count`
  with `count this`. The `non_null` argument of `count` has been removed.

**Features**:

- We've changed how we handle colors.

  `Options::color` is deprecated and has no effect. Code which consumes
  `prql_compiler::compile` should instead accept the output with colors and use
  a library such as `anstream` to handle the presentation of colors. To ensure
  minimal disruption, `prql_compiler` will currently strip color codes when a
  standard environment variable such as `CLI_COLOR=0` is set or when it detects
  `stderr` is not a TTY.

  We now use the [`anstream`](https://github.com/rust-cli/anstyle) library in
  `prqlc` & `prql-compiler`.

  (@max-sixty, #2773)

- `prqlc` can now show backtraces when the standard backtrace env var
  (`RUST_BACKTRACE`) is active. (@max-sixty, #2751)

**Fixes**:

- Numbers expressed with scientific notation — `1e9` — are now handled correctly
  by the compiler (@max-sixty, #2865).

**Integrations**:

- prql-python now provides type hints (@philpep, #2912)

**Internal changes**:

- Annotations in PRQL. These have limited support but are currently used to
  specify binding strengths. They're modeled after Rust's annotations, but with
  `@` syntax, more similar to traditional decorators. (#2729)

  ```prql no-eval
  @{binding_strength=11}
  let mod = l r -> s"{l} % {r}"
  ```

- Remove BigQuery's special handling of quoted identifiers, now that our module
  system handles its semantics (@max-sixty, #2609).

- ClickHouse is tested in CI (@eitsupi, #2815).

**New Contributors**:

- @maxmcd, with #2533
- @khoa165, with #2876
- @philpep, with #2912
- @not-my-profile, with #2971

## 0.8.1 — 2023-04-29

0.8.1 is a small release with a new `list-targets` command in `prqlc`, some
documentation improvements, and some internal improvements.

This release has 41 commits from 8 contributors.

From the broader perspective of the project, we're increasing the relative
prioritization of it being easy for folks to actually use PRQL — either with
existing tools, or a tool we'd build. We'll be thinking about & discussing the
best way to do that over the next few weeks.

## 0.8.0 — 2023-04-14

0.8.0 renames the `and` & `or` operators to `&&` & `||` respectively,
reorganizes the Syntax section in the book, and introduces `read_parquet` &
`read_csv` functions for reading files with DuckDB.

This release has 38 commits from 8 contributors. Selected changes:

**Features**:

- Rename `and` to `&&` and `or` to `||`. Operators which are symbols are now
  consistently infix, while "words" are now consistently functions (@aljazerzen,
  #2422).

- New functions `read_parquet` and `read_csv`, which mirror the DuckDB
  functions, instructing the database to read from files (@max-sixty, #2409).

## 0.7.1 — 2023-04-03

0.7.1 is a hotfix release to fix `prql-js`'s `npm install` behavior when being
installed as a dependency.

This release has 17 commits from 4 contributors.

## 0.7.0 — 2023-04-01

0.7.0 is a fairly small release in terms of new features, with lots of internal
improvements, such as integration tests with a whole range of DBs, a blog post
on Pi day, RFCs for a type system, and more robust language bindings.

There's a very small breaking change to the Rust API, hence the minor version
bump.

Here's our April 2023 Update, from our
[Readme](https://github.com/PRQL/prql/blob/main/README.md):

> ### April 2023 update
>
> PRQL is being actively developed by a growing community. It's ready to use by
> the intrepid, either as part of one of our supported extensions, or within
> your own tools, using one of our supported language bindings.
>
> PRQL still has some minor bugs and some missing features, and probably is only
> ready to be rolled out to non-technical teams for fairly simple queries.
>
> Here's our current [Roadmap](https://prql-lang.org/roadmap/) and our
> [Milestones.](https://github.com/PRQL/prql/milestones)
>
> Our immediate focus for the code is on:
>
> - Building out the next few big features, including
>   [types](https://github.com/PRQL/prql/pull/1964) and
>   [modules](https://github.com/PRQL/prql/pull/2129).
> - Ensuring our supported features feel extremely robust; resolving any
>   [priority bugs](https://github.com/PRQL/prql/issues?q=is%3Aissue+is%3Aopen+label%3Abug+label%3Apriority).
>
> We're also spending time thinking about:
>
> - Making it really easy to start using PRQL. We're doing that by building
>   integrations with tools that folks already use; for example our VS Code
>   extension & Jupyter integration. If there are tools you're familiar with
>   that you think would be open to integrating with PRQL, please let us know in
>   an issue.
> - Making it easier to contribute to the compiler. We have a wide group of
>   contributors to the project, but contributions to the compiler itself are
>   quite concentrated. We're keen to expand this;
>   [#1840](https://github.com/PRQL/prql/issues/1840) for feedback.

---

The release has 131 commits from 10 contributors. Particular credit goes to to
@eitsupi & @jelenkee, who have made significant contributions, and
@vanillajonathan, whose prolific contribution include our growing language
bindings.

A small selection of the changes:

**Features**:

- `prqlc compile` adds `--color` & `--include-signature-comment` options.
  (@max-sixty, #2267)

**Web**:

- Added the PRQL snippets from the book to the
  [Playground](https://prql-lang.org/playground/) (@jelenkee, #2197)

**Internal changes**:

- _Breaking_: The `compile` function's `Options` now includes a `color` member,
  which determines whether error messages use ANSI color codes. This is
  technically a breaking change to the API. (@max-sixty, #2251)
- The `Error` struct now exposes the `MessageKind` enum. (@vanillajonathan,
  #2307)
- Integration tests run in CI with DuckDB, SQLite, PostgreSQL, MySQL and SQL
  Server (@jelenkee, #2286)

**New Contributors**:

- @k-nut, with #2294

## 0.6.1 — 2023-03-12

0.6.1 is a small release containing an internal refactoring and improved
bindings for C, PHP & .NET.

This release has 54 commits from 6 contributors. Selected changes:

**Fixes**:

- No longer incorrectly compile to `DISTINCT` when a `take 1` refers to a
  different set of columns than are in the `group`. (@max-sixty, with thanks to
  @cottrell, #2109)
- The version specification of the dependency Chumsky was bumped from `0.9.0` to
  `0.9.2`. `0.9.0` has a bug that causes an infinite loop. (@eitsupi, #2110)

**Documentation**:

- Add a policy for which bindings are supported / unsupported / nascent. See
  <https://prql-lang.org/book/project/bindings/index.html> for more details
  (@max-sixty, #2062) (@max-sixty, #2062)

**Integrations**:

- [prql-lib] Added C++ header file. (@vanillajonathan, #2126)

**Internal changes**:

- Many of the items that were in the root of the repo have been aggregated into
  `web` & `bindings`, simplifying the repo's structure. There's also `grammars`
  & `packages` (@max-sixty, #2135, #2117, #2121).

## 0.6.0 — 2023-03-08

0.6.0 introduces a rewritten parser, giving us the ability to dramatically
improve error messages, renames `switch` to `case` and includes lots of minor
improvements and fixes. It also introduces `loop`, which compiles to
`WITH RECURSIVE`, as a highly experimental feature.

There are a few cases of breaking changes, including switching `switch` to
`case`, in case that's confusing. There are also some minor parsing changes
outlined below.

This release has 108 commits from 11 contributors. Selected changes:

**Features**:

- Add a (highly experimental) `loop` language feature, which translates to
  `WITH RECURSIVE`. We expect changes and refinements in upcoming releases.
  (#1642, @aljazerzen)
- Rename the experimental `switch` function to `case` given it more closely
  matches the traditional semantics of `case`. (@max-sixty, #2036)
- Change the `case` syntax to use `=>` instead of `->` to distinguish it from
  function syntax.
- Convert parser from pest to Chumsky (@aljazerzen, #1818)
  - Improved error messages, and the potential to make even better in the
    future. Many of these improvements come from error recovery.
  - String escapes (`\n \t`).
  - Raw strings that don't escape backslashes.
  - String interpolations can only contain identifiers and not any expression.
  - Operator associativity has been changed from right-to-left to left-to-right
    to be more similar to other conventional languages.
  - `and` now has a higher precedence than `or` (of same reason as the previous
    point).
  - Dates, times and timestamps have stricter parsing rules.
  - `let`, `func`, `prql`, `case` are now treated as keywords.
  - Float literals without fraction part are not allowed anymore (`1.`).
- Add a `--format` option to `prqlc parse` which can return the AST in YAML
  (@max-sixty, #1962)
- Add a new subcommand `prqlc jinja`. (@aljazerzen, #1722)
- _Breaking_: prql-compiler no longer passes text containing `{{` & `}}` through
  to the output. (@aljazerzen, #1722)

  For example, the following PRQL query

  ```prql no-eval
  from {{foo}}
  ```

  was compiled to the following SQL previously, but now it raises an error.

  ```sql
  SELECT
    *
  FROM
    {{ foo }}
  ```

  This pass-through feature existed for integration with dbt.

  We're again considering how to best integrate with dbt, and this change is
  based on the idea that the jinja macro should run before the PRQL compiler.

  If you're interested in dbt integration, subscribe or 👍 to
  <https://github.com/dbt-labs/dbt-core/pull/5982>.

- A new compile target `"sql.any"`. When `"sql.any"` is used as the target of
  the compile function's option, the target contained in the query header will
  be used. (@aljazerzen, #1995)
- Support for SQL parameters with similar syntax (#1957, @aljazerzen)
- Allow `:` to be elided in timezones, such as `0800` in
  `@2020-01-01T13:19:55-0800` (@max-sixty, #1991).
- Add `std.upper` and `std.lower` functions for changing string casing
  (@Jelenkee, #2019).

**Fixes**:

- `prqlc compile` returns a non-zero exit code for invalid queries. (@max-sixty,
  #1924)
- Identifiers can contain any alphabetic unicode characters (@max-sixty, #2003)

**Documentation**:

- Operator precedence (@aljazerzen, #1818)
- Error messages for invalid queries are displayed in the book (@max-sixty,
  #2015)

**Integrations**:

- [prql-php] Added PHP bindings. (@vanillajonathan, #1860)
- [prql-dotnet] Added .NET bindings. (@vanillajonathan, #1917)
- [prql-lib] Added C header file. (@vanillajonathan, #1879)
- Added a workflow building a `.deb` on each release. (Note that it's not yet
  published on each release). (@vanillajonathan, #1883)
- Added a workflow building a `.rpm` on each release. (Note that it's not yet
  published on each release). (@vanillajonathan, #1918)
- Added a workflow building a Snap package on each release. (@vanillajonathan,
  #1881)

**Internal changes**:

- Test that the output of our nascent autoformatter can be successfully compiled
  into SQL. Failing examples are now clearly labeled. (@max-sixty, #2016)
- Definition files have been added to configure
  [Dev Containers](https://containers.dev/) for Rust development environment.
  (@eitsupi, #1893, #2025, #2028)

**New Contributors**:

- @linux-china, with #1971
- @Jelenkee, with #2019

## 0.5.2 — 2023-02-18

0.5.2 is a tiny release to fix an build issue in yesterday's `prql-js` 0.5.1
release.

This release has 7 commits from 2 contributors.

**New Contributors**:

- @matthias-Q, with #1873

## 0.5.1 — 2023-02-17

0.5.1 contains a few fixes, and another change to how bindings handle default
target / dialects.

This release has 53 commits from 7 contributors. Selected changes:

**Fixes**:

- Delegate dividing literal integers to the DB. Previously integer division was
  executed during PRQL compilation, which could be confusing given that behavior
  is different across DBs. Other arithmetic operations are still executed during
  compilation. (@max-sixty, #1747)

**Documentation**:

- Add docs on the `from_text` transform (@max-sixty, #1756)

**Integrations**:

- [prql-js] Default compile target changed from `Sql(Generic)` to `Sql(None)`.
  (@eitsupi, #1856)
- [prql-python] Compilation options can now be specified from Python. (@eitsupi,
  #1807)
- [prql-python] Default compile target changed from `Sql(Generic)` to
  `Sql(None)`. (@eitsupi, #1861)

**New Contributors**:

- @vanillajonathan, with #1766

## 0.5.0 — 2023-02-08

0.5.0 contains a few fixes, some improvements to bindings, lots of docs
improvements, and some work on forthcoming features. It contains one breaking
change in the compiler's `Options` interface.

This release has 74 commits from 12 contributors. Selected changes:

**Features**:

- Change public API to use target instead of dialect in preparation for feature
  work (@aljazerzen, #1684)

- `prqlc watch` command which watches filesystem for changes and compiles .prql
  files to .sql (@aljazerzen, #1708)

**Fixes**:

- Support double brackets in s-strings which aren't symmetric (@max-sixty,
  #1650)
- Support Postgres's Interval syntax (@max-sixty, #1649)
- Fixed tests for `prql-elixir` with macOS (@kasvith, #1707)

**Documentation**:

- Add a documentation test for prql-compiler, update prql-compiler README, and
  include the README in the prql book section for Rust bindings. The code
  examples in the README are included and tested as doctests in the
  prql-compiler (@nkicg6, #1679)

**Internal changes**:

- Add tests for all PRQL website examples to prql-python to ensure compiled
  results match expected SQL (@nkicg6, #1719)

**New Contributors**:

- @ruslandoga, with #1628
- @RalfNorthman, with #1632
- @nicot, with #1662

## 0.4.2 — 2023-01-25

**Features**:

- New `from_text format-arg string-arg` function that supports JSON and CSV
  formats. _format-arg_ can be `format:csv` or `format:json`. _string-arg_ can
  be a string in any format. (@aljazerzen & @snth, #1514)

  ```prql no-eval
  from_text format:csv """
  a,b,c
  1,2,3
  4,5,6
  """
  ```

  ```prql no-eval
  from_text format:json '''
      [{"a": 1, "b": "x", "c": false }, {"a": 4, "b": "y", "c": null }]
  '''
  ```

  ```prql no-eval
  from_text format:json '''{
      "columns": ["a", "b", "c"],
      "data": [
          [1, "x", false],
          [4, "y", null]
      ]
  }'''
  ```

  For now, the argument is limited to string constants.

**Fixes**

- Export constructor for SQLCompileOptions (@bcho, #1621)
- Remove backticks in count_distinct (@aljazerzen, #1611)

**New Contributors**

- @1Kinoti, with #1596
- @veenaamb, with #1614

## 0.4.1 — 2023-01-18

0.4.1 comes a few days after 0.4.0, with a couple of features and the release of
`prqlc`, the CLI crate.

0.4.1 has 35 commits from 6 contributors.

**Features**:

- Inferred column names include the relation name (@aljazerzen, #1550):

  ```prql no-eval
  from albums
  select title # name used to be inferred as title only
  select albums.title # so using albums was not possible here
  ```

- Quoted identifiers such as `dir/*.parquet` are passed through to SQL.
  (@max-sixty, #1516).

- The CLI is installed with `cargo install prqlc`. The binary was renamed in
  0.4.0 but required an additional `--features` flag, which has been removed in
  favor of this new crate (@max-sixty & @aljazerzen, #1549).

**New Contributors**:

- @fool1280, with #1554
- @nkicg6, with #1567

## 0.4.0 — 2023-01-15

0.4.0 brings lots of new features including `case`, `select ![]` and numbers
with underscores. We have initial (unpublished) bindings to Elixir. And there's
the usual improvements to fixes & documentation (only a minority are listed
below in this release).

0.4.0 also has some breaking changes: `table` is `let`, `dialect` is renamed to
`target`, and the compiler's API has changed. Full details below.

**Features**:

- Defining a temporary table is now expressed as `let` rather than `table`
  (@aljazerzen, #1315). See the
  [tables docs](https://prql-lang.org/book/reference/declarations/variables.html)
  for details.

- _Experimental:_ The
  [`case`](https://prql-lang.org/book/reference/syntax/case.html) function sets
  a variable to a value based on one of several expressions (@aljazerzen,
  #1278).

  ```prql no-eval
  derive var = case [
    score <= 10 -> "low",
    score <= 30 -> "medium",
    score <= 70 -> "high",
    true -> "very high",
  ]
  ```

  ...compiles to:

  ```sql
  SELECT
    *,
    CASE
      WHEN score <= 10 THEN 'low'
      WHEN score <= 30 THEN 'medium'
      WHEN score <= 70 THEN 'high'
      ELSE 'very high'
    END AS var
  FROM
    bar
  ```

  Check out the
  [`case` docs](https://prql-lang.org/book/reference/syntax/case.html) for more
  details.

- _Experimental:_ Columns can be excluded by name with `select` (@aljazerzen,
  #1329)

  ```prql no-eval
  from albums
  select ![title, composer]
  ```

- _Experimental:_ `append` transform, equivalent to `UNION ALL` in SQL.
  (@aljazerzen, #894)

  ```prql no-eval
  from employees
  append managers
  ```

  Check out the
  [`append` docs](https://prql-lang.org/book/reference/stdlib/transforms/append.html)
  for more details.

- Numbers can contain underscores, which can make reading long numbers easier
  (@max-sixty, #1467):

  ```prql no-eval
  from numbers
  select {
      small = 1.000_000_1,
      big = 5_000_000,
  }
  ```

- The SQL output contains a comment with the PRQL compiler version (@aljazerzen,
  #1322)
- `dialect` is renamed to `target`, and its values are prefixed with `sql.`
  (@max-sixty, #1388); for example:

  ```prql no-eval
  prql target:sql.bigquery  # previously was `dialect:bigquery`

  from employees
  ```

  This gives us the flexibility to target other languages than SQL in the long
  term.

- Tables definitions can contain a bare s-string (@max-sixty, #1422), which
  enables us to include a full CTE of SQL, for example:

  ```prql no-eval
  let grouping = s"""
    SELECT SUM(a)
    FROM tbl
    GROUP BY
      GROUPING SETS
      ((b, c, d), (d), (b, d))
  """
  ```

- Ranges supplied to `in` can be half-open (@aljazerzen, #1330).

- The crate's external API has changed to allow for compiling to intermediate
  representation. This also affects bindings. See
  [`prql-compiler` docs](https://docs.rs/prql-compiler/latest/prql_compiler/)
  for more details.

**Fixes**:

[This release, the changelog only contains a subset of fixes]

- Allow interpolations in table s-strings (@aljazerzen, #1337)

**Documentation**:

[This release, the changelog only contains a subset of documentation
improvements]

- Add docs on aliases in
  [Select](https://prql-lang.org/book/reference/stdlib/transforms/select.html)
- Add JS template literal and multiline example (@BCsabaEngine, #1432)
- JS template literal and multiline example (@BCsabaEngine, #1432)
- Improve prql-compiler docs & examples (@aljazerzen, #1515)
- Fix string highlighting in book (@max-sixty, #1264)

**Web**:

- The playground allows querying some sample data. As before, the result updates
  on every keystroke. (@aljazerzen, #1305)

**Integrations**:

[This release, the changelog only contains a subset of integration improvements]

- Added Elixir integration exposing PRQL functions as NIFs (#1500, @kasvith)
- Exposed Elixir flavor with exceptions (#1513, @kasvith)
- Rename `prql-compiler` binary to `prqlc` (@aljazerzen #1515)

**Internal changes**:

[This release, the changelog only contains a subset of internal changes]

- Add parsing for negative select (@max-sixty, #1317)
- Allow for additional builtin functions (@aljazerzen, #1325)
- Add an automated check for typos (@max-sixty, #1421)
- Add tasks for running playground & book (@max-sixty, #1265)
- Add tasks for running tests on every file change (@max-sixty, #1380)

**New contributors**:

- @EArazli, with #1359
- @boramalper, with #1362
- @allurefx, with #1377
- @bcho, with #1375
- @JettChenT, with #1385
- @BlurrechDev, with #1411
- @BCsabaEngine, with #1432
- @kasvith, with #1500

## 0.3.1 - 2022-12-03

0.3.1 brings a couple of small improvements and fixes.

**Features**:

- Support for using s-strings for `from` (#1197, @aljazerzen)

  ```prql no-eval
  from s"SELECT * FROM employees WHERE foo > 5"
  ```

- Helpful error message when referencing a table in an s-string (#1203,
  @aljazerzen)

**Fixes**:

- Multiple columns with same name created (#1211, @aljazerzen)
- Renaming via select breaks preceding sorting (#1204, @aljazerzen)
- Same column gets selected multiple times (#1186, @mklopets)

**Internal**:

- Update Github Actions and Workflows to current version numbers (and avoid
  using Node 12)

## 0.3.0 — 2022-11-29

🎉 0.3.0 is the biggest ever change in PRQL's compiler, rewriting much of the
internals: the compiler now has a semantic understanding of expressions,
including resolving names & building a DAG of column lineage 🎉.

While the immediate changes to the language are modest — some long-running bugs
are fixed — this unlocks the development of many of the project's long-term
priorities, such as type-checking & auto-complete. And it simplifies the
building of our next language features, such as match-case expressions, unions &
table expressions.

@aljazerzen has (mostly single-handedly) done this work over the past few
months. The project owes him immense appreciation.

**Breaking changes**:

We've had to make some modest breaking changes for 0.3:

- _Pipelines must start with `from`_. For example, a pipeline with only
  `derive foo = 5`, with no `from` transform, is no longer valid. Depending on
  demand for this feature, it would be possible to add this back.

- _Shared column names now require `==` in a join_. The existing approach is
  ambiguous to the compiler — `id` in the following example could be a boolean
  column.

  ```diff
  from employees
  -join positions [id]
  +join positions [==id]
  ```

- _Table references containing periods must be surrounded by backticks_. For
  example, when referencing a schema name:

  ```diff
  -from public.sometable
  +from `public.sometable`
  ```

**Features**:

- Change self equality op to `==` (#1176, @aljazerzen)
- Add logging (@aljazerzen)
- Add clickhouse dialect (#1090, @max-sixty)
- Allow namespaces & tables to contain `.` (#1079, @aljazerzen)

**Fixes**:

- Deduplicate column appearing in `SELECT` multiple times (#1186, @aljazerzen)
- Fix uppercase table names (#1184, @aljazerzen)
- Omit table name when only one ident in SELECT (#1094, @aljazerzen)

**Documentation**:

- Add chapter on semantics' internals (@aljazerzen, #1028)
- Add note about nesting variables in s-strings (@max-sixty, #1163)

**Internal changes**:

- Flatten group and window (#1120, @aljazerzen)
- Split ast into expr and stmt (@aljazerzen)
- Refactor associativity (#1156, @aljazerzen)
- Rename Ident constructor to `from_name` (#1084, @aljazerzen)
- Refactor rq folding (#1177, @aljazerzen)
- Add tests for reported bugs fixes in semantic (#1174, @aljazerzen)
- Bump duckdb from 0.5.0 to 0.6.0 (#1132)
- Bump once_cell from 1.15.0 to 1.16.0 (#1101)
- Bump pest from 2.4.0 to 2.5.0 (#1161)
- Bump pest_derive from 2.4.0 to 2.5.0 (#1179)
- Bump sqlparser from 0.25.0 to 0.27.0 (#1131)
- Bump trash from 2.1.5 to 3.0.0 (#1178)

## 0.2.11 — 2022-11-20

0.2.11 contains a few helpful fixes.

Work continues on our `semantic` refactor — look out for 0.3.0 soon! Many thanks
to @aljazerzen for his continued contributions to this.

Note: 0.2.10 was skipped due to this maintainer's inability to read his own docs
on bumping versions...

**Features**:

- Detect when compiler version is behind query version (@MarinPostma, #1058)
- Add `__version__` to prql-python package (@max-sixty, #1034)

**Fixes**:

- Fix nesting of expressions with equal binding strength and left associativity,
  such as `a - (b - c)` (@max-sixty, #1136)
- Retain floats without significant digits as floats (@max-sixty, #1141)

**Documentation**:

- Add documentation of `prqlr` bindings (@eitsupi, #1091)
- Add a 'Why PRQL' section to the website (@max-sixty, #1098)
- Add @snth to core-devs (@max-sixty, #1050)

**Internal changes**:

- Use workspace versioning (@max-sixty, #1065)

## 0.2.9 — 2022-10-14

0.2.9 is a small release containing a bug fix for empty strings.

**Fixes**:

- Fix parsing of empty strings (@aljazerzen, #1024)

## 0.2.8 — 2022-10-10

0.2.8 is another modest release with some fixes, doc improvements, bindings
improvements, and lots of internal changes. Note that one of the fixes causes
the behavior of `round` and `cast` to change slightly — though it's handled as a
fix rather than a breaking change in semantic versioning.

**Fixes**:

- Change order of the `round` & `cast` function parameters to have the column
  last; for example `round 2 foo_col` / `cast int foo`. This is consistent with
  other functions, and makes piping possible:

  ```prql no-eval
  derive [
    gross_salary = (salary + payroll_tax | as int),
    gross_salary_rounded = (gross_salary | round 0),
  ]
  ```

**Documentation**:

- Split `DEVELOPMENT.md` from `CONTRIBUTING.md` (@richb-hanover, #1010)
- Make s-strings more prominent in website intro (@max-sixty, #982)

**Web**:

- Add GitHub star count to website (@max-sixty, #990)

**Integrations**:

- Expose a shortened error message, in particular for the VS Code extension
  (@aljazerzen, #1005)

**Internal changes**:

- Specify 1.60.0 as minimum Rust version (@max-sixty, #1011)
- Remove old `wee-alloc` code (@max-sixty, #1013)
- Upgrade clap to version 4 (@aj-bagwell, #1004)
- Improve book-building script in Taskfile (@max-sixty, #989)
- Publish website using an artifact rather than a long-lived branch (@max-sixty,
  #1009)

## 0.2.7 — 2022-09-17

0.2.7 is a fairly modest release, six weeks after 0.2.6. We have some more
significant features, including a `union` operator and an overhaul of our type
system, as open PRs which will follow in future releases.

We also have new features in the
[VS Code extension](https://github.com/PRQL/prql-code), courtesy of
@jiripospisil, including a live output panel.

**Fixes**:

- `range_of_ranges` checks the Range end is smaller than its start (@shuozeli,
  #946)

**Documentation**:

- Improve various docs (@max-sixty, #974, #971, #972, #970, #925)
- Add reference to EdgeDB's blog post in our FAQ (@max-sixty, #922)
- Fix typos (@kianmeng, #943)

**Integrations**:

- Add `prql-lib`, enabling language bindings with `go` (@sigxcpu76, #923)
- Fix line numbers in JS exceptions (@charlie-sanders, #929)

**Internal changes**:

- Lock the version of the rust-toolchain, with auto-updates (@max-sixty, #926,
  #927)

## 0.2.6 — 2022-08-05

**Fixes**:

- Adjust `fmt` to only escape names when needed (@aljazerzen, #907)
- Fix quoting on upper case `table` names (@max-sixty, #893)
- Fix scoping of identical column names from multiple tables (@max-sixty, #908)
- Fix parse error on newlines in a `table` (@sebastiantoh 🆕, #902)
- Fix quoting of upper case table names (@max-sixty, #893)

**Documentation**:

- Add docs on Architecture (@aljazerzen, #904)
- Add Changelog (@max-sixty, #890 #891)

**Internal changes**:

- Start trial using Conventional Commits (@max-sixty, #889)
- Add crates.io release workflow, docs (@max-sixty, #887)

## 0.2.5 - 2022-07-29

0.2.5 is a very small release following 0.2.4 yesterday. It includes:

- Add the ability to represent single brackets in an s-string, with two brackets
  (#752, @max-sixty)
- Fix the "Copy to Clipboard" command in the Playground, for Firefox (#880,
  @mklopets)

## 0.2.4 - 2022-07-28

0.2.4 is a small release following 0.2.3 a few days ago. The 0.2.4 release
includes:

- Enrich our CLI, adding commands to get different stages of the compilation
  process (@aljazerzen , #863)
- Fix multiple `take n` statements in a query, leading to duplicate proxy
  columns in generated SQL (@charlie-sanders)
- Fix BigQuery quoting of identifiers in `SELECT` statements (@max-sixty)
- Some internal changes — reorganize top-level functions (@aljazerzen), add a
  workflow to track our Rust compilation time (@max-sixty), simplify our simple
  prql-to-sql tests (@max-sixty)

Thanks to @ankane, `prql-compiler` is now available from homebrew core;
`brew install prql-compiler`[^1].

[^1]:
    we still need to update docs and add a release workflow for this:
    <https://github.com/PRQL/prql/issues/866>

## 0.2.3 - 2022-07-24

A couple of weeks since the 0.2.2 release: we've squashed a few bugs, added some
mid-sized features to the language, and made a bunch of internal improvements.

The 0.2.3 release includes:

- Allow for escaping otherwise-invalid identifiers (@aljazerzen & @max-sixty)
- Fix a bug around operator precedence (@max-sixty)
- Add a section the book on the language bindings (@charlie-sanders)
- Add tests for our `Display` representation while fixing some existing bugs.
  This is gradually becoming our code formatter (@arrizalamin)
- Add a "copy to clipboard" button in the Playground (@mklopets)
- Add lots of guidance to our `CONTRIBUTING.md` around our tests and process for
  merging (@max-sixty)
- Add a `prql!` macro for parsing a prql query at compile time (@aljazerzen)
- Add tests for `prql-js` (@charlie-sanders)
- Add a `from_json` method for transforming json to a PRQL string (@arrizalamin)
- Add a workflow to release `prql-java` to Maven (@doki23)
- Enable running all tests from a PR by adding a `pr-run-all-tests` label
  (@max-sixty)
- Have `cargo-release` to bump all crate & npm versions (@max-sixty)
- Update `prql-js` to use the bundler build of `prql-js` (@mklopets)

As well as those contribution changes, thanks to those who've reported issues,
such as @mklopets @huw @mm444 @ajfriend.

From here, we're planning to continue squashing bugs (albeit more minor than
those in this release), adding some features like `union`, while working on
bigger issues such as type-inference.

We're also going to document and modularize the compiler further. It's important
that we give more people an opportunity to contribute to the guts of PRQL,
especially given the number and enthusiasm of contributions to project in
general — and it's not that easy to do so at the moment. While this is ongoing
if anyone has something they'd like to work on in the more difficult parts of
the compiler, let us know on GitHub or Discord, and we'd be happy to work
together on it.

Thank you!

## 0.2.2 - 2022-07-10

We're a couple of weeks since our 0.2.0 release. Thanks for the surge in
interest and contributions! 0.2.2 has some fixes & some internal improvements:

- We now test against SQLite & DuckDB on every commit, to ensure we're producing
  correct SQL. (@aljazerzen)
- We have the beginning of Java bindings! (@doki23)
- Idents surrounded by backticks are passed through to SQL (@max-sixty)
- More examples on homepage; e.g. `join` & `window`, lots of small docs
  improvements
- Automated releases to homebrew (@roG0d)
- [prql-js](https://github.com/PRQL/prql/tree/main/prqlc/bindings/js) is now a
  single package for Node, browsers & webpack (@charlie-sanders)
- Parsing has some fixes, including `>=` and leading underscores in idents
  (@mklopets)
- Ranges receive correct syntax highlighting (@max-sixty)

Thanks to Aljaž Mur Eržen @aljazerzen , George Roldugin @roldugin , Jasper
McCulloch @Jaspooky , Jie Han @doki23 , Marko Klopets @mklopets , Maximilian
Roos @max-sixty , Rodrigo Garcia @roG0d , Ryan Russell @ryanrussell , Steven
Maude @StevenMaude , Charlie Sanders @charlie-sanders .

We're planning to continue collecting bugs & feature requests from users, as
well as working on some of the bigger features, like type-inference.

For those interesting in joining, we also have a new
[Contributing page](https://github.com/PRQL/prql/blob/main/.github/CONTRIBUTING.md).

## 0.2.0 - 2022-06-27

🎉 🎉 **After several months of building, PRQL is ready to use!** 🎉 🎉

---

How we got here:

At the end of January, we published a proposal of a better language for data
transformation: PRQL. The reception was better than I could have hoped for — we
were no. 2 on HackerNews for a day, and gained 2.5K GitHub stars over the next
few days.

But man cannot live on GitHub Stars alone — we had to do the work to build it.
So over the next several months, during many evenings & weekends, a growing
group of us gradually built the compiler, evolved the language, and wrote some
integrations.

We want to double-down on the community and its roots in open source — it's
incredible that a few of us from all over the globe have collaborated on a
project without ever having met. We decided early-on that PRQL would always be
open-source and would never have a commercial product (despite lots of outside
interest to fund a seed round!). Because languages are so deep in the stack, and
the data stack has so many players, the best chance of building a great language
is to build an open language.

---

We still have a long way to go. While PRQL is usable, it has lots of missing
features, and an incredible amount of unfulfilled potential, including a
language server, cohesion with databases, and type inference. Over the coming
weeks, we'd like to grow the number of intrepid users experimenting PRQL in
their projects, prioritize features that will unblock them, and then start
fulfilling PRQL's potential by working through our
[roadmap](https://prql-lang.org/roadmap/).

The best way to experience PRQL is to try it. Check out our
[website](https://prql-lang.org) and the
[Playground](https://prql-lang.org/playground). Start using PRQL for your own
projects in [dbt](https://github.com/prql/dbt-prql),
[Jupyter notebooks](https://pyprql.readthedocs.io/en/latest/magic_readme.html)
and Prefect workflows.

Keep in touch with PRQL by following the project on
[Twitter](https://twitter.com/prql_lang), joining us on
[Discord](https://discord.gg/eQcfaCmsNc), starring the
[repo](https://github.com/PRQL/prql).

[Contribute](https://github.com/PRQL/prql/blob/main/.github/CONTRIBUTING.md) to
the project — we're a really friendly community, whether you're a recent SQL
user or an advanced Rust programmer. We need bug reports, documentation tweaks &
feature requests — just as much as we need compiler improvements written in
Rust.

---

I especially want to give [Aljaž Mur Eržen](https://github.com/aljazerzen)
(@aljazerzen) the credit he deserves, who has contributed the majority of the
difficult work of building out the compiler. Much credit also goes to
@charlie-sanders, one of PRQL's earliest supporters and the author of pyprql,
and [Ryan Patterson-Cross](https://github.com/rbpatt2019) (@rbpatt2019), who
built the Jupyter integration among other Python contributions.

Other contributors who deserve a special mention include: @roG0d, @snth,
@kwigley

---

Thank you, and we look forward to your feedback!
