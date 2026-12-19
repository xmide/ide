#!/bin/sh
# Builds rust.wasm, the grammar the tests of xm_syntax load: tree-sitter-rust as a
# tree-sitter WebAssembly grammar, which is what `tree-sitter build --wasm` makes.
#
#   build.sh <the src folder of tree-sitter-rust> <the folder of rust-lld>
#
# The file here was built from tree-sitter-rust 0.24.2 (MIT, see LICENSE), where
# highlights.scm comes from too, with Apple clang 21 and the rust-lld of Rust 1.94.1. It needs a clang that
# knows the wasm32 target and a linker called wasm-ld: rust-lld is one under that name.
# The headers in include/ declare the few functions of the C library a grammar uses, which
# tree-sitter gives it when it runs.
set -eu
grammar=$1
lld=$2
here=$(cd "$(dirname "$0")" && pwd)
tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
ln -s "$lld/rust-lld" "$tools/wasm-ld"
PATH="$tools:$PATH" clang --target=wasm32-unknown-unknown -ffreestanding -nostdlib \
    -fPIC -shared -Os -fvisibility=hidden -fno-exceptions \
    -I "$here/include" -I "$grammar" \
    -Wl,--export=tree_sitter_rust -Wl,--allow-undefined -Wl,--no-entry \
    -o "$here/rust.wasm" "$grammar/parser.c" "$grammar/scanner.c"
