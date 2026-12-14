# Unknown rate on real handler code

This page records counts of sink obligations whose slice root is a route handler closure named in a policy written for each measured repository and frozen (sha256 prefix 140fc574) before the first run. Each measurement used the command shape `veryn analyze <repository> --coverage --format json` on macos/aarch64 with Rust 1.100.1 at commit bda711b113fe2b38873e61b36713a52117d83c09 on 2026-12-14 UTC. This page holds counts only: it omits repository names, file paths, route paths, table names, and source text from the measured repositories.

## Threshold

The Unknown share of handler sink obligations is compared with 40 percent; a stretch target of 25 percent is also recorded. The share is a count of obligations, not of causes.

## Results by repository

Other obligations are obligations outside handler closures, reported separately.

| Repository | Language | Source files | Handler obligations | Unknown | Unknown share | StaticCandidate | EstablishedUnderModel | Other obligations |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| TypeScript service A | TypeScript | 72 | 94 | 83 | 88.3 percent | 11 | 0 | 79 |
| Python service B | Python | 113 | 0 | - | - | - | - | 0 |

For TypeScript service A, all 79 obligations outside handler closures are Unknown.

## Unknown handler obligations by cause

Counts below are for TypeScript service A (an HTTP API service with 72 source files). One obligation can list several causes, so the first column can sum to more than the Unknown count.

| Cause | Obligations listing it | Obligations with only this cause |
| --- | --- | --- |
| UnsupportedSql | 44 | 38 |
| UnsupportedConstruct | 30 | 16 |
| UnboundResource | 11 | 11 |
| OpaqueCall | 10 | 2 |
| BudgetExceeded | 2 | 2 |

The "Obligations with only this cause" column sums to 69; the remaining 14 Unknown handler obligations list two causes (8 list OpaqueCall with UnsupportedConstruct, and 6 list UnsupportedConstruct with UnsupportedSql).

## SQL outside the Phase A subset

On TypeScript service A, all 44 UnsupportedSql handler obligations use SQL outside the Phase A subset. Of those 44, 26 use a join, a subquery, or a common table expression (24 joins, 11 subqueries, and 5 common table expressions; one statement can use several). The other 18 are single-table statements with a clause the subset does not accept: 10 use ORDER BY, LIMIT, or OFFSET; 6 use WHERE predicates beyond key equality or casts; and 2 use an INSERT conflict clause. These stay Unknown in this phase because they are outside the Phase A subset, so the Unknown share cannot fall below 46.8 percent on this repository until the subset grows.

## Repositories without a number

- Python service B (an HTTP API service with 113 source files and 1662 enumerated functions): 0 obligations, because Python is coverage-only until its deep frontend is promoted, and its handler sinks cannot be named in the current policy format.
- A second TypeScript HTTP API service: its only handler file is a whole-file parse error caused by a real syntax error in that repository, so it is excluded fail-closed and gives no number.

## Not covered

No false-candidate review of the StaticCandidate findings was performed, and ORM sinks are not covered. The measured code is private, so the numbers cannot be rerun from this repository; `cargo test -p veryn-cli --test unknown_rate_doc` only checks the page's internal consistency.
