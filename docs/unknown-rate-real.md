# Unknown rate on real handler code

The analyzer reported Unknown for 77 of 91 handler obligations on TypeScript service A (84.6 percent). It classified the other 14 as StaticCandidate.

The measurement counts sink obligations whose slice root is a route handler closure named in the policy. The f5 benchmark ran once on macos/aarch64 with Rust 1.100.1 at commit be99df356e9ea1c29fb09c8d923d34f32f0b07de on 2026-12-15 at 21:25 UTC (policy SHA-256 prefix b935ac30).

## Threshold

The 40 percent threshold allows at most 36 Unknown obligations out of 91. The result is 41 above that limit, so the criterion fails and Phase A stays open. The Unknown share of 84.6 percent also exceeds the 25 percent stretch target. Each Unknown obligation counts once, even if it lists several causes.

## Results by repository

The analyzer skipped one file on TypeScript service A. The last column counts obligations outside handler closures.

| Repository | Language | Source files | Handler obligations | Unknown | Unknown share | StaticCandidate | EstablishedUnderModel | Other obligations |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| TypeScript service A | TypeScript | 73 | 91 | 77 | 84.6 percent | 14 | 0 | 78 |

Earlier on 2026-12-15 UTC, commit 5077b0aee0945778ffeaaa4c23e3e2b6bd4fd4f7 reported Unknown for 67 of 91 handler obligations (73.6 percent) and 24 StaticCandidate findings (policy SHA-256 prefix 140fc574).

The new policy was regenerated from the same rules. Both policies give the same counts on the earlier commit, so the runs are comparable. A later fix for a false EstablishedUnderModel verdict treats more calls as able to change what a guard checked, moving ten findings to Unknown.

At commit bda711b113fe2b38873e61b36713a52117d83c09, the analyzer reported Unknown for 83 of 94 handler obligations (88.3 percent), a different total.

**Manual review.** One reader reviewed the code behind all 24 findings in the earlier run and classified all 24 as false candidates. The benchmark did not make that classification. The 14 findings in the new run are the remaining members of that group. No new finding appeared.

- In 19 cases, the key was the signed-in user's own ID: 17 reads used it as the key, one insert wrote it, and one read retrieved the user's own account row. The model has no rule for rows that belong to the caller.
- In the other 5 cases, a role check in the route options protected the admin routes. The model does not see that check.

## Unknown handler obligations by cause

The 77 Unknown handler obligations on TypeScript service A list 84 causes in total.

| Cause | Obligations listing it | Obligations with only this cause |
| --- | --- | --- |
| UnsupportedSql | 31 | 31 |
| OpaqueCall | 20 | 14 |
| UnboundResource | 19 | 18 |
| UnsupportedConstruct | 12 | 5 |
| BudgetExceeded | 2 | 2 |

Of these obligations, 70 list one cause and 7 list two.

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
