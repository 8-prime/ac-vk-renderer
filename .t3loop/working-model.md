# Working model

## Workspace
- Work in the project checkout, `/workspace/ac-vk-renderer`. No worktrees.
- One branch per milestone, from an up-to-date `main`: `m1-test-app`, `m2-hook-dll`,
  `m3-shared-texture`, `m4-draw-filter`, `m5-kn5-renderer`.
- `assets/ac/` is read-only and must never be committed or uploaded. This includes textures,
  shaders and renders made from it. Keep such output in the ignored `out/`.
- Keep Proton, Wine prefixes and downloads outside the repository, in `~/.local/share/ac-vk/`.
  Verify checksums where upstream publishes them, and pin versions in the setup script.

## Commits and integration
- One commit or more per finished task, including the `.t3loop/` updates. The first iteration
  commits `.t3loop/` itself. Short imperative subject, with the task ID in the body.
- `origin` is the private GitHub repository `8-prime/ac-vk-renderer`. At the end of a milestone,
  push its branch and open a PR into `main` (D-010). `gh` has no login of its own; run
  `t3-vault run github-pr-token -- git -c credential.helper='!gh auth git-credential' push ...`
  and `t3-vault run github-pr-token -- gh ...`.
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
- sending anything to an external service, or adding a remote
- needing files, logs or captures from the user's PC
If the design does not hold up, report the evidence. After two failed approaches to the same
problem, stop and ask.
