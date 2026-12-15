#!/usr/bin/env bash
# Sourced by check-gate.sh and check-axioms.sh.

# module_file MODULE: the source path of a module.
module_file() {
  echo "${1//.//}.lean"
}

# modules_in SRC DIR...: the module names of the Lean sources under each DIR.
modules_in() {
  local src=$1 path
  shift
  (cd "$src" && find "$@" -type f -name '*.lean' | LC_ALL=C sort) | while IFS= read -r path; do
    path=${path%.lean}
    echo "${path//\//.}"
  done
}

# seal SRC DEST PATH...: copies the package files of SRC and the given Lean files, and the Lean
# sources under the given directories. Only what the approval covers (and what it imports) is
# passed: lake builds nothing else in the trusted tree, so a module outside it never runs there.
seal() {
  local src=$1 dest=$2 path file
  shift 2
  mkdir -p "$dest"
  cp "$src/lakefile.toml" "$src/lake-manifest.json" "$src/lean-toolchain" "$dest/"
  for path in "$@"; do
    if [[ -d $src/$path ]]; then
      (cd "$src" && find "$path" -type f -name '*.lean') | while IFS= read -r file; do
        mkdir -p "$dest/$(dirname "$file")"
        cp "$src/$file" "$dest/$file"
      done
    else
      mkdir -p "$dest/$(dirname "$path")"
      cp "$src/$path" "$dest/$path"
    fi
  done
}

# sealed_hint: what a failed sealed build most likely means.
sealed_hint() {
  echo "the sealed build failed: a module of the approved model and statements imports a proof module or a module outside them (see the log above)"
}
