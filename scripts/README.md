# GitHub issue relationship scripts

Two scripts for reading the relationships between GitHub issues. Both are thin
facades over the GraphQL API reached through the already authenticated `gh`
CLI, so there is no token handling and no HTTP client to configure.

They support this repository's tooling rather than being part of the `al`
crate, which is why they are scripts and not Rust.

| script | purpose |
|---|---|
| `gh_issue_graph` | emit `(from, to, type)` triples for a set of seeds or a whole repository |
| `gh_issue_sweep` | sweep every issue in a repository, resolving it from the `origin` remote |

`gh_issue_sweep` adds nothing but remote resolution; everything else is
`gh_issue_graph`, and `gh_issue_graph --help` is the authoritative reference
for the output shape.

## Usage

```console
# every subgraph in the current repository
scripts/gh_issue_sweep

# every subgraph in a named repository
scripts/gh_issue_sweep --repo OWNER/REPO

# only open issues in the enumerated set
scripts/gh_issue_sweep --states open

# the subgraph a single issue belongs to
scripts/gh_issue_graph OWNER/REPO#NUMBER
```

## Output shape

Output is TSV. The first three columns are the triple; the next two record the
state of each endpoint and the last records the subgraph the row belongs to:

```
from  to  type  from_state  to_state  component
```

`from` is the issue whose relationship field was read and `type` is that field
name. Identity is the issue URL rather than the number, because numbers collide
across repositories.

Mirror pairs appear by design: `#40 blocking #7` and `#7 blockedBy #40` are the
same underlying relation read from two ends, and both are emitted because the
type carries the direction. Collapsing them is a rendering concern and is
deliberately not done here.

Rows are grouped by `component`, which numbers the connected components of the
undirected projection of the edge set. Issues with no relationships are emitted
as singleton components with empty `to` and `type`, so a sweep accounts for
every issue rather than only the linked ones.

Ordering is imposed locally because the API offers no order-by-number:
components are ordered by their lowest issue number and rows within one by
issue number.

## Relationship types

In scope: `blockedBy` `blocking` `parent` `relatesTo` `subIssues`
`trackedIssues` `trackedInIssues`

Excluded: `linkedBranches` and `closedByPullRequestsReferences`. Both are
relation-bearing on `Issue` but target branches and pull requests rather than
issues, so they cannot form an issue-to-issue triple. The exclusion is recorded
in the output header rather than applied silently.

Cross-references are also out of scope. They are mention-driven and
self-feeding, so including them would make the tool's output change the graph
it reports.

## Criteria filtering

`--states` selects the enumerated set only and never prunes edges. A closed
issue reached by traversal is kept with its state recorded, so filtering to
open issues does not sever a chain that runs through a closed issue.

This is a default rather than a constraint. The alternative — dropping edges
that touch a filtered-out issue — would silently change the shape of the graph
rather than just the set of issues asked for.

## Requirements

`gh` (authenticated) and `jq`. Connections are paginated to exhaustion, since
a truncated page would yield an incomplete subgraph.

## Other scripts in this directory

`gh_project_field` is not a relationship script. It reads and writes GitHub
Project V2 field values on an issue by name, and is documented here only
because it lives alongside the scripts above.

The ProjectV2 API addresses an item, a field and an option by opaque id
(`PVTI_...`, `PVTSSF_...`, and an option id), and exposes
`ProjectV2ItemFieldValue` and `ProjectV2FieldConfiguration` as unions that
cannot be selected from directly. None of those ids are discoverable from the
issue itself, and the union requirement is not signalled by any error until a
query has already been written. This script resolves names to ids and writes
the inline fragments, so callers pass names only.

```console
# every field value the issue has, as field<TAB>value
scripts/gh_project_field get --project 1 86

# set a single-select field by field name and option name
scripts/gh_project_field set --project 1 --field Status --option In progress 86
```

`--project` is required and has no implicit default: an issue can appear on
more than one board, and guessing a board is worse than failing. It takes
`OWNER/NUMBER` or a bare `NUMBER` resolved against the repository owner.

An unresolvable field or option name fails by naming the offending value and
listing the valid alternatives, rather than returning a GraphQL parse error.

### Relation to `gh_dispatch`

`gh_dispatch` moves a candidate from `Blocked` back to `Backlog` to have it
re-groomed. That transition is expressible as a single invocation of this
script:

```console
scripts/gh_project_field set --project "$PROJECT" --field Status --option Backlog "$number"
```

`gh_dispatch` reaches the same board state through two hardcoded ids,
`STATUS_FIELD_ID` and `STATUS_BACKLOG_OPTION_ID`. Resolving `Status` and
`Backlog` by name yields exactly those ids, so the two forms are equivalent:

```
gh_dispatch hardcodes: field=PVTSSF_lAHOAA6cYM4BvPFdzhtQD0w option=f75ad846
tool resolves:         field=PVTSSF_lAHOAA6cYM4BvPFdzhtQD0w option=f75ad846
```

`gh_dispatch` is not migrated to this script; the equivalence is recorded here
as the demonstration.

### `crate_source_path`

`crate_source_path` is not a GitHub script at all. It resolves a dependency
crate's source directory in the local cargo registry, and is recorded here
because it lives in this directory.

A crate's source location is the registry index directory plus a
`<crate>-<version>` name. The index directory is `index.crates.io-<hash>`, and
the hash varies by machine and cargo version, so it is discovered from the local
layout rather than hardcoded. Resolving the path is therefore mechanical, and
doing it in model-space costs a `find` or `ls` probe per lookup.

```console
# the path of a crate's source directory
scripts/crate_source_path oi-kit-agent

# a specific version
scripts/crate_source_path base64 0.22.1
```

`-` and `_` are treated as the same character, because cargo refers to a crate
by either spelling and the registry holds both: `oi_kit_agent` and
`oi-kit-agent` resolve to the same directory.

The absolute path goes to stdout and diagnostics to stderr, so stdout can be
captured directly. When several versions are present and no version is given,
every matching path is printed and the ambiguity is stated on stderr; no version
is chosen on the caller's behalf. A name with no match exits non-zero and names
what was searched for, so the negative does not need confirming by re-probing.

`CARGO_HOME` is honoured, falling back to `$HOME/.cargo`.
