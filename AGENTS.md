# MUST Folloow
DO NOT PUSH  TO GITHUB

# Component rules

The desktop app is one crate and one `Cargo.toml`. "Components" are Rust modules, not
crates - keep it that way.

## Layout

- Shell UI components live in `apps/desktop/src/app/components/<name>.rs` and are
  registered in `components/mod.rs`.
- `app.rs` keeps the shared state: `ExplorerApp`, its fields, the enums and value types
  that cross module boundaries, navigation/file-operation logic, and `render`.
- A component file owns its imports and its `impl ExplorerApp { ... }` block.

## Visibility

- Shared state stays private on `ExplorerApp`; child modules can read it because Rust
  privacy extends to descendant modules.
- Methods used from another module: `pub(crate)`.
- Methods used only inside their own module: plain `fn`.
- Types that a sibling module must name: `pub(crate)`; otherwise leave them private.
- Never widen visibility "just in case".

## Extraction recipe

1. Move one component at a time - no behavior changes in the same commit.
2. Never split across an `impl` boundary. `impl Render for ExplorerApp` stays in
   `app.rs`; do not move an `impl` header or its closing brace.
3. Free helpers used by one component move with it; helpers shared by two or more stay
   in `app.rs` (or a common module).
4. Run `cargo check --workspace` after each extraction and fix imports until there are
   zero warnings.
5. Commit each component separately with a plain, human message.
6. For structural changes, finish with `cargo build -p disk-file-explorer` and a launch
   smoke test.

## Toolchain on this machine

Use the toolchain on `PATH` - it is a rustup MSVC install with Visual Studio 2022
providing `link.exe`:

```powershell
cargo check --workspace
```

If `link.exe` is ever missing, the rustup GNU toolchain at
`$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\bin\` works too
(`$env:RUSTC` and `$env:RUSTDOC` must point into it for `check`/`test`).

## Task flow

After a task is finished:

1. Run `cargo check --workspace` and the matching tests.
2. Build the app: `cargo build -p disk-file-explorer`.
   A full `cargo clean` + rebuild is **not** required per task - the artifacts are
   6-9 GiB. Clean manually once or twice a day, or when disk space is needed.
3. Launch the exe once as a smoke test, in the background: start it with `&`
   (or `background: true`) so the shell returns at once and the owner keeps working.
   Never hold a foreground tab open on the app window. Take a screenshot of the
   running app (screen capture) to verify what it draws, then close it.
4. Push only when the build succeeds - never push a broken tree.

Commit in small slices as you go (one component or feature per commit), with plain,
human messages. Do not stop to ask between slices; keep going until the task is done.

## Code quality

Apply the `rust-best-practices` skill when reviewing: borrow before cloning, avoid
eager allocation, keep error handling explicit, and prefer small cohesive modules over
one large file.
