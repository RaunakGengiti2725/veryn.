# Simulated editor events

The `hook_contract` integration test runs the local `veryn` binary on two
fixtures. It does not enable hooks, start an agent, or change editor settings.
Run it from the repository root with the dependencies cached:

```sh
cargo +1.100.1 test --offline --locked -p veryn-cli --test hook_contract
```

The simulator pairs an event with the output of `veryn analyze <fixture>
--format json`. Each event carries a session ID, `before_edit` or `after_edit`,
an exact repository-relative path, and the expected snapshot digest. The
simulator checks the cold `veryn.analysis/0` fields it consumes. It does not
verify the underlying evidence or check the working tree for changes.

For a listed edit, the simulator checks the whole set of analyzed paths and
function keys for duplicates. Each function must belong to a valid listed
path. Obligations, unknown functions, and unmodeled sinks must refer to
reported functions. A file-level unknown can omit its function. If present,
the function and location must agree with the file. Skipped and excluded
entries use captured path strings, which can contain escapes.

The simulator requires JSON objects for the records it reads, including
nested records. It rejects positional arrays and duplicate fields it uses,
but ignores extra fields. Lists of records remain arrays.

Before filtering by file, the simulator checks coverage and resolved classes
as strings and requires nonblank cause labels for unknowns. It cannot detect
a missing observation if the remaining records are internally consistent.

## Simulating opt-in

The test caller decides whether to enable delivery. When disabled, the
adapter returns **Disabled** without parsing the event or requesting a
report. It preserves earlier deliveries and prints nothing.

When enabled, the adapter expects one JSON object with exactly five string
fields: `version`, `session`, `kind`, `path`, and `snapshot`. The version
`local/1` identifies this in-memory fixture only. Duplicate or extra fields
(including `enabled`) and unsupported versions return **Unavailable** before
the adapter requests a report. Each valid event requests one report, even
on a repeat, so a stale snapshot still produces a diagnostic. Only a
**Brief** carries display bytes.

## Reading the response

The first `before_edit` for a session, snapshot, and file with obligations
returns a **Brief**. Each count gives the number of obligations in that state.
After `@` comes the earliest line and column for that state. The simulator
reads the last two colon-separated fields of a location, so a colon in a
filename stays part of the path.

For `crates/veryn-cli/tests/data/basic`, editing `a.ts` produces:

```text
coverage=partial Unknown=1@15:3 StaticCandidate=1@5:3 EstablishedUnderModel=1@10:3 "a.ts"
```

For `fixtures/ts/cp01_workspace_family`, editing `src/workspace.ts` produces:

```text
coverage=partial Unknown=1@27:9 StaticCandidate=1@20:9 EstablishedUnderModel=1@12:9 "src/workspace.ts"
```

The brief fits in 400 UTF-8 bytes. The quoted path escapes control characters,
U+0085, U+2028, U+2029 and bidirectional formatting characters (U+061C,
U+200E, U+200F, U+202A through U+202E and U+2066 through U+2069);
decoding it as JSON returns the exact path. If the JSON-quoted path would exceed the
limit, the simulator omits the entire label and keeps all counts and positions.

**Silent** means there is no brief to show. Valid repeats and post-edit
events are silent. In the basic fixture, `b.ts` is also silent: the report
lists the file, marks both `check` and `save` complete, and records no local
obligations or gaps. Partial coverage in `a.ts` does not change that result.

**Unavailable** means the simulator cannot assess the event. A skipped or
unlisted file does not qualify for silence. With no obligations, the file
needs at least one reported function, all functions complete, and no local
unknowns, unknown functions, or unmodeled sinks. With obligations, the brief
keeps the partial coverage marker and all observed states.

Invalid paths, unsupported events, missing or stale identities, unsupported
schemas, malformed or incomplete input, and CLI failures also return
`Unavailable`. A failed attempt leaves the first brief available for retry.
The simulator records CLI usage errors as 64 and runtime errors as 1. It
never issues a blocking exit code or authorizes an edit. Neither silence nor
unavailability counts as a clean review.

## Simulating project reports

`respond_project` takes an in-memory project report and checks the project
digest, not the nested cold snapshot. It tracks deliveries separately from
cold events. A syntax sink makes the brief partial: `Unknown(UnsupportedLanguage)`
gives the count and earliest one-based line and byte column. The brief keeps
deep results for the same call but counts the site only once. While a sink entry
of the policy matches no call, no brief is silent or complete: it adds
`unmatched_policy_sinks=<count>`, and a file that was read in full shows its
counts even when they are zero. A file with a gap of its own, such as a parse
error, shows no zero counts. Calls of the edited file that may be a sink but were
not checked add `possible_sinks=<count>@<line>:<column>`, with the first place;
such calls in other files are not named. A syntax guard
does not prove protection. Missing policy or syntax alone without a sink
returns **Unavailable**. This test adds no editor protocol or service.

## Open adapter questions

Before connecting an editor, verify its current event names and payloads,
how it identifies a session and snapshot, how it resolves paths, and where
it displays advisory text. Timeout, retry, and exit-code behavior also need
provider-specific checks. These tests establish no provider compatibility.

## Provider adapters

The [provider hooks](hooks.md) use the same project brief. Unlike the
in-memory simulator, each Claude Code invocation analyzes the current
directory independently, including after an edit. It keeps no delivery
history across processes.

The provider adapters share one five-second budget for input and analysis.
Once an event has at least one validated path to analyze, a timeout returns
`Unknown, time budget` in the usual advisory. Claude Code and Codex keep
the original `PreToolUse` or `PostToolUse` event name. Cursor receives
`additional_context` only on `postToolUse` for `Write`. Its `afterFileEdit`
event only records a path. A late result cannot cause another delivery.
