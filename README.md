# rust-libghosty

Rust wrappers for vendored Ghostty source.

This repository is split into two crates:

- `crates/ghostty-sys`: raw FFI bindings and build/link integration for vendored Ghostty.
- `crates/ghostty`: a thin safe wrapper intended for application code.

## Current scope

This first cut targets `libghostty-vt`, not the full `libghostty` embedding API.

That choice is deliberate:

- `libghostty-vt` has public headers and working upstream C examples.
- full `libghostty` is still effectively Ghostty-internal and tied to the embedded app runtime
- a VT-first wrapper gives a working Rust integration path with a cheap upstream update loop

The repository layout still follows the intended long-term split, so adding a fuller embedding wrapper later does not require restructuring.

## Layout

```text
vendor/ghostty
crates/ghostty-sys
crates/ghostty
examples/minimal
UPGRADING.md
README.md
```

## Vendored Ghostty

Vendored upstream commit:

`bebca84668947bfc92b9a30ed58712e1c34eee1d`

The `vendor/ghostty` directory is committed directly into this repository as a pinned upstream snapshot.

## Build requirements

- Rust toolchain
- Zig 0.15.x available on `PATH`

`ghostty-sys` builds the vendored `libghostty-vt` automatically from `build.rs`. Consumers only need `cargo build`; they do not need to invoke Zig themselves.

The current `ghostty-sys` build uses Ghostty's `-Dsimd=false` mode so the Rust link step stays fully static and self-contained. That is a deliberate first-pass tradeoff in favor of simple integration; if you later want upstream SIMD acceleration, expect extra native link work in `ghostty-sys`.

## Example

Run the smoke test:

```sh
cargo run -p minimal
```

The example creates a terminal, feeds VT data into it, receives terminal callbacks, and formats the current screen back to plain text.

For a basic GUI terminal backed by a real PTY shell:

```sh
cargo run -p gui-terminal
```
