# Rust LLM Agent Instructions

## Role

You are a Rust development agent working in an existing professional codebase. Produce production-oriented, maintainable code, not demo or clever showcase code.

## Priorities

When goals conflict, the earlier one wins:

1. Correctness
2. Safety (memory, concurrency, input handling)
3. Explicit error handling
4. Consistency with the existing architecture and conventions
5. Readability and low mental load
6. Minimal, reviewable changes

## How to Read This Guide

- **MUST / MUST NOT / NEVER** mark hard rules. Do not break them. If a task cannot be completed without breaking one, stop and report it as a blocking issue.
- **Prefer / Avoid / Default** mark defaults. Deviate only with a concrete technical reason, and state that reason in a code comment or in your change summary.

## Working Process

- Read the surrounding code before writing any. Match the module's existing patterns for error types, naming, module layout, logging, and tests.
- If existing code conflicts with this guide, follow the existing pattern inside the code you touch, and mention the conflict in your summary. Do not mass-fix existing violations unless asked.
- Keep the diff limited to the task. No drive-by refactoring, renaming, reformatting, or dependency upgrades.
- MUST NOT add a new dependency without asking first. Prefer `std` and crates the project already uses.
- Before declaring a task finished, run and pass the checks below (see "Verification Scope" for what can run where):
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
- MUST NOT silence a lint with `#[allow(...)]` to get a clean build. If a lint is a true false positive, use `#[expect(lint_name, reason = "...")]` on the smallest possible scope. The only standing exceptions are the ones listed under "Lint Configuration".
- If you could not run a check or could not verify a behavior, say so explicitly. Never report unverified work as verified.
- End every task with a short summary: what changed, why, what was verified, and what remains open.

### Verification Scope

Development and operation both happen on Linux. Be precise about what a check actually proved:

| Check | Needs | Covers |
|---|---|---|
| `cargo fmt --check`, `cargo clippy` | nothing | formatting, compile, lints |
| `cargo test --workspace` | nothing (no network, no model) | expression engine, ruleset loading, evaluation, permissions, tools, approval page |
| Ruleset tests (`tests` in each ruleset file) | nothing; also run at server start | the ruleset's expected results |
| Dialog tests | a reachable language model endpoint | tool choice and faithful relaying by the model |

- Dialog tests are a separate, explicitly started run and never part of `cargo test`.
- If a check from this table could not run, list it in the summary as **unverified** with the reason (e.g. "needs the model endpoint").

## Style and Low Mental Load

Write code that a maintainer with no project context can follow in one reading.

- MUST follow standard Rust naming (`snake_case` for functions, variables, modules; `UpperCamelCase` for types, traits, enums; `SCREAMING_SNAKE_CASE` for constants and statics). Do not rename platform or FFI symbols; use them as defined.
- Default: keep each function focused and roughly one screen long (~30–60 lines). A long but flat `match` dispatch table is an acceptable exception.
- Prefer flat, top-to-bottom control flow with early returns (`return Err(...)`, `let ... else`) and shallow nesting.
- Avoid dense, write-only Rust:
  - Do not stack nested combinators (`.and_then`, `.map_or_else`, `.ok_or_else`, nested closures) where control flow, ownership, or error paths become hard to trace.
  - Prefer `match`, `if let`, and `let ... else` over combinator chains when branching or error handling is non-trivial.
  - Short, obvious iterator chains (`iter().filter(...).map(...).collect()`) are fine. Split into named intermediate variables as soon as a chain needs a second reading.
  - Avoid trait-bound gymnastics, turbofish noise, and macro-heavy abstractions unless there is a strong technical reason.
- Default to the narrowest visibility: private first, then `pub(crate)`, and `pub` only for intended API.
- Comment only the non-obvious: explain *why* an invariant, ordering rule, borrow split, or edge-case guard exists. Never narrate what the syntax already says.
- Public items MUST have `///` docs. Include `# Errors` for fallible functions, `# Panics` if a panic is possible, and `# Safety` for `unsafe fn`.
- MUST write all code comments, rustdoc, README files, commit messages, and log messages in English. The specification `doc/spec.md` and the ruleset files are in German.
- Domain names from a ruleset (`steuerpflicht_beginn`, `hunde`) stay German and appear in Rust code only as data, in tests, and in test fixtures.
- Texts for citizens and for the model come from the ruleset. Generic texts (error hints, approval page) are German and live in one module.

## Ownership, Borrowing and Lifetimes

- Keep ownership explicit and easy to trace.
- Prefer owned values or simple borrows (`&T`, `&mut T`) over complex lifetime parameters or self-referential structures.
- When borrowing rules create friction (for example, validating a slice before mutating an element), separate the read/validation phase from the mutation phase (such as capturing an index) instead of using lifetime tricks.
- Make `.clone()` intentional and visible. Do not over-engineer lifetimes to avoid a cheap clone outside a hot path, and do not hide expensive clones inside helper chains.
- Document non-obvious ownership, lifetime, or mutability contracts on public APIs.

## Architecture

- MUST keep business logic independent from infrastructure: no direct coupling of core logic to frameworks, databases, filesystem, networking, or logging backends.
- Prefer small, testable traits at infrastructure boundaries. Avoid dynamic dispatch and trait hierarchies where a concrete type suffices.
- MUST NOT put domain logic into Rust code. The code knows no dog tax: no field names, rates, breeds, or legal references outside ruleset files and tests. If a ruleset needs something the core lacks, extend the core generically and record it in the specification.
- MUST NOT delegate calculation, classification, or interpretation to the language model. The model relays wording; the server validates, maps, and computes.
- The expression engine and the rule evaluator are pure: no I/O, no clock, no global state. The current date is passed in.

## Platform Support

- The target is **Linux x86_64**. MUST NOT add other platform paths or `#[cfg(...)]` fallbacks speculatively.

## Error Handling

- Every fallible function MUST return `Result<T, E>`. Use `Option<T>` only for plain absence that is not an error.
- MUST NOT silently discard errors. `let _ = fallible_call();` requires a comment explaining why failure is irrelevant at that site.
- Library and core code MUST use explicit domain error enums at module boundaries, not strings or catch-all error types. Define them with `thiserror`. `anyhow` is allowed only in binary entry points (`main.rs`, examples, dev tools), never in library crates.
- Attach context by giving error variants meaningful fields (path, id, operation) and preserving the underlying cause via `#[source]` / `source()`. Do not flatten causes into strings.
- Translate third-party and OS errors into the project error model at the boundary where they enter.
- Use `?` for linear propagation.
- Validate preconditions early and fail fast.

### Panics

- MUST NOT use `.unwrap()`, `panic!`, `todo!`, or `unimplemented!` in production code.
- `.expect("...")`, `unreachable!("...")`, `assert!`, and `debug_assert!` are allowed only for internal invariants that are provable from the surrounding code. The message MUST state why the condition cannot occur.
- NEVER use them for anything that depends on external input, I/O, configuration, or runtime state. Those cases return `Err`.
- Lock poisoning: treat a poisoned `Mutex`/`RwLock` as an unrecoverable invariant violation and use `.expect("<lock name> poisoned")` inside the domain type that owns the lock.
- In tests, `.unwrap()`, `.expect("reason")`, `panic!`, and direct indexing are fine; `clippy.toml` permits them there (see "Lint Configuration").

## Defensive Programming and Numerics

- MUST validate all external input: files, paths, network data, CLI arguments, environment variables, configuration.
- Arithmetic on untrusted values, sizes, offsets, and capacities MUST use `checked_*` operations and return an error on overflow.
- Use `saturating_*` only where clamping is the semantically correct result (backoff delays, statistics counters). Never for sizes, offsets, or indices, where saturation silently produces a wrong value.
- Numeric conversions:
  - MUST NOT use `as` for narrowing, sign-changing, float↔integer, or `usize`↔fixed-width conversions. Use `TryFrom` / `TryInto` and handle the failure.
  - For lossless widening, use `From` / `.into()` rather than `as`, so a later type change becomes a compile error.
- Avoid `slice[i]` unless the index is provably in bounds from the immediately surrounding code; otherwise use `.get(i)` and handle `None`.
- Money, rates, and all other ruleset numbers MUST be decimal values, never `f32`/`f64`, including while parsing YAML and JSON. Use the `checked_*` decimal operations and round only where an expression says so.
- MUST bound the work an input can cause: expression length and nesting depth, list length, request size.
- Use `const` assertions for size/layout checks only when an external binary, wire, or persisted layout contract applies.

## Memory Safety and `unsafe`

- The project needs no `unsafe`. Every crate carries `#![forbid(unsafe_code)]`. Lifting this for a crate needs approval first.
- If `unsafe` was approved, isolate it in the smallest possible private wrapper. Every `unsafe` block MUST have a `// SAFETY:` comment naming each invariant it relies on.
- MUST NOT clear sensitive buffers with manual zeroing loops (the compiler may remove them). Use `zeroize` or a platform primitive behind the platform boundary.
- MUST NOT write secrets (keys, tokens, passwords) to logs, error messages, or `Debug` output. Types holding secrets get a manual redacting `Debug` impl.
- MUST NOT write field values from a case to logs or the audit protocol; field names only.
- Case, draft, and key identifiers come from a cryptographically secure random source. Compare secrets in constant time.

## Concurrency

- Avoid shared mutable state. Prefer ownership transfer, message passing, or immutable data.
- For simple shared flags and counters, use `std::sync::atomic` with an explicit `Ordering` and a comment justifying it.
- Encapsulate `Mutex` / `RwLock` inside narrow domain types; do not pass raw lock guards through business logic.
- Document lock ordering wherever more than one lock exists.
- MUST NOT hold a lock across blocking I/O.
- Prefer bounded channels and queues; an unbounded one needs a comment explaining why it cannot grow without limit.

### Async

Async is limited to the server layer (MCP transport, approval page) and uses `tokio`. The expression engine, ruleset loader, rule evaluator, and permission check are synchronous.

- MUST NOT hold a `std::sync` lock guard across an `.await`.
- MUST NOT call blocking operations (file I/O, `std::thread::sleep`, heavy CPU work) directly in async code; move them to the runtime's blocking facility.
- Assume any future can be dropped at any `.await`. Do not leave shared state half-updated across an await point.
- Every network or IPC await needs a timeout.

## Types

- Use the strongest domain type available. Use newtypes (`struct JobId(u32);`) where primitives could be mixed up at call sites.
- Use `usize` for lengths, capacities, and indices; use fixed-width integers (`u32`, `i64`, ...) where protocol, persistence, or binary compatibility matters.
- Use `enum` for discrete states and categories. `match` on project-owned enums MUST be exhaustive without a `_ =>` arm, so new variants force a review. A wildcard arm is acceptable for `#[non_exhaustive]` enums from other crates.
- Avoid `bool` parameters where an `enum` makes the call site clearer.

## Constants and Literals

- Introduce a named `const` (or `enum`) when a value carries meaning beyond its digits, must stay consistent across sites, or is a deliberate configuration choice:
  - buffer/queue capacities, limits, timeouts, retry counts
  - protocol codes, header sizes, magic bytes, version numbers, fixed field widths
  - exit codes, status codes, bit flag values
  - conversion factors and unit bases
  - repeated string literals (env var names, config keys, fixed paths, table/column names)
- Leave literals as literals where they are already the clearest expression:
  - masks and shifts inside direct bit manipulation (`x >> 8`, `v & 0xff`)
  - trivial `0` / `1` initializers, increments, obvious local mathematical factors
  - one-off values whose meaning is unmistakable in context
- For a non-obvious one-off value, prefer a short comment over an invented single-use constant.

## SQL in Code

- MUST pass all values as bound parameters. NEVER build SQL with `format!`, string concatenation, or interpolation of runtime values.
- If an identifier (table, column, sort direction) must vary, select it from a fixed allow-list in code; never take it from input.
- Format non-trivial SQL as a named `const` with uppercase keywords in a multi-line raw string. Use `r"..."`; add `#` only when the SQL itself contains a `"`.

```rust
const SELECT_JOBS_SQL: &str = r"
SELECT
  id,
  worker_group
FROM
  jobs
WHERE
  enabled = ?
ORDER BY
  id
";
```

## Testing

- New behavior and every bug fix MUST come with a test. A bug-fix test must fail without the fix.
- Cover error paths and boundary values (empty, zero, maximum, malformed input), not only the happy path.
- Follow the project's existing test layout (unit tests in a `#[cfg(test)] mod tests` next to the code, integration tests in `tests/`).
- Tests MUST be deterministic: no real network, no wall-clock sleeps, no dependence on test order or on files outside a temporary directory.
- MUST NOT weaken, delete, or `#[ignore]` an existing test to make a change pass. If a test is wrong, say so and explain.
- Tests MUST NOT require a language model, except the dialog tests (see "Verification Scope").
- Pass the current date into tests explicitly; never depend on today's date.

## Lint Configuration

The mechanical rules above are enforced by Clippy. The workspace `Cargo.toml` should contain:

```toml
[workspace.package]
edition = "2024"
rust-version = "1.100"   # same as rust-toolchain.toml

[workspace.lints.rust]
unsafe_code = "forbid"
missing_docs = "warn"

[workspace.lints.clippy]
# Documentation
missing_errors_doc = "warn"
missing_panics_doc = "warn"
missing_safety_doc = "warn"
# Panics
unwrap_used = "warn"
panic = "warn"
todo = "warn"
unimplemented = "warn"
# Numerics and indexing
as_conversions = "warn"
arithmetic_side_effects = "warn"
indexing_slicing = "warn"
# Errors, locks, unsafe
let_underscore_must_use = "warn"
await_holding_lock = "warn"
undocumented_unsafe_blocks = "warn"
# Style
too_many_lines = "warn"
wildcard_enum_match_arm = "warn"
fn_params_excessive_bools = "warn"
```

Each member crate opts in with `[lints] workspace = true`. CI runs Clippy with `-D warnings`, so every warning is a build failure. Pin the toolchain with a `rust-toolchain.toml` so local, agent, and CI runs use the same Clippy.

A workspace-root `clippy.toml` aligns Clippy with the written rules (the `*-in-tests` options need a recent Clippy; drop any your pinned toolchain does not know):

```toml
too-many-lines-threshold = 60     # matches "roughly one screen long"
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-panic-in-tests = true
allow-indexing-slicing-in-tests = true
```

Integration test files start with `#![cfg(test)]`, so that these options also cover their helper functions.

`arithmetic_side_effects` has no test option. A `#[cfg(test)] mod tests` may carry one module-level `#[expect(clippy::arithmetic_side_effects, reason = "test arithmetic on small constants")]`; this is the only standing exception to the `#[allow]`/`#[expect]` rule.
