# Mixed document workflow

The `mixed` directory contains inert parser inputs. Each of seven functions
checks a draft before publishing it. The calls have no implementations.
`policy.toml` records the intended names and argument positions as test data.
The TypeScript receiver `editor` differs from the module hint `documents`.
Neither spelling proves which function a call reaches.

Run `cargo test -p veryn-verify --test universal_mixed` to check syntax,
source positions and the policy data. The test does not run the programs or
evaluate the policy. Its twelve additional parser examples are not project files.

## Expected results for future project analysis

The project report should record seven guard observations and seven sink
observations. All seven sinks should remain unanalyzed with
`Unknown(UnsupportedLanguage)`, with zero proofs and zero candidates.
The report should list `workflow.unknown` as unsupported with zero observed
sites. Enumeration must remain incomplete because the file was not parsed.
