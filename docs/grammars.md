# How a file name selects a grammar

veryn. picks a syntax parser from the file name alone, and the last letters matter: `parser.c` is read as C, but `parser.C` is read as C++. If a file shows up under an unexpected language in a report, or as unsupported, check its name against this page first.

## Registered grammars

Each grammar has a fixed release. The last column links to a small example file that uses one of the suffixes.

| Grammar ID | Suffixes | Grammar release | Example |
| --- | --- | --- | --- |
| `bash` | `.sh`, `.bash` | 0.25.1 | [cases.sh](../fixtures/conformance/bash/cases.sh) |
| `c` | `.c`, `.h` | 0.24.2 | [cases.c](../fixtures/conformance/c/cases.c) |
| `cpp` | `.cc`, `.cpp`, `.cxx`, `.hh`, `.hpp`, `.hxx` | 0.23.4 | [cases.cpp](../fixtures/conformance/cpp/cases.cpp) |
| `csharp` | `.cs` | 0.24.0 | [cases.cs](../fixtures/conformance/csharp/cases.cs) |
| `dart` | `.dart` | 0.3.0 | [cases.dart](../fixtures/conformance/dart/cases.dart) |
| `elixir` | `.ex`, `.exs` | 0.3.5 | [cases.ex](../fixtures/conformance/elixir/cases.ex) |
| `go` | `.go` | 0.25.0 | [cases.go](../fixtures/conformance/go/cases.go) |
| `java` | `.java` | 0.23.5 | [cases.java](../fixtures/conformance/java/cases.java) |
| `javascript` | `.js`, `.jsx`, `.mjs`, `.cjs` | 0.25.0 | [cases.js](../fixtures/conformance/javascript/cases.js) |
| `kotlin` | `.kt`, `.kts` | 1.1.0 | [cases.kt](../fixtures/conformance/kotlin/cases.kt) |
| `lua` | `.lua` | 0.5.0 | [cases.lua](../fixtures/conformance/lua/cases.lua) |
| `php` | `.php`, `.phtml` | 0.25.2 | [cases.php](../fixtures/conformance/php/cases.php) |
| `python` | `.py`, `.pyi` | 0.25.0 | [cases.py](../fixtures/conformance/python/cases.py) |
| `ruby` | `.rb` | 0.23.1 | [cases.rb](../fixtures/conformance/ruby/cases.rb) |
| `rust` | `.rs` | 0.24.2 | [cases.rs](../fixtures/conformance/rust/cases.rs) |
| `scala` | `.scala`, `.sc` | 0.26.14 | [cases.scala](../fixtures/conformance/scala/cases.scala) |
| `swift` | `.swift` | 0.7.4 | [cases.swift](../fixtures/conformance/swift/cases.swift) |
| `tsx` | `.tsx` | 0.23.2 | [cases.tsx](../fixtures/conformance/tsx/cases.tsx) |
| `typescript` | `.ts`, `.mts`, `.cts` | 0.23.2 | [cases.ts](../fixtures/conformance/typescript/cases.ts) |

Letter case does not matter for these suffixes, with one exception: uppercase `.C` and `.H` select `cpp`, while lowercase `.c` and `.h` select `c`.

TSX and TypeScript are separate grammars from the same package, so they always have the same release. JSX files use the `javascript` grammar. The release of the parser that runs these grammars is listed separately in [Report schemas and analysis versions](versions.md#analysis-versions).

## Names that work differently

- **Only the file's own name counts.** A suffix on a folder is ignored.
- **TypeScript declaration files select no grammar.** A name that ends in `.d.ts`, `.d.mts` or `.d.cts`, in any letter case, is recorded as a declaration. `.d.tsx` is not a declaration ending.
- **Otherwise the suffix is the text after the last dot.** If it is not in the table, the file is unsupported and the suffix is kept exactly as you wrote it. This includes names that start with a dot.
- **A name without a dot has no suffix.** The file is unsupported, and its contents, including a `#!` line, are not used to guess a language.

Examples:

- `parser.c`: `c`
- `parser.C`: `cpp`
- `parser.h`: `c`
- `parser.H`: `cpp`
- `main.PY`: `python`
- `run.exs`: `elixir`
- `archive.test.js`: `javascript`
- `index.d.ts`: declaration
- `index.D.MTS`: declaration
- `index.d.cts`: declaration
- `index.d.tsx`: `tsx`
- `a.b.XyZ`: unsupported, suffix `XyZ`
- `.bashrc`: unsupported, suffix `bashrc`
- `tools.py/script`: unsupported, no suffix
- `Makefile`: unsupported, no suffix

## What a selected grammar does not tell you

Selecting a grammar means only that veryn. knows which parser to use. It does not mean that a feature or analysis supports that language, or that the file parses without errors. The example files belong to the [conformance corpus](../fixtures/conformance/README.md), which records what is measured for each language.

See [Syntax examples for C#, Go, Java, PHP and Ruby](wave1-syntax.md) for examples of what each adapter recognizes and leaves unmapped.
