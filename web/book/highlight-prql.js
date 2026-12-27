/*
Language: PRQL
Description: PRQL is a modern language for transforming data — a simple, powerful, pipelined SQL replacement.
Category: common, database
Requires: markdown.js
Website: https://prql-lang.org/
*/

// Syntax highlighting for PRQL.

// Keep consistent with
// https://github.com/PRQL/prql/blob/main/web/website/themes/prql-theme/static/plugins/highlight/prql.js
// TODO: can we import one from the other at build time?

// Inspired by [Pest's book](https://github.com/pest-parser/book)

// TODO:
// - Can we represent strings with the actual rule of >= 3 quotes?
// - Aliases seem a bit strong?
// - Can we represent the inner s & f string items?

const formatting = function (hljs) {
  const BUILTIN_FUNCTIONS = [
    // Aggregate functions
    "any",
    "average",
    "concat_array",
    "count",
    "max",
    "min",
    "stddev",
    "sum",
    // File reading functions
    "read_csv",
    "read_json",
    "read_parquet",
    // List functions
    "all",
    "tuple_map",
    "tuple_zip",
    "_eq",
    "_is_null",
    // Misc functions
    "from_text",
    // Window functions
    "lag",
    "lead",
    "first",
    "last",
    "rank",
    "rank_dense",
    "row_number",
  ];

  const MODULES = ["date", "math", "text"];

  const DATATYPES = [
    "bool",
    "float",
    "int",
    "int8",
    "int16",
    "int32",
    "int64",
    "text",
    "date",
    "time",
    "timestamp",
  ];

  const TRANSFORMS = [
    "aggregate",
    "append",
    "derive",
    "filter",
    "from",
    "group",
    "intersect",
    "join",
    "loop",
    "remove",
    "select",
    "sort",
    "take",
    "window",
  ];

  // Keep in sync with the lexer's `keyword` parser in
  // prqlc/prqlc-parser/src/lexer/mod.rs. `in` and `as` are not lexer keywords,
  // but are kept here as they read as such.
  const KEYWORDS = [
    "let",
    "prql",
    "into",
    "case",
    "in",
    "as",
    "module",
    "type",
    "enum",
    "func",
    "import",
    "internal",
  ];

  const CHAR_ESCAPE = {
    scope: "char.escape",
    match: /\\\\|\\(["'/bfnrt]|u{[0-9A-Fa-f]{1,6}}|x[0-9A-Fa-f]{2})/,
  };

  return {
    name: "PRQL",
    case_insensitive: true,
    keywords: {
      built_in: BUILTIN_FUNCTIONS,
      module: MODULES,
      keyword: [...TRANSFORMS, ...BUILTIN_FUNCTIONS, ...KEYWORDS],
      literal: "false true null",
      type: DATATYPES,
    },
    contains: [
      {
        // docblock
        begin: "#!",
        end: "$",
        subLanguage: "markdown",
        relevance: 0,
      },
      hljs.COMMENT("#", "$"),
      {
        // named arg
        scope: "params",
        begin: /\w+\s*:/,
        end: "",
        relevance: 10,
      },
      {
        // meta prql for target and version
        scope: "meta",
        match: /^prql/,
      },
      // This seems much too strong at the moment, so disabling. I think ideally
      // we'd have it for aliases but not assigns.
      // {
      //   // assign
      //   scope: { 1: "variable" },
      //   match: [/\w+\s*/, /=[^=]/],
      //   relevance: 10,
      // },
      {
        // date
        scope: "string",
        match: /@(\d*|-|\.\d|:|T)+(Z|\+\d\d:?\d\d)?/,
        relevance: 10,
      },
      {
        // interval
        scope: "string",
        // Add more as needed
        match:
          /\b\d[\d_]*(years|months|weeks|days|hours|minutes|seconds|milliseconds|microseconds)/,
        relevance: 10,
      },
      {
        scope: "string",
        relevance: 10,
        variants: [
          {
            begin: 'r"""',
            end: '"""',
          },
          {
            begin: 'r"',
            end: '"',
          },
          {
            begin: "r'''",
            end: "'''",
          },
          {
            begin: "r'",
            end: "'",
          },
        ],
      },
      {
        // interpolation strings: s-strings are variables and f-strings are
        // strings? (Though possibly that's too cute, open to adjusting)
        //
        scope: "variable",
        relevance: 10,
        variants: [
          {
            begin: 's"""',
            end: '"""',
          },
          {
            begin: 's"',
            end: '"',
          },
        ],
        contains: [
          // I tried having the `f` / `s` be marked differently, but I don't
          // think it's possible to have a subscope within the begin / end.
          {
            // I think `variable` is the right scope rather than defaulting to
            // white, but not 100% sure; using `subst` is suggested in the docs.
            scope: "variable",
            begin: /\{/,
            end: /\}/,
          },
        ],
      },
      {
        scope: "string",
        relevance: 10,
        variants: [
          {
            begin: 'f"""',
            end: '"""',
          },
          {
            begin: 'f"',
            end: '"',
          },
        ],
        contains: [
          CHAR_ESCAPE,
          // TODO: would be nice to have this be a different color, but I don't
          // think it's possible to have a subscope within the begin / end.
          // {
          //   scope: "punctuation",
          //   match: /{|}/,
          // },
          {
            scope: "variable",
            begin: /\{/,
            end: /\}/,
          },
        ],
      },
      {
        // normal string
        scope: "string",
        relevance: 10,
        variants: [
          // TODO: is there a way of encoding the actual rule here? Otherwise
          // we're just adding the variants we use...
          {
            begin: '"""""',
            end: '"""""',
          },
          {
            begin: '"""',
            end: '"""',
          },
          {
            begin: '"',
            end: '"',
          },
          {
            begin: "'",
            end: "'",
          },
        ],
        contains: [CHAR_ESCAPE],
      },
      { scope: "punctuation", match: /[\[\]{}(),]/ },
      {
        scope: "operator",
        match: /==|~=|\+|\-|\/|\*|!=|->|=>|<=|>=|&&|\|\||<|>/,
        relevance: 10,
      },
      {
        scope: "number",
        // Follows `number()` and the prefixed-integer parsers in
        // `prqlc/prqlc-parser/src/lexer/mod.rs`: `0x`, `0b` and `0o` integers,
        // and decimals with `_` separators and an optional signed exponent. The
        // language is `case_insensitive`, so `[a-f]` and `e` cover upper case.
        match:
          /\b(0x[\da-f_]+|0b[01_]+|0o[0-7_]+|\d[\d_]*(\.\d[\d_]*)?(e[+-]?\d+)?)\b/,
        relevance: 10,
      },
      {
        // range
        scope: "symbol",
        match: /\.{2}/,
        relevance: 10,
      },
      // Unfortunately this just overrides any keywords. It's also not
      // complete — it only handles functions at the beginning of a line.
      // I spent several hours trying to get hljs to handle this, but
      // because there's no recursion, I'm not sure it's possible.
      // Possibly we could hook into `on:begin` and implement it
      // ourselves, but this would be a lot of overhead.
      // { // function
      //     keywords: TRANSFORMS.join(' '),
      //     beginScope: { 1: 'title.function' },
      //     begin: [/^\s*[a-zA-Z]+/, /(\s+[a-zA-Z]+)+/],
      //     relevance: 10
      // },
    ],
  };
};

hljs.registerLanguage("prql", formatting);

// These lines should only exists in the book, not the website.

// This file is unfortunately inserted after the default highlight.js
// invocation, which tags unknown-language blocks with CSS classes but doesn't
// highlight them.
Array.from(document.querySelectorAll("code.language-prql")).forEach((a) =>
  hljs.highlightElement(a),
);
