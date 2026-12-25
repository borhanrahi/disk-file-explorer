# RustEx Project Rules (`E:\Work\disk-file-explorer`)

## HARD RULES
- **NEVER push to GitHub** (`git push` is forbidden). Commit locally only.
- **NEVER stop with a broken build or failing test.** If `cargo check`, `cargo test`, or `cargo build` fails, your next output MUST be a tool call to fix the root cause—not a summary asking to continue. Stop only after 3 distinct failed attempts on the same error.
- **NEVER run `cargo clean`** per task (build artifacts are 6–9 GiB). Clean only when explicitly asked.
- **Keep going across slices:** Commit locally per completed component/feature with a plain, human message; do not pause between slices to ask for permission.

## Architecture & Component Rules
The desktop app is **one crate and one `Cargo.toml`**. Components are Rust modules, not crates—keep it that way.

### Layout
- Shell UI components: `apps/desktop/src/app/components/<name>.rs`, registered in `components/mod.rs`.
- `app.rs` holds shared state (`ExplorerApp`, its fields, cross-module enums/value types, navigation/file-operation logic, and `impl Render for ExplorerApp`).
- Each component file owns its imports and its own `impl ExplorerApp { ... }` block.

### Visibility
- Shared state stays private on `ExplorerApp` (child modules can access it directly).
- Used from another module: `pub(crate)`.
- Used only in its own module: plain `fn`.
- Types named by a sibling module: `pub(crate)`; otherwise private.
- Never widen visibility "just in case".

### Extraction Recipe (Refactors)
1. Move one component at a time—no behavior changes in the same commit.
2. Never split across an `impl` boundary. `impl Render for ExplorerApp` stays in `app.rs`; do not move its header or closing brace.
3. Free helpers used by one component move with it; helpers shared by 2+ stay in `app.rs` (or a common module).
4. Run `cargo check -p rustex` (or `--workspace` if shared crates changed). Fix all errors and any **new** warnings in files you touched—do not refactor unrelated pre-existing warnings.
5. Commit each component separately with a plain, human message once its check passes.

## Toolchain (Windows PowerShell)
- Default toolchain on `PATH`: rustup MSVC with Visual Studio 2022 `link.exe`.
- Fallback only if `link.exe` is missing: rustup GNU toolchain at `$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\bin\` (point `$env:RUSTC` and `$env:RUSTDOC` into it for `check`/`test`).

## Verification & Smoke Test Flow
1. **While iterating:** Run `cargo check -p rustex` (fast) and matching unit tests (`cargo test -p rustex <filter>`). Fix failures immediately and re-run until green.
2. **Before finishing any task:**
   - Run `cargo check --workspace` and the relevant tests.
   - Run `cargo build -p rustex`.
3. **Smoke test (for UI, runtime, or structural changes):** Start the binary detached with `Start-Process` (never `&`, which blocks in PowerShell), verify it stays alive, capture a screenshot if a screen-capture tool is available, then close it:
   ```powershell
   $p = Start-Process -FilePath ".\target\debug\rustex.exe" -PassThru
   Start-Sleep -Seconds 3
   $p.Refresh()
   if ($p.HasExited) { throw "rustex exited early with code $($p.ExitCode)" }
   # Take screenshot here if tool is available, then close:
   Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue