# Syntax examples for C#, Go, Java, PHP and Ruby

The parser identifies the parts of a source file. Each language adapter maps some of those parts to a shared representation. The examples below show where that mapping stops. A single expression can contain both mapped and unmapped parts.

| Grammar ID | What the adapter recognizes | What stays unmapped | Source |
| --- | --- | --- | --- |
| `csharp` | In `sink(ws.id)`, the argument reads the member `id` of `ws`. | In `x?.y();`, the conditional access through `?.` stays unmapped. | [csharp_guard_walk_pins and csharp_rejected_families_unsupported](../crates/veryn-lang/tests/wave1_csharp.rs) · [C# adapter](../crates/veryn-lang/src/shared/adapters/csharp.rs) |
| `go` | In `if check(user,ws) {sink(ws.id)}`, the call to `check` supplies the condition. | The adapter leaves the `defer` statement in `defer f()` unmapped. | [go_guard_walk_pins and go_rejected_families_unsupported](../crates/veryn-lang/tests/wave1_go.rs) · [Go adapter](../crates/veryn-lang/src/shared/adapters/go.rs) |
| `java` | The adapter recognizes `sink(ws.id)` as a method call with a field read as its argument. | The object creation expression in `new A();` stays unmapped. | [java_guard_walk_pins and java_rejected_families_unsupported](../crates/veryn-lang/tests/wave1_java.rs) · [Java adapter](../crates/veryn-lang/src/shared/adapters/java.rs) |
| `php` | The adapter recognizes the function call in `check($user,$ws)` inside an `if` condition. | The nullsafe method call `$x?->f();` stays unmapped. | [php_guard_walk_pins and php_rejected_families_unsupported](../crates/veryn-lang/tests/wave1_php.rs) · [PHP adapter](../crates/veryn-lang/src/shared/adapters/php.rs) |
| `ruby` | In `sink(ws)`, the adapter recognizes a call with one argument. | In `f do x end`, the attached `do` block stays unmapped. | [ruby_guard_walk_pins and ruby_rejected_families_unsupported](../crates/veryn-lang/tests/wave1_ruby.rs) · [Ruby adapter](../crates/veryn-lang/src/shared/adapters/ruby.rs) |

For results on complete scenarios, see the [feature matrix](../README.md#feature-matrix) and [conformance blockers](conformance-blockers.md).

## Saved results by language

These sections list scenarios that did not pass in the published matrix.

- [csharp](conformance-blockers.md#tree-sittercsharp)
- [go](conformance-blockers.md#tree-sittergo)
- [java](conformance-blockers.md#tree-sitterjava)
- [php](conformance-blockers.md#tree-sitterphp)
- [ruby](conformance-blockers.md#tree-sitterruby)
