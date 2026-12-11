#!/bin/sh
# Units, track F: how a real design's pieces and faces fare as units (docs/design-units.md §5).
#
#   sh tests/units_survey.sh DESIGN [PLEAMAR] [OUT]
#
# DESIGN: a design folder with pieces/*/*.plm and faces/*/*.plm (libraries offering a component).
# PLEAMAR: the binary (default target/release/pleamar). OUT: where results go (default a fresh
# folder under $TMPDIR). Every engine run is headless, capped (2.5 GB, 60 s, nice 19) and uses a
# scene cache of OUT's own: never the person's.
#
# For each unit:
#   1. `pleamar --check` twice through the units' cache: status (ok / error / timeout / crash),
#      cold time and cache time (as `--check` says them), wall time of each process, instructions;
#   2. "peeling": in a private copy (OUT/work), each name the unit may not see is declared in the
#      library as what the error suggests (`fact NAME`, `text NAME`…) and the unit checked again,
#      until it compiles or the error is not about a name. That lists every name the unit takes
#      from outside, and the first error that is not one (a language feature, a refusal…).
#
# The design may be private: nothing of its text is printed or kept. Every "…" literal and every
# // comment is masked in what is kept (OUT/*.log) and printed; source excerpts of errors are
# dropped. Only constructs, identifiers, counts, error messages and line numbers remain.
set -u
DESIGN=${1:?usage: units_survey.sh DESIGN [PLEAMAR] [OUT]}
HERE=$(cd "$(dirname "$0")/.." && pwd)
PLEAMAR=${2:-$HERE/target/release/pleamar}
OUT=${3:-$(mktemp -d "${TMPDIR:-/tmp}/units-survey.XXXXXX")}
PEEL_MAX=${PEEL_MAX:-40}
CACHE="$OUT/cache"
rm -rf "$CACHE"
mkdir -p "$CACHE/scenes" "$CACHE/xdg"

mask() { sed -E 's/"([^"\\]|\\.)*"/"…"/g; s://.*$://…:'; }

# Runs `pleamar --check FILE` capped; output (stdout+stderr, masked, without source excerpts) in $2.
# Prints: exit-code wall-ms
run_check() {
    t0=$(date +%s%N)
    systemd-run --user --scope -q -p MemoryMax=2500M -p MemorySwapMax=0 \
        nice -n 19 timeout 60 \
        env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u PLEAMAR_TIMING -u PLEAMAR_SOCKETS \
        PLEAMAR_SCENE_CACHE="$CACHE/scenes" XDG_CACHE_HOME="$CACHE/xdg" PLEAMAR_NO_SKILL_REFRESH=1 \
        "$PLEAMAR" --check "$1" >"$2.raw" 2>&1
    code=$?
    t1=$(date +%s%N)
    # Keep only what is not the design's text: the unit lines, the ok line and error headers.
    grep -E '^(unit   · |[^ ]+: ok · |[^ ]+:[0-9]+:[0-9]+: |one error|[0-9]+ errors|thread .* panicked|error: )' "$2.raw" | mask >"$2"
    rm -f "$2.raw"
    echo "$code $(( (t1 - t0) / 1000000 ))"
}

# Summed over the components of a log: how long (compiled or from the cache), in ms.
took() { grep -E '^unit   · [A-Za-z_0-9]+: (compiled|from the cache) in ' "$1" | grep -oE 'in [0-9.]+ ms' | awk '{s += $2} END {if (NR) printf "%.0f", s}'; }
came() { if grep -qE '^unit   · [A-Za-z_0-9]+: compiled in ' "$1"; then echo compiled; elif grep -qE 'from the cache in' "$1"; then echo cache; fi; }
# Instructions per component: `Piece=4211 MiniFace=327`.
instrs_of() { grep -m1 -E ': ok · ' "$1" | grep -oE 'unit [A-Za-z_0-9]+ · [0-9]+ instructions' | awk '{printf "%s%s=%s", (NR > 1 ? " " : ""), $2, $4}'; }

# The names on line $1 of the unit's copy (its "…" left out).
line_words() { sed -n "${1}p" "$u" | sed -E 's/"([^"\\]|\\.)*"//g' | grep -oE '[A-Za-z_][A-Za-z0-9_]*' | sort -u; }

# A name declared a fact where it was met first (`if(x, mint, …)`), known as a colour from other
# units: declared a colour instead. Prints 1 if it did.
recolour() {
    if grep -qE "^    fact $1 = 0\$" "$u"; then
        sed -i -E "s/^    fact $1 = 0\$/    let $1 = #808080/" "$u"
        sed -i -E "s/^($kind\t$name\t$1\t)fact\$/\1colour/" "$NAMES"
        echo 1
    fi
}

status_of() { # exit code → word
    case $1 in 0) echo ok ;; 1) echo error ;; 124) echo timeout ;; 137) echo killed ;; *) echo "crash($1)" ;; esac
}

# The first error message of a log, as FILE.plm:LINE:COL: message (no folders).
first_error() { grep -m1 -E '^[^ ]+:[0-9]+:[0-9]+: ' "$1" | sed -E 's/^([^ ]*\/)?([^/ ]+):([0-9]+):([0-9]+): /\2:\3:\4: /'; }

TABLE="$OUT/table.tsv"
NAMES="$OUT/names.tsv"
REST="$OUT/rest.tsv"
rm -rf "$OUT/work"
mkdir -p "$OUT/work"
cp -r "$DESIGN/pieces" "$DESIGN/faces" "$OUT/work/"
rm -f "$OUT/colours"
printf 'kind\tunit\tstatus\tfirst (ms)\tsecond (ms)\twall 1st\twall 2nd\tinstructions\tfirst error\n' >"$TABLE"
printf 'kind\tunit\tname\tdeclared_as\n' >"$NAMES"
printf 'kind\tunit\tpeel_status\tpeeled\tthen (ok: its times; else: the error left)\n' >"$REST"

for f in "$DESIGN"/pieces/*/*.plm "$DESIGN"/faces/*/*.plm; do
    [ -f "$f" ] || continue
    kind=$(basename "$(dirname "$(dirname "$f")")")
    name=$(basename "$f" .plm)
    log="$OUT/$kind-$name"
    set -- $(run_check "$f" "$log.cold.log"); c1=$1; w1=$2
    set -- $(run_check "$f" "$log.cache.log"); c2=$1; w2=$2
    cold="$(came "$log.cold.log") $(took "$log.cold.log")"
    cache="$(came "$log.cache.log") $(took "$log.cache.log")"
    instrs=$(instrs_of "$log.cold.log")
    err=$(first_error "$log.cold.log")
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$kind" "$name" "$(status_of "$c1")" "$cold" "$cache" "$w1" "$w2" "${instrs:--}" "${err:--}" >>"$TABLE"

    # Peeling, in a copy of pieces/ and faces/ (so `../../faces/…` imports still resolve); the
    # copy of the unit is put back as it was afterwards.
    [ "$c1" = 1 ] || continue
    w="$OUT/work/$kind/$name"
    u="$w/$name.plm"
    n=0; peel=error; last=""; seen=""
    while [ $n -lt "$PEEL_MAX" ]; do
        set -- $(run_check "$u" "$w/peel.log"); code=$1; wall0=$2
        if [ "$code" = 0 ]; then
            # Peeled: as the unit would be once it may read those names. Its cold and cache times.
            peel=ok; last=""
            set -- $(run_check "$u" "$w/peel2.log")
            last="$(came "$w/peel.log") $(took "$w/peel.log") ms (wall ${wall0} ms), then $(came "$w/peel2.log") $(took "$w/peel2.log") ms (wall $2 ms); $(instrs_of "$w/peel.log")"
            break
        fi
        if [ "$code" != 1 ]; then peel=$(status_of "$code"); last=$(first_error "$w/peel.log"); break; fi
        msg=$(first_error "$w/peel.log")
        [ -n "$msg" ] || msg=$(grep -m1 -vE '^unit   · ' "$w/peel.log")
        nm=""; decl=""; as=""
        case $msg in
        *"is not something this unit can see"*)
            nm=$(printf '%s' "$msg" | sed -nE "s/^[^ :]+:[0-9]+:[0-9]+: '([^']+)' is not something.*/\1/p")
            as=$(printf '%s' "$msg" | grep -oE 'declare it \(`[a-z]+ ' | sed -E 's/declare it \(`//; s/ $//')
            case $nm in
            *.*)
                # A dotted name (`row.hover`: a zone of the host): renamed in the copy, so the rest
                # can be peeled, and declared under its new name.
                printf '%s\n' "$seen" | grep -qxF "$nm" && { last="$msg (still, after renaming it)"; break; }
                flat=$(printf '%s' "$nm" | tr . _)
                re=$(printf '%s' "$nm" | sed 's/\./\\./g')
                sed -i -E "s/(^|[^A-Za-z0-9_.])$re([^A-Za-z0-9_]|\$)/\1$flat\2/g" "$u"
                seen="$seen
$nm"
                printf '%s\t%s\t%s\t%s\n' "$kind" "$name" "$nm" "dotted" >>"$NAMES"
                sed -i -E "0,/^\s*library\b[^{]*\{/s//&\n    fact $flat = 0/" "$u"
                n=$((n + 1)); continue ;;
            esac
            if printf '%s\n' "$seen" | grep -qxF "$nm"; then
                # Declared already and said again: read where a number goes because a colour
                # beside it on that line was declared a fact (`mix(card, mint, …)`).
                l=$(printf '%s' "$msg" | cut -d: -f2); redone=""
                for word in $(line_words "$l"); do
                    [ -f "$OUT/colours" ] && grep -qxF "$word" "$OUT/colours" || continue
                    [ "$(recolour "$word")" = 1 ] && redone=1
                done
                [ -n "$redone" ] && { n=$((n + 1)); continue; }
            fi
            case $as in
            fact) decl="fact $nm = 0" ;;
            text) decl="text $nm = \"\"" ;;
            event) decl="event $nm ->" ;;
            model) decl="model $nm max 1 { v: number }" ;;
            *) last=$msg; break ;;
            esac ;;
        "$name.plm:"*"expected a colour here"*)
            # The word where a colour was expected, if it is a plain name: a colour the host defines.
            l=$(printf '%s' "$msg" | cut -d: -f2); c=$(printf '%s' "$msg" | cut -d: -f3)
            nm=$(sed -n "${l}p" "$u" | cut -c"$c"- | grep -oE '^[A-Za-z_][A-Za-z0-9_]*' | head -1)
            [ -n "$nm" ] || { last=$msg; break; }
            if printf '%s\n' "$seen" | grep -qxF "$nm" && [ "$(recolour "$nm")" = 1 ]; then
                printf '%s\n' "$nm" >>"$OUT/colours"
                n=$((n + 1)); continue
            fi
            as=colour; decl="let $nm = #808080" ;;
        "$name.plm:"*)
            # Another error in the unit's own file: a colour other units take from the host, read
            # on that line and not declared yet, may be why (`if(dark, mint, mix(mint, #…, 0.5))`
            # with `mint` unknown is not read as colours).
            l=$(printf '%s' "$msg" | cut -d: -f2)
            nm=""
            redone=""
            for word in $(line_words "$l"); do
                [ -f "$OUT/colours" ] && grep -qxF "$word" "$OUT/colours" || continue
                if ! printf '%s\n' "$seen" | grep -qxF "$word"; then nm=$word; break; fi
                [ "$(recolour "$word")" = 1 ] && redone=1
            done
            [ -n "$redone" ] && [ -z "$nm" ] && { n=$((n + 1)); continue; }
            [ -n "$nm" ] || { last=$msg; break; }
            as=colour; decl="let $nm = #808080" ;;
        *) last=$msg; break ;;
        esac
        [ "$as" = colour ] && printf '%s\n' "$nm" >>"$OUT/colours"
        if printf '%s\n' "$seen" | grep -qxF "$nm"; then
            # Declared already and still not seen (read in an imported file, or not as declared).
            last="$msg (still, after declaring it)"
            break
        fi
        seen="$seen
$nm"
        printf '%s\t%s\t%s\t%s\n' "$kind" "$name" "$nm" "$as" >>"$NAMES"
        # Declared right after the library's opening line: the error lines move down one each time.
        sed -i -E "0,/^\s*library\b[^{]*\{/s//&\n    $decl/" "$u"
        n=$((n + 1))
    done
    printf '%s\t%s\t%s\t%s\t%s\n' "$kind" "$name" "$peel" "$n" "${last:--}" >>"$REST"
    cp "$f" "$u"
    rm -f "$w/peel.log" "$w/peel2.log"
done
rm -rf "$OUT/work" "$OUT/colours"

echo "== units ($TABLE)"
column -t -s "$(printf '\t')" "$TABLE"
echo
echo "== names taken from outside, by how many units use each ($NAMES)"
tail -n +2 "$NAMES" | cut -f3,4 | sort | uniq -c | sort -rn
echo
echo "== where the host declares each name (files beside pieces/ and faces/, and their chat/ etc.)"
tail -n +2 "$NAMES" | cut -f3 | sort -u | while read -r nm; do
    case $nm in *.*) printf '%s\t(dotted)\n' "$nm"; continue ;; esac
    units=$(tail -n +2 "$NAMES" | awk -F '\t' -v n="$nm" '$3 == n' | wc -l)
    where=$(find "$DESIGN" -name '*.plm' -not -path "$DESIGN/pieces/*" -not -path "$DESIGN/faces/*" -print0 |
        xargs -0 grep -nE "^\s*(let|text|fact|prop|pose|model|event|image|font|color|colour)\s+$nm\b" 2>/dev/null |
        sed -E "s:^$DESIGN/::; s/^([^:]+):([0-9]+):\s*([a-z]+).*/\1:\2 \3/" | tr '\n' ' ')
    printf '%s\t%s units\t%s\n' "$nm" "$units" "${where:-(not declared in the host by name)}"
done | sort -t "$(printf '\t')" -k2 -rn | column -t -s "$(printf '\t')"
echo
echo "== after peeling the names ($REST)"
column -t -s "$(printf '\t')" "$REST"
echo
echo "results in $OUT"
