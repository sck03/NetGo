# Project-local development files

- Keep generated test data, temporary databases, test executables, probe scripts,
  logs, screenshots, dependency caches and downloaded development tools inside
  this checkout. On this workstation the project is `E:\NetGo`; do not create
  these files in the system C: drive or the OS default temporary directory.
- On Windows, run targeted commands through `scripts/run-local.ps1`, or source
  `scripts/project-environment.ps1` in the same PowerShell process before running
  the command. Child processes must inherit that environment. Do not override it
  with paths outside the project.
- Put ad hoc tests and their outputs under `.cache/tests/<task>/`, shared caches
  and temporary data under `.cache/toolchain/`, and downloaded tools under
  `.tools/`. Use explicit project-local output paths for logs and screenshots.
  These directories are ignored by Git; keep reusable test source in `tests/`.
- Change only process-local environment variables. Do not redirect the user's
  global TEMP, profile, installed runtimes or shared system toolchains.
- For requested cleanup, review candidates and then remove unused artifacts
  automatically. Before deleting, verify that every resolved path stays inside
  this checkout, is generated or untracked, is not in use, and is not a business
  database or user data. Keep any audit manifest or deletion log under
  `.cache/cleanup/<task>/`. Do not leave final deletion to the user. Run
  `clean-workspace.ps1 -Apply` only after its dry-run scope has been reviewed.
