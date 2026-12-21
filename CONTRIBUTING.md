# Contributing to RustEx

Thanks for looking! Bug reports, fixes, features, docs and translations are all welcome.

## How changes land

`main` is protected and **nothing is auto-merged**. Every change arrives as a pull request
and stays open until it has been reviewed and tested by the maintainer, so expect a
conversation and possibly a few change requests. **Only the maintainer merges.**

## Workflow

1. Fork the repository (or make a branch if you already have write access).
2. Create a topic branch: `git checkout -b fix/my-change`.
3. Keep the change focused, and add tests where it makes sense.
4. Run the checks:
   ```sh
   cargo check --workspace
   cargo test --workspace
   cargo fmt --check
   ```
5. Open a pull request against `main` and fill in the template: what changed, why, and how
   you tested it.

Never force-push to `main`, never push someone else's branch, and don't bump the app
version - release versions are bumped automatically by the release workflow.

## Where things live

- `apps/desktop/` - the GPUI-CE app; UI components in `src/app/components/`, one module each.
- `crates/vfs/` - the filesystem layer: listing, drives, `$MFT` scan, cache, transfers, cleanup,
  Properties data, shell integration.
- `crates/core/` - pure domain types and logic.
- `crates/nearby/` - Nearby Send.
- `AGENTS.md` - component rules; `STATUS.md` - what ships and what's pending;
  `UPGRADE_PLAN.md` - the plan and reference notes.

## For the maintainer: locking the repo down

The repository settings that back this policy (do them once in **Settings**):

- **General → Pull Requests**: turn *off* **Allow auto-merge** (and the merge queue if shown).
- **Branches → Branch protection for `main`**:
  - Require a pull request before merging, with **1 approval**, *dismiss stale approvals*
    and *require review from Code Owners*;
  - **Restrict who can push to matching branches** → only `borhanrahi`;
  - leave *Do not allow bypassing* off so the owner can still push directly.
- **Collaborators**: contributors only need a fork - don't grant write access.

Or with an authenticated `gh`:

```sh
gh api -X PATCH repos/borhanrahi/rustex -F allow_auto_merge=false
gh api -X PUT repos/borhanrahi/rustex/branches/main/protection --input - <<'JSON'
{
  "required_status_checks": null,
  "enforce_admins": false,
  "required_pull_request_reviews": {
    "dismiss_stale_reviews": true,
    "require_code_owner_reviews": true,
    "required_approving_review_count": 1
  },
  "restrictions": { "users": ["borhanrahi"], "teams": [], "apps": [] },
  "allow_force_pushes": false,
  "allow_deletions": false
}
JSON
```

## Reviewing a pull request locally

```sh
gh pr checkout <number>
cargo build -p rustex
cargo test -p dfe-core -p dfe-vfs
target/debug/rustex.exe    # a quick look at the change
```

## License

By contributing you agree that your contributions are licensed under the repository's
[MIT license](LICENSE).
