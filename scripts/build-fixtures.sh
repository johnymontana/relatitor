#!/usr/bin/env bash
# Build the test fixture databases with the `relate` CLI.
#
#   scripts/build-fixtures.sh
#
# Reads Cypher files from fixtures/src/ and writes every fixture to
# fixtures/out/, twice: as a directory store (fixtures/out/<name>/) and as a
# single-file bundle (fixtures/out/<name>.rl). fixtures/out/ is deleted and
# rebuilt on every run, so running the script again gives the same result.
# Nothing outside fixtures/out/ is opened for writing.
#
# Exit status: 0 on success, 3 when the relate CLI is not on PATH, and the
# relate exit status when a build step fails.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src="$root/fixtures/src"
out="$root/fixtures/out"

# The version the fixtures were written and checked against.
expected_version="v1.6.0"

if ! command -v relate >/dev/null 2>&1; then
    echo "build-fixtures: the relate CLI is not on PATH; fixtures not built." >&2
    echo "build-fixtures: install it from https://relatedb.ai, then run this script again." >&2
    exit 3
fi

version_line="$(relate --version | head -n 1)"
case "$version_line" in
    *"$expected_version"*) ;;
    *) echo "build-fixtures: warning: found '$version_line', fixtures were checked against relate $expected_version" >&2 ;;
esac

# Delete and rebuild the output folder. The guard makes sure the path really
# is <repository>/fixtures/out before anything is removed.
case "$out" in
    */fixtures/out) ;;
    *) echo "build-fixtures: refusing to clear unexpected output path" >&2; exit 1 ;;
esac
rm -rf -- "$out"
mkdir -p -- "$out"

# Run a Cypher file against a store in fixtures/out. The store is created on
# first use. Output rows are discarded; errors go to stderr and stop the script.
run_cypher() {
    local store="$1" file="$2"
    relate query --database "$store" --no-agent-mode < "$src/$file" > /dev/null
}

# Build one fixture as a directory store from the listed Cypher files.
build_dir() {
    local name="$1"
    shift
    local file
    for file in "$@"; do
        run_cypher "$out/$name" "$file"
    done
}

echo "build-fixtures: building into fixtures/out with $version_line"

build_dir basic basic.cypher
build_dir typed typed.cypher
build_dir vectors vectors.cypher
build_dir document document.cypher

# ontology: the basic graph plus a stored ontology document. The ontology
# procedures are a preview feature, so this one step opts in. The document is
# passed as a parameter, never spliced into the statement.
build_dir ontology basic.cypher
# shellcheck disable=SC2016 # $ontology is a Cypher parameter, not a shell variable
relate query --database "$out/ontology" --no-agent-mode --preview ontology \
    --param "ontology=$(cat "$src/ontology.yaml")" \
    -c 'CALL db.ontology.set($ontology)' > /dev/null

fixtures=(basic typed vectors document ontology)

# Each directory store is also written as a single .rl file.
for name in "${fixtures[@]}"; do
    relate clone "$out/$name" "$out/$name.rl" > /dev/null
done

# Report the counts `relate info` sees, for comparison with fixtures/README.md.
printf '%-10s %-8s %6s %14s\n' fixture form nodes relationships
for name in "${fixtures[@]}"; do
    for store in "$out/$name" "$out/$name.rl"; do
        info="$(relate info --database "$store")"
        nodes="$(printf '%s\n' "$info" | sed -n 's/^nodes .*: //p')"
        rels="$(printf '%s\n' "$info" | sed -n 's/^relationships .*: //p')"
        form="dir"
        [[ "$store" == *.rl ]] && form=".rl"
        printf '%-10s %-8s %6s %14s\n' "$name" "$form" "$nodes" "$rels"
    done
done
