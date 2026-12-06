#!/usr/bin/env bash
# Line counts for the plugin crates and the generated output.
#
#   scripts/loc.sh            # Rust lines per crate, generated lines per target
#   GEIRS=path/to/geirs scripts/loc.sh
#
# (a) Rust lines per crate: `src/` (*.rs), `tests/` (*.rs), `templates/`
#     (every file) and the embedded runner sources (`src/*.txt`).
# (b) Generated lines per target of the support matrix, on Acme and on the
#     whole fixture corpus (every `fixtures/specs/**/openapi*` except
#     `errors/`), generated with default options. `.geirs-manifest.json` is
#     not counted. A fixture a target rejects counts 0 and is reported.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# Lines of the files `find "$@"` lists (0 when there are none).
count_files() {
    { find "$@" -type f -print0 2>/dev/null || true; } | sort -z | xargs -0 cat 2>/dev/null | wc -l | tr -d ' '
}

echo "## Rust lines per crate"
echo
echo "| crate | src | tests | templates | runner sources |"
echo "|---|---:|---:|---:|---:|"
tot_src=0; tot_tests=0; tot_tpl=0
for dir in crates/geirs-plugin crates/geirs-lang-*; do
    name="$(basename "$dir")"
    ns=$(count_files "$dir/src" -name '*.rs')
    nt=$(count_files "$dir/tests" -name '*.rs')
    np=$(count_files "$dir/templates")
    nr=$(count_files "$dir/src" -name '*.txt')
    echo "| $name | $ns | $nt | $np | $nr |"
    if [ "$name" != geirs-plugin ]; then
        tot_src=$((tot_src + ns)); tot_tests=$((tot_tests + nt)); tot_tpl=$((tot_tpl + np))
    fi
done
echo "| **lang crates total** | $tot_src | $tot_tests | $tot_tpl | |"
echo

geirs="${GEIRS:-}"
if [ -z "$geirs" ]; then
    cargo build -q --release -p geirs
    geirs="${CARGO_TARGET_DIR:-$root/target}/release/geirs"
fi

# Every language/models/transport combination `geirs plugins` lists (a
# pair the capability check rejects shows up as rejected below).
targets="$("$geirs" plugins | awk '
    /^[^ ]/ { if (lang != "") emit(); lang = $1; nm = 0; nt = 0; next }
    $1 == "models" { m[++nm] = $2 }
    $1 == "transport" { t[++nt] = $2 }
    function emit(  i, j) { for (i = 1; i <= nm; i++) for (j = 1; j <= nt; j++) print lang, m[i], t[j] }
    END { if (lang != "") emit() }
')"
spec_list="$(find fixtures/specs -name 'openapi*' -not -path '*/errors/*' | sort)"
nspecs=$(printf '%s\n' "$spec_list" | grep -c .)
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

count() { # spec lang models transport -> lines (or "-" when rejected)
    local out="$tmp/out"
    rm -rf "$out"
    if "$geirs" generate "$1" -l "$2" --models "$3" --transport "$4" -o "$out" -q >/dev/null 2>&1; then
        count_files "$out" -not -name '.geirs-manifest.json'
    else
        echo "-"
    fi
}

echo "## Generated lines per target (default options)"
echo
echo "| target | Acme | corpus ($nspecs specs) | rejected |"
echo "|---|---:|---:|---:|"
printf '%s\n' "$targets" | while read -r lang models transport; do
    acme=$(count fixtures/specs/acme/openapi.json "$lang" "$models" "$transport")
    corpus=0; rejected=0
    for s in $spec_list; do
        n=$(count "$s" "$lang" "$models" "$transport")
        if [ "$n" = "-" ]; then rejected=$((rejected + 1)); else corpus=$((corpus + n)); fi
    done
    echo "| $lang/$models/$transport | $acme | $corpus | $rejected |"
done
