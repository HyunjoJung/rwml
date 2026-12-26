#!/bin/bash -eu
# OSS-Fuzz build script for rwml. Builds the libFuzzer targets and copies them
# (plus seed corpora) into $OUT. Mirrors what the OSS-Fuzz base image expects.
cd "$SRC/rwml"

cargo fuzz build -O --fuzz-dir fuzz

TARGET_DIR="fuzz/target/x86_64-unknown-linux-gnu/release"
for target in parse author edit field render; do
  cp "$TARGET_DIR/$target" "$OUT/"
done

# Seed corpora from committed public .doc/.docx fixtures.
mkdir -p "$OUT/parse_seed_corpus"
find corpus/public/synthetic corpus/public/benchmark/sample -type f \( -name '*.doc' -o -name '*.docx' \) 2>/dev/null -exec cp {} "$OUT/parse_seed_corpus/" \; || true
zip -j "$OUT/parse_seed_corpus.zip" "$OUT/parse_seed_corpus/"* 2>/dev/null || true
cp "$OUT/parse_seed_corpus.zip" "$OUT/edit_seed_corpus.zip" 2>/dev/null || true
cp "$OUT/parse_seed_corpus.zip" "$OUT/field_seed_corpus.zip" 2>/dev/null || true
cp "$OUT/parse_seed_corpus.zip" "$OUT/render_seed_corpus.zip" 2>/dev/null || true
