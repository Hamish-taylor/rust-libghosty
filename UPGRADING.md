# Upgrading Ghostty

This repository is optimized for a pinned Ghostty checkout plus localized fixes in `ghostty-sys`.

## Workflow

1. Update `vendor/ghostty` to the desired upstream commit.

   Refresh the vendored Ghostty snapshot from upstream and replace the existing tree at that commit.

2. Record the new pinned commit in `README.md`.

3. Rebuild the workspace:

   ```sh
   cargo build
   ```

4. If upstream changed the C headers:

   - let `ghostty-sys/build.rs` regenerate the bindings
   - fix any raw ABI breakage in `crates/ghostty-sys`

5. Fix wrapper breakage in `crates/ghostty`.

   Keep the wrapper close to upstream semantics so this step stays small.

6. Run the smoke test:

   ```sh
   cargo run -p minimal
   ```

7. If the build contract changed upstream, update:

   - `crates/ghostty-sys/build.rs`
   - this document
   - `README.md`

## Current build contract

- `ghostty-sys` invokes `zig build` against vendored Ghostty.
- The wrapper currently builds `libghostty-vt`, not full `libghostty`.
- The build is native-only for now; `HOST` must equal `TARGET`.
- The build passes `-Dsimd=false` so static Rust linking does not require extra SIMD/C++ native dependencies.

## Notes

- The current wrapper targets `libghostty-vt`.
- Full `libghostty` is not wrapped yet because the public embedding API is still underdocumented and upstream currently uses it primarily from the macOS app.
- `ghostty-sys` intentionally owns almost all upstream-facing churn.
