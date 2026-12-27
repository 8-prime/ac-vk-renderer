# Working model

## Workspace
- Work in the project checkout, `/workspace/ac-vk-renderer`. No worktrees.
- One branch per milestone, from an up-to-date `main`: `m6-foundation`,
  `m7-light-materials`, `m8-trackside`, `m9-shadows-aa`, `m10-reflections-night`.
- `assets/ac/` is read-only and must never be committed or uploaded. This includes textures,
  shaders and renders made from it. Keep such output in the ignored `out/`.
- `out/prototype/` holds throwaway code from planning: use its ideas, do not copy it as it is.
- CC0 assets: see D-021. They live in `~/.local/share/ac-vk/assets`, not in the repository.
- Keep Proton, Wine prefixes and downloads outside the repository, in `~/.local/share/ac-vk/`.
  Verify checksums where upstream publishes them, and pin versions in the setup script.

## Commits and integration
- One commit or more per finished task, including the `.t3loop/` updates. The first iteration
  commits `.t3loop/` itself. Short imperative subject, with the task ID in the body.
- `origin` is the private GitHub repository `8-prime/ac-vk-renderer`. At the end of a milestone,
  push its branch and open a PR into `main` (D-010). `gh` has no login of its own; run
  `t3-vault run github-pr-token -- git -c credential.helper='!gh auth git-credential' push ...`
  and `t3-vault run github-pr-token -- gh ...`.
- At the end of a milestone, and whenever the user should test something, publish a prerelease (D-044):
  `t3-vault run github-pr-token -- scripts/release.sh --publish --notes FILE`, after the push. Never attach
  AC's files or pictures made from them.
- Link every PR in the chat thread with the `link_pull_request` tool, if it exists.
- At the end of a milestone, summarise it in chat (what to look at, how to run it, known gaps)
  and ask the user to review and merge the branch. Wait for that before the next milestone.
  Do not merge into `main` yourself unless the user tells you to in that reply.

## Verification
A task is done when its own proof exists and these pass:
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`, for Linux and for
  `x86_64-pc-windows-gnu`
- `cargo test --workspace`
- `scripts/test-wine.sh` (end-to-end tests under Xvfb, Wine, DXVK and lavapipe; exists from T-005)

Also:
- Vulkan validation layers must report no errors in native renderer tests.
- End-to-end tests must confirm that DXVK is in use, not WineD3D, and which Vulkan driver ran.
- Look at rendered images yourself before accepting them as references. A test that only
  compares with our own earlier output does not prove correctness.
- Every change of the look needs before and after pictures of the views in `docs/rendering-plan.md`.
  Embed them in chat from `out/`. The user judges the look, the tests only guard against accidents.
- Effects that depend on movement (level of detail, wind, shimmer) need a short video, not a still.
- Do not state or estimate GPU speed from lavapipe (D-022).
- Tests must stay fast on lavapipe: small pictures and synthetic scenes. Keep `cargo test` below
  five minutes in total; mark heavier ones `#[ignore]` and run them at the end of a milestone.
- Commit reference images only for synthetic scenes. References from AC assets stay in `out/`.

## Parallelism and delegation
- Subagents only for read-only research: broad searches, long specs, upstream source.
- The iteration agent writes all code itself, one task at a time.

## Escalation
Decide alone: crate choice, module layout, internal APIs, tests, task splitting.
Ask the user before:
- anything on the host or needing root: packages, kernel modules, boot settings, reboot,
  container settings. Give the exact command; the user runs it.
- changing scope, the definition of done or an accepted decision, including the switch to the
  DXVK-device fallback
- copying third-party source, or adding a dependency with a copyleft or Ms-PL licence
- sending anything to an external service, or adding a remote. Downloading CC0 assets is allowed.
- using an asset that is not clearly CC0, or one that needs an account or a payment
- requiring a GPU feature beyond D-017, or using impostors for trees (D-020)
- needing files, logs, captures or benchmark runs from the user's PC
If the design does not hold up, report the evidence. After two failed approaches to the same
problem, stop and ask.
