# Martian offline verdicts

Source: [Martian Code Review Bench](https://github.com/withmartian/code-review-benchmark)
at `e0891d4e1223461ed592be4d3f26d852f3b16b9a`. The table is derived data
redistributed under the MIT license in `LICENSE-MARTIAN`. It contains no
comment bodies or judge explanations.

TSV SHA-256: `24578bc75bba58b78ba61a7ff7092b277f72b8dbe12415c3dc737cf59b6e8be3`

From the workspace root, with `DATA` set to the absolute path of the pinned
dataset and `OUT` set to an absolute output filename:

```sh
cargo bench -p veryn-cli --bench martian -- convert --data "$DATA" --out "$OUT"
cargo bench -p veryn-cli --bench martian -- score --verdicts "$OUT"
```

The Opus 4.5 dashboard's `tools` inventory applies `_is_hidden` in
`offline/analysis/benchmark_dashboard.py` (exact `_HIDDEN_TOOLS` slugs and
the `mra-` prefix). It includes augment, baz, bugbot, claude, claude-code,
codeant-v2, coderabbit, copilot-v2, cubic-v2, devin, gemini-v2, gitar,
gitlab, graphite, greptile-v4-1, kg, kodus-v2, macroscope, qodo-extended-v2,
qodo-v2 and sourcery.

Each tool and PR has a separate set of IDs. Golden IDs index the sorted
evaluated comment texts. Categories come from evaluations, then the
dashboard's exact-text lookup. Some older gitar verdicts have no category
in either source. They remain `uncategorized`, outside all three category
sets. Candidate IDs index extraction order, keeping the first instance of
identical text as the judge does. Groups index the deduplication list, or
use singleton IDs when absent. One bugbot evaluation without extracted
candidates records its sole raw candidate as a false positive.

`matched` on golden rows means that the judge recorded a true positive.
On candidates it means the judge credited the candidate or a sibling.
The published evaluations retain only the highest-confidence candidate
per golden, so direct and sibling credit cannot always be distinguished.
The converter uses the full false-positive list, not just the winning pairs.

## Source blobs

Git blob SHA-1 and path at the pinned commit:

```text
d7da7e66f99f7c7c6c92346a4e13bd41f2ae4cc0 LICENSE
5eb27cf617cb3669013f1add2734ba5858c32727 offline/analysis/benchmark_dashboard.json
6a76088f2fc21768ee59ccc556512dd4dafc5295 offline/analysis/benchmark_dashboard.py
3d3ec9bc839ee4e45684e7107effc573aa020484 offline/code_review_benchmark/step2_extract_comments.py
1eb8c5a8a3491ec2c93734c9ed7a08c7448330bf offline/code_review_benchmark/step2_5_dedup_candidates.py
8c4953a1b84f907f4e4e4d238a3d3a639d7c29ed offline/code_review_benchmark/step3_judge_comments.py
6a6aea913047326b3410ddfb86b03f6d904d4904 offline/results/anthropic_claude-opus-4-5-20251101/candidates.json
b2e31ad16e9962dd6d1e979136ccbc97ba1f7b07 offline/results/anthropic_claude-opus-4-5-20251101/dedup_groups.json
709a9b791d38f2e463f2f4fb2d2ceeae2b3cd870 offline/results/anthropic_claude-opus-4-5-20251101/evaluations.json
1db1048b48f66b8a3d6b7e1e76a4a1f1fc38d9f0 offline/golden_comments/cal_dot_com.json
2bf9f03dd324ccdb1e49865ce83589e2a5fdb15f offline/golden_comments/discourse.json
c3140d341933f0631f675a49e6eeb863c599b3e5 offline/golden_comments/grafana.json
1a826cbb43e7888b4d42ca2a312fc0b88e72f446 offline/golden_comments/keycloak.json
397d1321550ce26ac1b133d5b9b48ca561e25cd9 offline/golden_comments/sentry.json
```
