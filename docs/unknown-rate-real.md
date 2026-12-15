# Unknown rate on real handler code

The analyzer reported Unknown for 67 of 91 handler obligations on TypeScript service A (73.6 percent). It proved none. One reader reviewed all 24 StaticCandidate findings and found no missing checks.

The measurement counts sink obligations whose slice root is a route handler closure named in the policy. The policy has not changed since it was frozen before the first run (SHA-256 prefix 140fc574). One run of the f5 benchmark on macos/aarch64 with Rust 1.100.1 at commit 5077b0aee0945778ffeaaa4c23e3e2b6bd4fd4f7 on 2026-12-15 UTC reproduced the counts at 6c62337ddd3147f28cb1463b77dbcd26ddef013d.

## Threshold

The measurement fails the threshold: the 73.6 percent Unknown share exceeds both the 40 percent threshold and the 25 percent stretch target. Each Unknown obligation counts once, even if it lists several causes.

## Results by repository

The analyzer skipped one file on TypeScript service A. The last column counts obligations outside handler closures.

| Repository | Language | Source files | Handler obligations | Unknown | Unknown share | StaticCandidate | EstablishedUnderModel | Other obligations |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| TypeScript service A | TypeScript | 73 | 91 | 67 | 73.6 percent | 24 | 0 | 78 |

At commit bda711b113fe2b38873e61b36713a52117d83c09, the analyzer reported Unknown for 83 of 94 handler obligations (88.3 percent), a different total.

**Manual review.** All 24 of 24 findings were false candidates. This classification comes from one reader's review of the code, not from the benchmark.

- In 19 cases, the key was the signed-in user's own ID: 17 reads used it as the key, one insert wrote it, and one read retrieved the user's own account row. The model has no rule for rows that belong to the caller.
- In the other 5 cases, a role check in the route options protected the admin routes. The model does not see that check.

## Unknown handler obligations by cause

The 67 Unknown handler obligations on TypeScript service A list 69 causes in total.

| Cause | Obligations listing it | Obligations with only this cause |
| --- | --- | --- |
| UnsupportedSql | 31 | 31 |
| UnboundResource | 19 | 18 |
| OpaqueCall | 10 | 9 |
| UnsupportedConstruct | 7 | 5 |
| BudgetExceeded | 2 | 2 |

Of these obligations, 65 list one cause. The other two list UnsupportedConstruct alongside either UnboundResource (one obligation) or OpaqueCall (one obligation).

## SQL outside the Phase A subset

The 31 UnsupportedSql obligations use statements outside the supported subset. Until SQL support expands, the Unknown share on this service cannot fall below 31 of 91 (34.1 percent).

- 26 statements use a join, a subquery, or a common table expression. They include 24 joins, 11 subqueries, and 5 common table expressions. One statement can use several of these features. The analyzer supports some joins.
- 2 INSERT statements have a conflict clause.
- 3 single-table SELECT statements use an unsupported expression.

## Repositories without a number

- Python service B reaches its database only through ORM expressions on an instance field (37 calls outside tests). It has no literal SQL or SQL driver import. The analyzer supports Python projects with a policy, but the policy format cannot name these calls. No policy was frozen, so there is no rate to report. This limitation does not count as a passing result.
- A second TypeScript HTTP API service: its only handler file is a whole-file parse error caused by a real syntax error in that repository, so it is excluded fail-closed and gives no number.

## Not covered

The measured code is private, so readers cannot reproduce the measurement from this repository. `cargo test -p veryn-cli --test unknown_rate_doc` checks the page's internal consistency only.
