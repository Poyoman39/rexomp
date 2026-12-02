#!/bin/bash
# Phase 4 acceptance (§21.2 row 4): kill -9 the core at random under spawn/wrap, intent and ping
# load, with two masters delivering pings, then check nothing was lost or duplicated.
# Everything lives under a scratch dir and a scratch Rex session, both deleted at the end.
# Usage: scripts/chaos-core.sh [rexomp_tabs=6] [notes=150] [pings=80]
set -u
BIN=${REXOMP_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/debug/rexomp}
REXOMP_TABS=${1:-6} NOTES=${2:-150} PINGS=${3:-80}
T=$(mktemp -d /tmp/rexomp-chaos.XXXXXX)
export REXOMP_STATE="$T/state" XDG_CONFIG_HOME="$T/config" REXOMP_BIN="$BIN"
errors="$T/errors.log"; : > "$errors"
run() { "$@" >> "$T/out.log" 2>&1 || echo "exit $?: $*" >> "$errors"; }

git init -q -b main "$T/seed" && git -C "$T/seed" commit -q --allow-empty -m init
git clone -q --bare "$T/seed" "$T/origin.git" && git clone -q "$T/origin.git" "$T/repo"
cat > "$T/agent.sh" <<'AGENT'
set -e
echo "$REXOMP_SLUG" > "$REXOMP_SLUG.txt" && git add . && git commit -qm "$REXOMP_SLUG" && git push -q origin HEAD
printf 'Result: success\n\nDone.\n\nomp session: chaos\n' | "$REXOMP_BIN" memory put "summaries/$REXOMP_SLUG.md" --base none
"$REXOMP_BIN" wrap --result success
AGENT
export REXOMP_TEST_AGENT_CMD="sh $T/agent.sh"
printf '# Brief\n\nChaos.\n' > "$T/brief.md"

SESSION=$(rex --timeout 5s new "rexomp-chaos-$$" -c "$T/repo" --json -- sh | sed -n 's/.*"session_id": *"\([^"]*\)".*/\1/p' | head -1)
REX_BLOCK=$(rex --timeout 5s block ls -s "$SESSION" --json | sed -n 's/.*"block_id": *"\([^"]*\)".*/\1/p' | head -1)
export REX_BLOCK
cleanup() { kill $KILLER $M1 $M2 ${CORE:-} 2>/dev/null; "$BIN" core stop >/dev/null 2>&1; rex --timeout 5s kill "$SESSION" >/dev/null 2>&1; }
trap cleanup EXIT

"$BIN" debug inbox deliver --master m1 --transcript "$T/m1.jsonl" --watch 2>>"$errors" & M1=$!
"$BIN" debug inbox deliver --master m2 --transcript "$T/m2.jsonl" --watch 2>>"$errors" & M2=$!

# The killer: SIGKILL whatever core leads, every 0.3–1.2 s.
( while :; do
    sleep "0.$(( (RANDOM % 9) + 3 ))"
    pid=$(cat "$REXOMP_STATE/core.lock" 2>/dev/null)
    [ -n "$pid" ] && ps -p "$pid" -o command= | grep -q 'rexomp core' && kill -9 "$pid" && echo kill >> "$T/kills"
  done ) & KILLER=$!

cd "$T/repo"
i=0; while [ $i -lt "$REXOMP_TABS" ]; do
  run "$BIN" spawn "chaos-$i" --brief "$T/brief.md" --type chore --title "chaos $i"
  i=$((i + 1))
done
i=0; while [ $i -lt "$NOTES" ]; do
  run "$BIN" debug note set "n$i" "v$i"
  [ $((i % 2)) -eq 0 ] && [ $((i / 2)) -lt "$PINGS" ] && run "$BIN" debug inbox post "ping $i"
  [ $i -eq $((NOTES / 3)) ] && kill -9 $M2 && echo "m2 killed" >> "$T/out.log"
  i=$((i + 1))
done
i=$((NOTES / 2)); while [ $i -lt "$PINGS" ]; do run "$BIN" debug inbox post "ping x$i"; i=$((i + 1)); done

# Let the rexompTabs wrap under fire, then stop the killer and let a core settle everything.
deadline=$(( $(date +%s) + 120 ))
until [ "$(ls "$REXOMP_STATE/memory/summaries/archive" 2>/dev/null | wc -l)" -ge "$REXOMP_TABS" ] || [ "$(date +%s)" -ge $deadline ]; do sleep 1; done
kill $KILLER; wait $KILLER 2>/dev/null
# A foreground core: autostart may be throttled right after so many deaths.
"$BIN" core run >/dev/null 2>&1 & CORE=$!
# The dead m2's claims are recovered on the core's 15 s sweep.
sleep 20
"$BIN" core status > "$T/status.txt" 2>&1

want=$(( REXOMP_TABS + PINGS ))
done_count=$(ls "$REXOMP_STATE/inbox/done" 2>/dev/null | wc -l | tr -d ' ')
markers=$(cat "$T"/m1.jsonl "$T"/m2.jsonl 2>/dev/null | awk '{print $2}' | sort)
delivered=$(printf '%s\n' "$markers" | grep -c . )
dups=$(printf '%s\n' "$markers" | uniq -d | grep -c . )
notes=$("$BIN" debug note ls | grep -vc pending)
wrapped=$(grep -c '"status": "wrapped"' "$REXOMP_STATE/rexomp-tabs.json")
pending=$(sed -n 's/^pending *\([0-9]*\).*/\1/p' "$T/status.txt")
rejected=$(sed -n 's/^rejected *\([0-9]*\).*/\1/p' "$T/status.txt")
echo "kills $(wc -l < "$T/kills" | tr -d ' ')  rexompTabs wrapped $wrapped/$REXOMP_TABS  notes $notes/$NOTES"
echo "pings delivered $delivered/$want  duplicates $dups  done/ $done_count  left: $("$BIN" debug inbox ls | tr '\n' ' ')"
echo "intents pending $pending  rejected $rejected  client errors $(wc -l < "$errors" | tr -d ' ')"
cat "$errors"
if [ "$wrapped" -eq "$REXOMP_TABS" ] && [ "$notes" -eq "$NOTES" ] && [ "$delivered" -eq "$want" ] && [ "$dups" -eq 0 ] \
  && [ "$pending" = 0 ] && [ "$rejected" = 0 ] && [ ! -s "$errors" ]; then
  echo PASS; rm -rf "$T"
else
  echo "FAIL (kept $T)"; exit 1
fi
