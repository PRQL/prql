=begin pod

=head1 NAME

prql.rakumod - Grammar for PRQL.

=head1 SYNOPSIS

    use PRQL;

    # Parse a simple PRQL query
    say PRQL.parse('from employees');

    # Parse a PRQL file
    say PRQL.parsefile('employees.prql');

=head1 DESCRIPTION

PRQL grammar for Raku.

PRQL is a modern language for transforming data — a simple, powerful, pipelined SQL replacement.

=head1 SEE ALSO

L<https://prql-lang.org/> and L<https://github.com/PRQL/prql/>.

=end pod

grammar PRQL {
    token TOP {
        <statement>*
    }

    rule statement {
        | <doc-block>
        | <comment>
        | <query-definition>
        | <module>
        | <annotation>
        | <variable-declaration>
        | <pipeline-statement> <comment>?
    }

    rule query-definition {
        'prql' <named-arg>+
    }

    rule module {
        'module' <identifier> '{' <statement>* '}'
    }

    rule pipeline-statement {
        <pipeline>
    }

    rule pipeline {
        | <call-expression>+ % '|'
        | <expression> '|' <identifier>
    }

    rule tuple-expression {
        '{'
        (
        | <declaration-tuple>
        | <call-expression>
        | <expression>
        | <case-branch>
        )* %% ','
        '}'
    }

    rule annotation {
        '@{'
        <declaration>? % ','
        '}'
    }

    rule call-expression {
        <identifier>
        (
        | <named-arg>
        | <declaration>
        | <test>
        )+
    }

    rule named-arg {
        <identifier> ':' <expression>
    }

    rule declaration {
        <identifier> '=' <expression>
    }

    rule declaration-tuple {
        <identifier> '=' <expression>
    }

    rule case-branch {
        <expression> '=>' <expression>
    }

    rule case-expression {
        'case' <tuple-expression>
    }

    rule nested-pipeline {
        '(' <pipeline> ')'
    }

    # The name "test" here means equality testing. It is the name used in the Python grammar.
    rule test {
        <test-inner>
    }

    rule test-inner {
        | <binary-test>
        | '!' <test-inner>
        | <expression>
    }

    rule binary-test {
        | <expression> <logic-op> <expression>
        | <expression> <compare-op> <expression>
        | <expression> <arith-op> <expression>
    }

    token expression {
        | 'this'
        | 'that'
        | 'null'
        | <binary-expression>
        | <unary-expression>
        | <array-expression>
        | <tuple-expression>
        | <nested-pipeline>
        | <case-expression>
        | <date-time>
        | <parameter>
        | <parenthesized-expression>
        | <range-expression>
        | <identifier>
        | <boolean>
        | <time-unit>
        | <number>
        | <string>
        | <f-string>
        | <r-string>
        | <s-string>
    }

    token boolean {
        | 'true'
        | 'false'
    }

    token variable-name {
        <.ident>
    }

    token identifier {
        <.ident>
        ['.' [<.ident> | '*']]*
    }

    rule array-expression {
        '['
        (<test> | '*' <expression>)+ %% ','
        ']'
    }

    rule binary-expression {
        <identifier> <arith-op> <expression>
    }

    rule parenthesized-expression {
        '(' <expression> ')'
    }

    rule unary-expression {
        | ('+' | '-') <expression>
        | '==' <identifier>
    }

    token number {
        | <float>
        | <integer>
    }

    rule variable-declaration {
        'let' <variable-name> '=' (<nested-pipeline> | <lambda>)
    }

    rule lambda {
        <lambda-param>* '->' <expression>
    }

    rule type-definition {
        '<' <type-name> ('|' <type-name>)* '>'
    }

    rule type-name {
        <identifier> <type-definition>?
    }

    rule lambda-param {
        <identifier> <type-definition>? (':' <expression>)?
    }

    token integer {
        | <.digit> [<.digit> | '_']* <.exponent>?
        | '0x' [<.xdigit> | '_']+
        | '0b' <[01_]>+
        | '0o' <[0..7_]>+
    }

    token float {
        \d [\d | '_']* '.' \d [\d | '_']* <.exponent>?
    }

    # Shared by `integer` and `float` so the two can't drift: the compiler's
    # lexer accepts `e` or `E`, an optional sign, then digits with no
    # underscores, for both. Non-capturing, so a number with an exponent is
    # still a single leaf capture carrying its whole text.
    token exponent {
        <[eE]> ['+' | '-']? <.digit>+
    }

    token date {
        \d+ '-' \d+ '-' \d+
    }

    token time {
        \d+ ':' \d+
        [':' \d+ ['.' \d+]?]?
    }

    token date-time {
        '@'
        (
        | <date> 'T' <time> <.timezone>?
        | <date>
        | <time> <.timezone>?
        )
    }

    # As in the compiler's lexer: `Z`, or a sign and two-digit hours and
    # minutes with an optional colon (`+05:30` or `+0530`). The lexer accepts
    # it after any time, not only after `date T`. Non-capturing, so the zone
    # doesn't add a node next to `date` and `time`.
    token timezone {
        | 'Z'
        | ['+' | '-'] \d ** 2 ':'? \d ** 2
    }

    # The lexer allows `_` between the digits of an interval (`1_000days`),
    # as it does in an integer.
    token time-unit {
        $<number>=[\d [\d | '_']*]
        <dimension>
    }

    # The lexer keeps the character following an unrecognized escape, so the
    # last alternative is any character rather than a fixed set. That also
    # covers `\\`, `\'` and `\"`, which a `<[bfnrt]>` set left out.
    # https://prql-lang.org/book/reference/syntax/strings.html#escape-sequences
    token escape {
        '\\'
        (
        | 'x' <xdigit> <xdigit>
        | 'u' '{' <xdigit>+ '}'
        | .
        )
    }

    token parameter {
        '$'
        \w+
    }

    token doc-block {
        '#!' .+? $$
    }

    token comment {
        '#' .+? $$
    }

    token range-expression {
        (<.digit>+)
        '..'
        (<.digit>+)
    }

    token dimension {
        [
        | microseconds
        | milliseconds
        | seconds
        | minutes
        | hours
        | days
        | weeks
        | months
        | years
        ] <!ww>
    }

    token arith-op {
        '+' | '-' | '*' | '/' | '%' | '//' | '**'
    }

    token compare-op {
        '==' | '!=' | '~=' | '>=' | '<=' | '>' | '<' | 'in'
    }

    token logic-op {
        '&&' | '||' | '??'
    }

    # The bodies here and in `s-string` and `string` exclude `\`, so a
    # backslash is only ever consumed by `<escape>`. Otherwise an escaped
    # quote such as `"\""` could be read as a plain `\` followed by the
    # closing quote, cutting the string short.
    token f-string {
        | 'f"' (<-[\\\"]> | <escape>)* '"'
        | 'f\'' (<-[\\\']> | <escape>)* '\''
    }

    token r-string {
        | 'r"' <-[\"]>* '"'
        | 'r\'' <-[\']>* '\''
    }

    token s-string {
        | 's"' (<-[\\\"]> | <escape>)* '"'
        | 's\'' (<-[\\\']> | <escape>)* '\''
    }

    # A triple-quoted string may contain the quote character itself, so its
    # body runs to the first closing triple quote rather than stopping at the
    # first quote — `"""I said "hello"!"""` is a documented form.
    # https://prql-lang.org/book/reference/syntax/strings.html
    token string {
        | '"""' [<!before '"""'> [<-[\\]> | <escape>]]* '"""'
        | '\'\'\'' [<!before '\'\'\''> [<-[\\]> | <escape>]]* '\'\'\''
        | '"' (<-[\\\"]> | <escape>)* '"'
        | '\'' (<-[\\\']> | <escape>)* '\''
    }
}
