# GitHub policy

This policy applies to every repository of the `ofan-lang` organization and to
everyone who contributes to them: maintainers, the core team and outside
contributors.

## Roles

| Role        | Who                          | Can                                                    |
| ----------- | ---------------------------- | ------------------------------------------------------ |
| Maintainer  | The project founder          | Everything: settings, merges, releases, roles          |
| Core team   | Invited regular contributors | Push branches to the repository, review, triage issues |
| Triage      | Community helpers            | Label, assign and close issues; no code access         |
| Contributor | Anyone                       | Fork, open issues and pull requests, review            |

Roles are granted by the maintainer after sustained, good-quality contributions.
Access that has not been used for six months is reduced to the previous role.

## Branches

- `main` is protected. It always builds and passes CI.
- Nobody pushes to `main` directly, except the maintainer for `docs:` and
  `chore:` commits.
- Branch names: `<type>/<short-name>`, for example `feat/lexer-numbers`,
  `fix/raw-string-end`, `docs/contributing`.
- Core team members push branches to the repository. Outside contributors work
  from a fork.
- A branch is deleted after its pull request is merged or closed.

## Issues first

- `feat:`, `fix:`, `refactor:` and `test:` work starts from an issue. The
  maintainer confirms the scope in the issue before work begins.
- `docs:` and `chore:` changes may go straight to a pull request.
- A change to the language (syntax, typing, ownership rules, standard library
  surface) starts as an issue labeled `area: language`. It is decided and
  written into _The Ofan Reference_ before any implementation.
- Questions and ideas go to Discussions or the Discord server, not to issues.
- New issues use the issue templates, which add `status: needs-triage`. The
  maintainer or a triager replaces it with `status: confirmed`, or closes the
  issue with a closing label.

## Commits

- [Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`,
  `docs:`, `chore:`, `refactor:`, `test:`, `ci:`, `perf:`. An optional scope
  names the area: `feat(lexer): ...`.
- The subject is imperative, lower case after the colon, without a final period,
  at most 72 characters.
- The body says why, when the subject does not.
- Commits are authored under the contributor's real GitHub identity.
- Allowed trailers: `Closes #N`, `Refs #N` and `Co-authored-by:` for a person
  who wrote part of the change. No other trailers.
- Personal and machine-local tool configuration never enters a repository, its
  history or its `.gitignore`. Keep it in your global git ignore file or in
  `.git/info/exclude`.

## Pull requests

- One change per pull request. It links its issue with `Closes #N`.
- The pull request template is filled in completely.
- CI must pass: format, lint and tests on every supported platform.
- Every rule of the language that a change implements has a test. In the
  compiler, that test is a conformance case that comes from the reference.
- Drafts are welcome for early feedback. Mark the pull request ready when it is
  complete.

## Review and merge

- Anyone may review. Reviews are advisory, except the maintainer's.
- Only the maintainer approves and merges.
- Merges use a merge commit. No squash, no rebase merge.
- Before merging, the base branch is checked explicitly. A pull request whose
  base branch was deleted is retargeted by hand, never assumed.
- Changes to the compiler are checked against the six pillars in
  `docs/PHILOSOPHY.md` of the Ofan repository.

## Labels

| Label                  | Use                                                      |
| ---------------------- | -------------------------------------------------------- |
| `type: bug`            | Something does not work as the reference says            |
| `type: feature`        | New behavior                                             |
| `type: docs`           | Documentation only                                       |
| `type: chore`          | Tooling, CI, dependencies                                |
| `area: language`       | A change to the language itself                          |
| `area: compiler`       | The compiler front end or back end                       |
| `area: reference`      | _The Ofan Reference_                                     |
| `area: editor`         | Editor support                                           |
| `status: needs-triage` | New, not yet reviewed by the maintainer                  |
| `status: confirmed`    | Scope confirmed; ready to work on                        |
| `status: blocked`      | Waits on another issue or a decision                     |
| `good first issue`     | Small, well-defined, with guidance in the issue          |
| `help wanted`          | Open to anyone                                           |
| `duplicate`            | Closed: already reported elsewhere (link it)             |
| `invalid`              | Closed: not a problem with this repository               |
| `wontfix`              | Closed: out of scope or decided against, with the reason |

## Releases

- Versions follow [Semantic Versioning](https://semver.org/). Before 1.0, a
  minor version may break compatibility.
- Each release has a tag `vX.Y.Z` on `main`, a GitHub release and a
  `CHANGELOG.md` entry.
- Only the maintainer creates tags and releases.

## Security

- Vulnerabilities are reported privately, through GitHub's private vulnerability
  reporting, as `SECURITY.md` explains. Never in a public issue.
- Secrets never enter a repository. CI uses repository secrets only.
- Dependencies are kept few, pinned through the lock file and updated in their
  own `chore:` pull requests.

## Repository settings

Every repository of the organization uses these settings:

- Default branch `main`, protected by a ruleset: pull request required, the CI
  status check required, branch up to date before merging, force pushes and
  deletion blocked. The maintainer may bypass for `docs:` and `chore:`.
- Merge commits enabled; squash and rebase merging disabled. Head branches
  deleted automatically after merge.
- Issues on, Discussions on, Wiki off, Projects off until needed.
- Private vulnerability reporting on. Dependabot alerts and security updates on.
- Topics kept short and accurate.

## Conduct

Everyone follows the code of conduct in `CODE_OF_CONDUCT.md`.
