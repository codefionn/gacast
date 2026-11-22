---
name: update-changelog
description: >-
  Add or update an entry in CHANGELOG.md (Keep a Changelog 1.1.0 format) under
  `## [Unreleased]`. MUST be called after implementing a feature, fixing a bug,
  changing user-visible behavior, deprecating/removing functionality, or making
  a security improvement.
---

# Update Changelog

Keep [CHANGELOG.md](../../../CHANGELOG.md) accurate and up to date whenever a
user-visible fix, feature, change, removal, or security improvement is finished.

`CHANGELOG.md` is embedded into the app and displayed directly in
**Settings > Changelog**, where `## [Unreleased]` is automatically replaced by
the version the app is released under (`workspace.package.version` in
`Cargo.toml`).

## When to use this skill

Call this skill after finishing work that affects users, packagers, or security:

- A new feature or user-facing capability was implemented (`Added`).
- Existing behavior, defaults, or UI wording changed noticeably (`Changed`).
- A feature or option was marked deprecated (`Deprecated`).
- A feature, option, or platform capability was removed (`Removed`).
- A bug, crash, or regression was fixed (`Fixed`).
- A security vulnerability was fixed or hardening was added (`Security`).

Skip updating the changelog for changes with no user-visible impact (internal
refactors, test-only additions, formatting/clippy cleanups, or CI tweaks).

## Steps

1. Read `CHANGELOG.md` at the repository root and inspect the `## [Unreleased]`
   section.
2. Choose the right [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/)
   category (keep categories in this exact order inside `## [Unreleased]`):
   - `### Added` — for new features.
   - `### Changed` — for changes in existing functionality.
   - `### Deprecated` — for soon-to-be removed features.
   - `### Removed` — for now removed features.
   - `### Fixed` — for any bug fixes.
   - `### Security` — in case of vulnerabilities or security hardening.
3. Add one concise, user-facing bullet (`- ...`) under the matching category in
   `## [Unreleased]`:
   - Create the `### <Category>` subsection in the canonical order above if it
     does not exist yet. Do not leave empty subsections.
   - Write for end users, not git log readers: describe *what* changed or was
     fixed for the user rather than listing internal module, struct, or file
     names.
   - Start each bullet with a capital letter and end with a period.
   - Keep bullets plain-text friendly (no raw HTML, nested sub-bullets, or
     complex formatting) because Settings renders each bullet directly.
   - Do **not** edit previously released version sections unless explicitly
     asked to fix a typo.
   - Do **not** create a new version heading unless explicitly cutting a
     release — keep changes under `## [Unreleased]`.
4. Validate `CHANGELOG.md` and the Settings changelog parser:

   ```bash
   cargo test -p gacast-ui --test changelog
   ```

   Confirm the test passes before finishing.
