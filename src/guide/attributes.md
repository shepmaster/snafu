# Attribute contexts

SNAFU attributes are written inside `#[snafu(...)]` on the error
definition: an enum, an enum variant, a struct, or a field of an enum
variant or struct with named fields. They are not written on the
generated context selector types. Attributes on the error definition
control the context selectors and trait implementations that are
generated.

For example, `#[snafu(display(...))]` is written directly on the enum
variant or named struct that defines the error, not on the generated
context selector, the enum itself, a tuple struct, or a field.

## Validity table

| Attribute | Enum | Enum variant | Named struct | Tuple struct | Named field |
|-------------------------------------------|------|--------------|--------------|--------------|-------------|
| `display(...)` | No | Yes | Yes | No | No |
| `backtrace`, `backtrace(true)` | No | No | No | No | Yes |
| `backtrace(false)` | No | No | No | No | Yes, field named `backtrace` only |
| `context`, `context(true)`, `context(false)` | No | Yes | Yes | No | No |
| `context(name(N))` | No | Yes | Yes | No | No |
| `context(suffix(...))` | Yes | Yes | Yes | No | No |
| `crate_root(C)` | Yes | No | Yes | Yes | No |
| `implicit` | No | No | No | No | Yes |
| `module`, `module(N)` | Yes | No | Yes | No | No |
| `provide`, `provide(true)` | No | No | No | No | Yes |
| `provide(false)` | No | No | No | No | Yes, field named `backtrace` only |
| `provide([flags,] type => expression)` | No | Yes | Yes | Yes | No |
| `source`, `source(true)` | No | No | No | No | Yes |
| `source(false)` | No | No | No | No | Yes, field named `source` only |
| `source(from(...))` | No | No | No | Yes | Yes |
| `transparent` | No | Yes | Yes | No | No |
| `visibility(V)`, `visibility` | Yes | Yes | Yes | No | No |
| `whatever` | No | Yes | Yes | No | No |

A named struct includes unit structs, which follow the same parsing
path as structs with named fields. A named field is a field of an enum
variant or a named struct. Tuple struct fields do not accept any
`#[snafu(...)]` attributes.

## Interactions and restrictions

- `context(false)` and `transparent` require a `source` field and
  cannot have context fields. `transparent` implies `context(false)`,
  delegates `Display` and `Error::source` to the source, and cannot be
  combined with `display`, other `context` forms, or `whatever`.
- `context(suffix(...))` on an enum sets the default suffix for all
  context selectors in the enum. It can also be set on individual
  enum variants or named structs. `context(name(N))` sets the exact
  context selector name.
- `source(false)` is only accepted on a field named `source`.
  `backtrace(false)` and `provide(false)` are only accepted on a field
  named `backtrace`. `implicit(false)` and `transparent(false)` are
  rejected because they have no effect.
- `source(from(...))` on a named field accepts a type and transform,
  `generic`, or `exact`. On a tuple struct it is written on the tuple
  struct itself. On enum variants and named structs,
  `source(from(generic))` requires the context selector to be disabled
  with `context(false)` or `transparent`. `source(false)` and
  `source(from(...))` cannot be combined on the same field.
- A source field marked with `backtrace` delegates backtraces to the
  source error. It cannot be combined with a separate backtrace field
  in the same variant or struct.
- `provide([flags,] type => expression)` accepts the optional `ref`
  and `opt` flags in any order.
- `whatever` requires a field named `message`. A source field is
  optional, but if present must use the specific
  [stringly-typed source format](crate::Snafu#controlling-stringly-typed-errors).
- When `display` is omitted, a doc comment on the enum variant or named
  struct provides the default display text. If there is no doc
  comment, the variant or struct name is used.
