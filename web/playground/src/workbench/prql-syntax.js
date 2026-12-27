const TRANSFORMS = [
  "aggregate",
  "append",
  "derive",
  "filter",
  "from_text",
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
const MODULES = ["date", "math", "text"];
const BUILTIN_FUNCTIONS = ["case"]; // "in", "as"
// Keep in sync with the lexer's `keyword` parser in
// prqlc/prqlc-parser/src/lexer/mod.rs. `case` is listed above.
const KEYWORDS = [
  "let",
  "prql",
  "into",
  "type",
  "module",
  "internal",
  "func",
  "import",
  "enum",
];
const LITERALS = ["null", "true", "false"];

const def = {
  // Set defaultToken to invalid to see what you do not tokenize yet
  // defaultToken: 'invalid',

  keywords: [
    ...TRANSFORMS,
    ...MODULES,
    ...BUILTIN_FUNCTIONS,
    ...KEYWORDS,
    ...LITERALS,
  ],

  operators: [
    "+",
    "-",
    "*",
    "/",
    "//",
    "%",
    // "**",
    "==",
    "!=",
    "->",
    "=>",
    ">",
    "<",
    ">=",
    "<=",
    "~=",
    "&&",
    "||",
    "??",
  ],

  // The main tokenizer for our languages
  tokenizer: {
    root: [
      // comments
      { include: "@comment" },

      // raw strings; their content is literal up to the matching quote, so a
      // backslash doesn't escape it (`r"C:\dir\"` is a complete string). These
      // come before identifiers, which would otherwise claim the `r`.
      [/r"[^"]*"/, "string"],
      [/r'[^']*'/, "string"],

      // dates and times; before named-args, which would otherwise claim the
      // `12:` in `@12:30`
      [/@(\d|-|\.\d|:|T)+(Z|\+\d\d:?\d\d)?/, "number"],

      // named-args
      [/(\w+)\s*:/, { cases: { $1: "key" } }],

      // identifiers and keywords; upper case too, so the digits in `Q1` aren't
      // read as a number
      [
        /[a-zA-Z_$][\w$]*/,
        { cases: { "@keywords": "keyword", "@default": "identifier" } },
      ],

      // whitespace
      { include: "@whitespace" },

      // delimiters
      [/[()[\]]/, "@brackets"],

      // intervals
      [
        /\d[\d_]*(years|months|weeks|days|hours|minutes|seconds|milliseconds|microseconds)\b/,
        "number",
      ],

      // numbers
      // Follows `number()` and the prefixed-integer parsers in
      // `prqlc/prqlc-parser/src/lexer/mod.rs`: `0x`, `0b` and `0o` integers,
      // and decimals with `_` separators and an optional signed exponent. A
      // decimal point needs a digit after it, so ranges like `1..5` stay
      // ranges. Identifiers are matched first, so `foo_1` and `x1e5` aren't
      // numbers. Underscores are allowed a bit more liberally than PRQL, which
      // doesn't allow them at the end.
      [
        /\b(0x[\da-fA-F_]+|0b[01_]+|0o[0-7_]+|\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?)\b/,
        "number",
      ],

      // double-quoted strings
      [/"([^"\\]|\\.)*$/, "string.invalid"], // non-terminated string
      [/"/, { token: "string.quote", bracket: "@open", next: "@string" }],

      // single-quoted strings; interchangeable with double quotes in PRQL, so
      // they can hold arbitrary-length content (e.g. `'USA'`), not just a
      // single character.
      [/'([^'\\]|\\.)*$/, "string.invalid"], // non-terminated string
      [/'/, { token: "string.quote", bracket: "@open", next: "@stringSingle" }],
    ],

    comment: [[/#.*/, "comment"]],

    string: [
      [/[^\\"]+/, "string"],
      [/\\./, "string.escape"],
      [/"/, { token: "string.quote", bracket: "@close", next: "@pop" }],
    ],

    stringSingle: [
      [/[^\\']+/, "string"],
      [/\\./, "string.escape"],
      [/'/, { token: "string.quote", bracket: "@close", next: "@pop" }],
    ],

    // PRQL's only comment syntax is `#`, handled by the `comment` state above.
    // There are no `//` line comments or `/* */` block comments — `//` is the
    // integer-division operator (`TokenKind::DivInt` in the lexer), so a rule
    // matching it here would swallow the rest of the line as a comment.
    whitespace: [[/[ \t\r\n]+/, "white"]],
  },
};
export default def;
