#!/bin/bash
# End-to-end check of `yonda up`, `yonda stop`, `yonda close`, `yonda drop`, `yonda doctor`, the window channel and a
# stream's record on a single machine.
# A throwaway sshd bound to 127.0.0.1, with a one-off key pair, plays the host.
# Your own SSH setup is not used and no files outside temporary directories are written.
# While it runs, dev servers already running here are also mirrored to (their port + 10000).
#
# YONDA_BIN         the yonda to test as the client (default: a fresh release build)
# YONDA_REMOTE_BIN  the yonda the "host" runs (default: the same one). Point it at another
#                    version to check that old hosts and new clients still understand each other.
# YONDA_TEST_SWIFT_PACKAGE  set by check-all after it builds the native session tests
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -z "${YONDA_BIN:-}" ]; then
  cargo build --release --quiet
  YONDA_BIN="$PWD/target/release/yonda"
fi
BIN="$YONDA_BIN"
REMOTE_BIN="${YONDA_REMOTE_BIN:-$BIN}"
printf 'client: %s (%s)\nhost:   %s (%s)\n' "$BIN" "$("$BIN" version)" "$REMOTE_BIN" "$("$REMOTE_BIN" version)"
TMP="$(mktemp -d)"
# Control sockets need a short path; ssh rejects ones under the default temp directory.
STATE="$(mktemp -d /tmp/yonda-it.XXXXXX)"
OFFSET=10000
UP_PID="" SRV_PID="" KEPT_PID="" SSHD_PID="" HOST_PID="" WATCH_PID=""

cleanup() {
  for pid in "$UP_PID" "$SRV_PID" "$HOST_PID" "$WATCH_PID" "$SSHD_PID"; do
    # One that is held up has to go on to be ended.
    if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; kill -CONT "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
  # Its own group, all of which the test started.
  if [ -n "$KEPT_PID" ]; then kill -KILL -- "-$KEPT_PID" 2>/dev/null || true; fi
  pkill -f -- "-S $STATE" 2>/dev/null || true
  rm -rf "$TMP" "$STATE" "$STATE.app"
}
trap cleanup EXIT

step() { printf '\n== %s\n' "$*"; }
# Relays this test started and that are still running. The ones that were already there
# belong to someone using this machine through Yonda, and are none of the test's business.
RELAYS_BEFORE="$(pgrep -f -- "host attach" | sort || true)"
relays_left() { comm -13 <(printf '%s\n' "$RELAYS_BEFORE") <(pgrep -f -- "host attach" | sort); }

die() { printf 'FAIL: %s\n' "$*" >&2; [ -f "$TMP/up.log" ] && sed 's/^/   up| /' "$TMP/up.log" >&2; exit 1; }

# wait_until <seconds> <command...>: retry until the command succeeds.
wait_until() {
  local deadline=$((SECONDS + $1)); shift
  until "$@" >/dev/null 2>&1; do
    [ "$SECONDS" -lt "$deadline" ] || return 1
    sleep 0.3
  done
}

free_port() {  # a free port in [$1, $2)
  python3 - "$1" "$2" <<'PY'
import random, socket, sys
low, high = int(sys.argv[1]), int(sys.argv[2])
while True:
    port = random.randrange(low, high)
    with socket.socket() as s:
        try:
            s.bind(("127.0.0.1", port))
        except OSError:
            continue
    print(port)
    break
PY
}

step "start a throwaway sshd on loopback"
SSHD_PORT="$(free_port 30000 39000)"
ssh-keygen -q -t ed25519 -N '' -f "$TMP/hostkey"
ssh-keygen -q -t ed25519 -N '' -f "$TMP/id"
mkdir "$TMP/home"
cat > "$TMP/sshd_config" <<CONF
Port $SSHD_PORT
ListenAddress 127.0.0.1
HostKey $TMP/hostkey
AuthorizedKeysFile $TMP/id.pub
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PidFile $TMP/sshd.pid
SetEnv HOME=$TMP/home
CONF
cat > "$TMP/ssh_config" <<CONF
Host yonda-it
  HostName 127.0.0.1
  Port $SSHD_PORT
  IdentityFile $TMP/id
  IdentitiesOnly yes
  UserKnownHostsFile $TMP/known_hosts
  StrictHostKeyChecking no
  LogLevel ERROR
CONF
/usr/sbin/sshd -D -e -f "$TMP/sshd_config" 2> "$TMP/sshd.log" &
SSHD_PID=$!
wait_until 10 ssh -F "$TMP/ssh_config" yonda-it true || { sed 's/^/   sshd| /' "$TMP/sshd.log" >&2; die "sshd did not come up"; }

step "start a dev server on the 'host'"
PORT="$(free_port 20000 29000)"
LOCAL=$((PORT + OFFSET))
serve() { (cd Tests/Fixtures/site && exec python3 -m http.server "$PORT" --bind 127.0.0.1 >/dev/null 2>&1) & SRV_PID=$!; }
fetch() { [ "$(curl -fsS --max-time 2 "http://127.0.0.1:$LOCAL/marker.txt" 2>/dev/null)" = "yonda-ok" ]; }
serve
wait_until 10 curl -fsS "http://127.0.0.1:$PORT/marker.txt" || die "fixture server did not start"
! fetch || die "port $LOCAL answers before yonda is running"

step "yonda up mirrors it (host port $PORT -> localhost:$LOCAL)"
export YONDA_HOME="$STATE"
"$BIN" up yonda-it --ssh-arg -F --ssh-arg "$TMP/ssh_config" --remote-yonda "$REMOTE_BIN" --offset "$OFFSET" > "$TMP/up.log" 2>&1 &
UP_PID=$!
wait_until 15 fetch || die "port was not mirrored"
sleep 3  # give a feedback loop time to show up, if there is one
! grep -q "· ssh" "$TMP/up.log" || die "yonda mirrored its own forwards"

step "server stops -> mirror goes away"
kill "$SRV_PID"; wait "$SRV_PID" 2>/dev/null || true
wait_until 10 grep -q -- "- localhost:$LOCAL  closed" "$TMP/up.log" || die "closed port was not reported"
! fetch || die "port $LOCAL still answers after the server stopped"

step "server restarts -> mirror comes back"
serve
wait_until 15 fetch || die "port was not mirrored again"

if [ "$(uname)" = Darwin ]; then
  KEPT="$(free_port 20000 29000)"
  stop_kept() { "$BIN" stop yonda-it "$KEPT" --ssh-arg -F --ssh-arg "$TMP/ssh_config" --remote-yonda "$1" 2>&1; }
  # An older one does not know how. This one stops only what is in the group of its own.
  if ! "$REMOTE_BIN" help | grep -q "yonda host stop"; then
    step "stop: a host with an older yonda is said to have one"
    if OUT="$(stop_kept "$REMOTE_BIN")"; then die "an older host stopped a server: $OUT"; fi
    case "$OUT" in *"has an older Yonda, which cannot stop a server. Update it there."*) ;; *) die "unexpected message: $OUT" ;; esac
  else
    cc -dynamiclib -o "$TMP/guard.dylib" Tests/Fixtures/guard.c
    printf '#!/bin/sh\nexport DYLD_INSERT_LIBRARIES="%s" YONDA_TEST_GUARD="%s" YONDA_TEST_GROUP="$(cat "%s")"\nexec "%s" "$@"\n' \
      "$TMP/guard.dylib" "$TMP/guard" "$TMP/group" "$REMOTE_BIN" > "$TMP/guarded-yonda"
    chmod +x "$TMP/guarded-yonda"
    echo 0 > "$TMP/group"
    "$TMP/guarded-yonda" version > /dev/null
    if grep -q loaded "$TMP/guard" 2>/dev/null; then
      step "stop: a server ends with the shell that starts it again and again, and the mirror goes"
      GUARDED=yes
      # In a session of its own, as a command typed into a terminal is in a group of its own.
      keep_serving() {
        (cd Tests/Fixtures/site && exec python3 -c 'import os, sys; os.setsid(); os.execv("/bin/sh", ["sh", "-c", *sys.argv[1:]])' \
          'while true; do python3 -m http.server "$1" --bind 127.0.0.1 >/dev/null 2>&1; sleep 0.3; done' sh "$KEPT") &
        KEPT_PID=$!
        echo "$KEPT_PID" > "$TMP/group"
      }
      keep_serving
      wait_until 15 grep -q "+ http://localhost:$((KEPT + OFFSET))" "$TMP/up.log" || die "the server to stop was not mirrored"
      OUT="$(stop_kept "$TMP/guarded-yonda")" || die "the server was not stopped: $OUT"
      [ "$OUT" = "Stopped the server on port $KEPT." ] || die "unexpected message: $OUT"
      ! grep refused "$TMP/guard" || die "yonda would have ended what does not belong to the server"
      wait_until 10 grep -q -- "- localhost:$((KEPT + OFFSET))  closed" "$TMP/up.log" || die "the mirror of a stopped server stayed"
      ! kill -0 "$KEPT_PID" 2>/dev/null || die "the shell that started the server is still there"
      wait "$KEPT_PID" 2>/dev/null || true
      KEPT_PID=""
      OUT="$(stop_kept "$TMP/guarded-yonda")" || die "a server that is gone is no failure: $OUT"
      [ "$OUT" = "Nothing is served on port $KEPT." ] || die "unexpected message: $OUT"
      fetch || die "another server went with it"
    else
      step "stop: skipped (this yonda is signed so that it cannot be kept from the processes of others)"
    fi
  fi

  # An older one does not say who is connected.
  if [ "$REMOTE_BIN" = "$BIN" ]; then
    step "hook: only while somebody is connected does an agent on the host hear of it when it stops"
    # On the host, where the command run over SSH keeps its things.
    says() { printf '{"hook_event_name":"Stop","cwd":"%s"}' "$PWD" | SSH_CONNECTION=elsewhere YONDA_HOME="$TMP/home/.yonda" "$BIN" hook; }
    reminds() { case "$(says)" in *'"decision":"block"'*) ;; *) return 1 ;; esac; }
    silent() { [ -z "$(says)" ]; }
    reminds || die "the agent was not reminded while somebody is connected"
    # As with a closed lid: the connection is there, and nobody at the other end of it.
    kill -STOP "$UP_PID"
    sleep 20
    reminds || die "somebody who was heard a moment ago was given up"
    wait_until 15 silent || die "somebody who has not been heard for long still counts as connected"
    kill -CONT "$UP_PID"
    wait_until 10 reminds || die "somebody who is heard again does not count as connected"
  fi

  step "hook: an agent that stops while somebody is connected is reminded to call, once"
  stops() { printf '{"hook_event_name":"Stop","stop_hook_active":%s,"cwd":"%s"}' "$1" "$PWD" | SSH_CONNECTION=elsewhere YONDA_HOME="$TMP/hook" "$BIN" hook; }
  OUT="$(stops false)"; [ -z "$OUT" ] || die "the agent was reminded with nobody connected: $OUT"
  SSH_CONNECTION=elsewhere YONDA_HOME="$TMP/hook" "$BIN" host watch < /dev/null > "$TMP/connected.log" &
  WATCH_PID=$!
  wait_until 5 test -s "$TMP/connected.log" || die "the command a client runs did not start"
  OUT="$(stops false)"
  case "$OUT" in *'"decision":"block"'*"http://localhost:$PORT"*) ;; *) die "the agent was not reminded: $OUT" ;; esac
  OUT="$(stops true)"; [ -z "$OUT" ] || die "the agent was reminded again: $OUT"
  OUT="$(cd "$TMP" && stops false)"
  case "$OUT" in *'"decision":"block"'*) ;; *) die "the agent was not reminded without a page: $OUT" ;; esac
  # Whoever started such a run reads its last words.
  OUT="$(printf '{"hook_event_name":"Stop","session_id":"r","cwd":"%s"}' "$PWD" | env -u CLAUDE_CODE_SESSION_ID -u CODEX_THREAD_ID CLAUDE_CODE_SESSION_ATTENDED=0 SSH_CONNECTION=elsewhere YONDA_HOME="$TMP/hook" "$BIN" hook)"
  [ -z "$OUT" ] || die "a run with nobody at it was reminded: $OUT"
  YONDA_HOME="$TMP/hook" "$BIN" call "$PORT" "Does it work?" --no-wait --no-open > /dev/null || die "could not call"
  OUT="$(stops false)"; [ -z "$OUT" ] || die "the agent was reminded while a call waits: $OUT"
  kill "$WATCH_PID"; wait "$WATCH_PID" 2> /dev/null || true
  WATCH_PID=""

  step "hook: waits for the answer to the agent's own call and hands it over, unless it is ended"
  held() { YONDA_HOME="$TMP/held" CODEX_THREAD_ID=it "$BIN" "$@"; }
  stops_with_a_call() { printf '{"hook_event_name":"Stop","session_id":"it","stop_hook_active":true,"cwd":"%s"}' "$PWD" | held hook; }
  # A notice of an earlier stop is not to stand while the hook waits for the call.
  printf '{"hook_event_name":"PermissionRequest","session_id":"it","tool_name":"Bash"}' | env -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_SESSION_ATTENDED CODEX_THREAD_ID=it YONDA_HOME="$TMP/held" "$BIN" hook
  [ -n "$(ls "$TMP/held/notices")" ] || die "the permission was not noted"
  held call "$PORT" "Quick enough?" --task "Make it quick" --no-wait --no-open > /dev/null || die "could not call"
  stops_with_a_call > "$TMP/held.out" &
  HOOK_PID=$!
  wait_until 5 test -e "$TMP/held/calls/1/waited" || die "the hook did not wait"
  no_notice() { [ -z "$(ls "$TMP/held/notices")" ]; }
  wait_until 5 no_notice || die "an earlier notice stands while the call waits"
  echo '{"at":1,"verdict":"said","words":"再快一点"}' | held host answer 1 > /dev/null || die "could not answer"
  wait "$HOOK_PID"
  case "$(cat "$TMP/held.out")" in *'"decision":"block"'*"再快一点"*) ;; *) die "the answer was not brought: $(cat "$TMP/held.out")" ;; esac
  held call "$PORT" "And now?" --no-wait --no-open > /dev/null || die "could not call"
  stops_with_a_call > "$TMP/held.out" &
  HOOK_PID=$!
  wait_until 5 test -e "$TMP/held/calls/2/waited" || die "the hook did not wait"
  kill "$HOOK_PID"; wait "$HOOK_PID" 2> /dev/null || true
  OUT="$(stops_with_a_call)"; [ -z "$OUT" ] || die "the agent was not let go: $OUT"

  step "calls: two conversations can both get answers about the same page"
  for who in first second; do
    YONDA_HOME="$TMP/pair" CODEX_THREAD_ID="$who" "$BIN" call "$PORT" "Keep it?" --no-wait --no-open > /dev/null
  done
  for number in 2 1; do
    echo '{"at":1,"verdict":"good"}' | YONDA_HOME="$TMP/pair" "$BIN" host answer "$number" > /dev/null || die "lost call $number"
  done
fi

if [ "$(uname)" = Darwin ]; then
  step "notices: that an agent stopped or waits is told over the connection, and taken back"
  # As a person's own agent has it: this test may be run by an agent.
  tells() { printf '{"session_id":"n","cwd":"%s",%s}' "$PWD" "$1" | env -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_SESSION_ATTENDED -u CODEX_THREAD_ID -u SSH_CONNECTION YONDA_HOME="$TMP/notices" "$BIN" hook; }
  watch_line() { tail -n 1 "$TMP/watch.log" | grep -q -- "$1"; }
  YONDA_HOME="$TMP/notices" "$BIN" host watch --interval 0.2 > "$TMP/watch.log" &
  WATCH_PID=$!
  wait_until 5 watch_line '"notices":\[\]' || die "that there is no notice was not told"
  OUT="$(tells '"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which one?","options":[{"label":"Keep"}]}]}')"
  [ -z "$OUT" ] || die "the hook answered a question: $OUT"
  wait_until 5 watch_line '"about":"asks","words":"Which one?","options":\["Keep"\]' || die "the question was not told: $(cat "$TMP/watch.log")"
  OUT="$(tells '"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"description":"Remove the build"}')"
  [ -z "$OUT" ] || die "the hook answered for the person: $OUT"
  wait_until 5 watch_line '"about":"permission","words":"Bash: Remove the build"' || die "the permission was not told"
  tells '"hook_event_name":"PostToolUse","tool_name":"Bash"'
  wait_until 5 watch_line '"notices":\[\]' || die "the notice outlived the permission"
  # One that the agent has at work waits, and the agent stops to wait for it.
  tells '"hook_event_name":"PermissionRequest","tool_name":"Bash","agent_id":"h","tool_input":{"description":"Remove it"}'
  tells '"hook_event_name":"Stop","background_tasks":[{"id":"h","type":"subagent"}]'
  [ -n "$(ls "$TMP/notices/notices")" ] || die "the notice went, and the permission still waits"
  tells '"hook_event_name":"UserPromptSubmit"'
  wait_until 5 watch_line '"notices":\[\]' || die "the notice was not taken back"
  kill "$WATCH_PID"; wait "$WATCH_PID" 2> /dev/null || true
  WATCH_PID=""
fi

step "doctor: says how things stand on the host, and what is in the way when it cannot be asked"
# Whether an app is open, on the machine this runs on, is none of the test's business.
ask_doctor() {  # <expected exit statuses> <words the answer holds> <arguments...>
  local statuses="$1" words="$2" status=0; shift 2
  OUT="$("$BIN" doctor yonda-it --json --ssh-arg -F --ssh-arg "$TMP/ssh_config" "$@" 2>&1)" || status=$?
  case " $statuses " in *" $status "*) ;; *) die "doctor ended with $status: $OUT" ;; esac
  case "$OUT" in '{"doctor":1,'*"$words"*) ;; *) die "unexpected report: $OUT" ;; esac
  case "$OUT" in *yonda-it*|*127.0.0.1*) die "the report names the host: $OUT" ;; esac
}
if "$REMOTE_BIN" help | grep -q "yonda doctor"; then
  BEFORE="$(find "$TMP/home")"
  ask_doctor "0 1 3" '"fact":"reached"' --remote-yonda "$REMOTE_BIN"
  case "$OUT" in *'"there":{"doctor":'*'"check":"calls","state":"ok"'*) ;; *) die "the host's own report is missing: $OUT" ;; esac
  [ "$(find "$TMP/home")" = "$BEFORE" ] || die "doctor made something on the host"
else
  ask_doctor 3 '"fact":"older"' --remote-yonda "$REMOTE_BIN"
fi
printf '#!/bin/sh\necho "yonda: unknown command: doctor" >&2\nexit 2\n' > "$TMP/old-yonda"
chmod +x "$TMP/old-yonda"
ask_doctor 3 '"fact":"older"' --remote-yonda "$TMP/old-yonda"
ask_doctor 1 '"fact":"no_yonda"' --remote-yonda "$TMP/no-yonda"
ask_doctor 1 '"fact":"refused"' --ssh-arg -p --ssh-arg "$(free_port 39000 40000)"

if "$REMOTE_BIN" help | grep -q "host attach"; then
  ssh_opts=(--ssh-arg -F --ssh-arg "$TMP/ssh_config" --remote-yonda "$REMOTE_BIN")

  step "window channel: says so when the host is not sharing"
  if OUT="$("$BIN" windows yonda-it "${ssh_opts[@]}" 2>&1)"; then die "listing windows succeeded with nothing sharing"; fi
  case "$OUT" in *"is not sharing its windows"*) ;; *) die "unexpected message: $OUT" ;; esac

  step "window channel: list, open, receive, type (through the connection yonda up holds)"
  # The command run over SSH sees the throwaway HOME, so that is where the host program listens.
  YONDA_HOME="$TMP/home/.yonda" "$REMOTE_BIN" host serve --demo > "$TMP/host.log" 2>&1 &
  HOST_PID=$!
  wait_until 10 test -S "$TMP/home/.yonda/host.sock" || { sed 's/^/   host| /' "$TMP/host.log" >&2; die "demo host did not start"; }
  OUT="$("$BIN" windows yonda-it "${ssh_opts[@]}")" || die "could not list windows"
  case "$OUT" in *"Demo — agent"*) ;; *) die "window list is missing the demo windows: $OUT" ;; esac
  OUT="$("$BIN" window yonda-it 2 --frames 20 --text '你好 yonda' "${ssh_opts[@]}")" || die "could not open a window"
  case "$OUT" in *"opened window 2: 2400x1600 test"*) ;; *) die "window was not opened as expected: $OUT" ;; esac
  case "$OUT" in *"received 20 frames"*) ;; *) die "frames did not arrive: $OUT" ;; esac
  case "$OUT" in *"typed [你好 yonda]"*) ;; *) die "typed text did not reach the host: $OUT" ;; esac

  step "window channel: two windows at once, without signing in again"
  signed_in() { grep -c "Accepted publickey" "$TMP/sshd.log"; }
  BEFORE="$(signed_in)"
  TWO=()
  for WINDOW in 1 2; do
    "$BIN" window yonda-it "$WINDOW" --frames 60 "${ssh_opts[@]}" > "$TMP/window-$WINDOW.log" 2>&1 &
    TWO+=($!)
  done
  for PID in "${TWO[@]}"; do wait "$PID" || die "one of two windows failed: $(cat "$TMP"/window-?.log)"; done
  for WINDOW in 1 2; do
    grep -q "opened window $WINDOW" "$TMP/window-$WINDOW.log" || die "window $WINDOW was not opened beside the other: $(cat "$TMP/window-$WINDOW.log")"
    grep -q "received 60 frames" "$TMP/window-$WINDOW.log" || die "window $WINDOW was held up by the other: $(cat "$TMP/window-$WINDOW.log")"
  done
  [ "$BEFORE" -gt 0 ] && [ "$(signed_in)" = "$BEFORE" ] || die "a window signed in for itself: $BEFORE, then $(signed_in)"
  if OUT="$("$BIN" window yonda-it 9 "${ssh_opts[@]}" 2>&1)"; then die "opening a missing window succeeded"; fi
  case "$OUT" in *"there is no window 9"*) ;; *) die "unexpected message: $OUT" ;; esac
  [ -z "$(relays_left)" ] || { sleep 1; [ -z "$(relays_left)" ]; } || die "a relay was left running on the host"

  close_there() { "$BIN" close yonda-it "$@" "${ssh_opts[@]}" 2>&1; }
  if ! "$REMOTE_BIN" help | grep -q "yonda close"; then
    step "close: a host with an older yonda is said to have one"
    if OUT="$(close_there 1)"; then die "an older host closed a window: $OUT"; fi
    case "$OUT" in *"it has an older Yonda, or Yonda may not control it yet."*) ;; *) die "unexpected message: $OUT" ;; esac
  else
    step "close: a window of the host is closed, or it is said why not"
    OUT="$(close_there 3)" || die "the window was not closed: $OUT"
    [ "$OUT" = "Closed the window of Yonda demo." ] || die "unexpected message: $OUT"
    case "$("$BIN" windows yonda-it "${ssh_opts[@]}")" in *"Demo — closes"*) die "a closed window is still listed" ;; esac
    OUT="$(close_there 3)" || die "a window that is gone is no failure: $OUT"
    for CASE in "4:asks something before it closes" "5:is still open" "6:on another desktop" "2:Codex is at work in Yonda demo, in this window or another"; do
      if OUT="$(close_there "${CASE%%:*}")"; then die "window ${CASE%%:*} was closed: $OUT"; fi
      case "$OUT" in *"${CASE#*:}"*) ;; *) die "unexpected message: $OUT" ;; esac
    done
    OUT="$(close_there 7 --quit --sure)" || die "the application did not quit: $OUT"
    [ "$OUT" = "Yonda demo has quit." ] || die "unexpected message: $OUT"
  fi

  # An older host offers none, and then there is nothing to check.
  if [ "$REMOTE_BIN" = "$BIN" ]; then
    step "window channel: video takes the direct connection the host offers"
    OUT="$(YONDA_TRACE=1 "$BIN" window yonda-it 2 --frames 60 "${ssh_opts[@]}" 2>&1)" || die "could not open a window: $OUT"
    case "$OUT" in *"direct: connected"*) ;; *) die "the direct connection was not made: $OUT" ;; esac
    [ -z "$(relays_left)" ] || { sleep 1; [ -z "$(relays_left)" ]; } || die "a relay was left running on the host"

    step "record: what that stream did is fetched from the host, and plays back to a strategy"
    OUT="$("$BIN" report yonda-it --output "$TMP/record.jsonl" --every 1 "${ssh_opts[@]}" 2>&1)" || die "could not fetch a record: $OUT"
    case "$OUT" in *"of a 2400x1600 stream at up to 30 frames a second, paced by steps"*) ;; *) die "unexpected summary: $OUT" ;; esac
    head -1 "$TMP/record.jsonl" | grep -q '"yonda_record":1' || die "the file does not begin as a record"
    [ "$(grep -c '"sent":{"timestamp_us"' "$TMP/record.jsonl")" -ge 60 ] || die "the frames sent are not in the record"
    grep -q '"direct":{"connected":true}' "$TMP/record.jsonl" || die "the direct connection is not in the record"
    grep -q '"path":{' "$TMP/record.jsonl" || die "the path is not in the record"
    # On the host itself, the host program is asked without ssh in between.
    OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host report --output "$TMP/record-here.jsonl")" || die "could not fetch a record on the host: $OUT"
    cmp -s "$TMP/record.jsonl" "$TMP/record-here.jsonl" || die "the host handed over another record to itself"
    if OUT="$("$BIN" report yonda-it --back 4 "${ssh_opts[@]}" 2>&1)"; then die "a record was handed over of a stream there has not been"; fi
    case "$OUT" in *"no record of a stream 4 before the latest"*) ;; *) die "unexpected message: $OUT" ;; esac
    # Played back to the kind of pacer that made it, a record gives the decisions in it.
    OUT="$("$BIN" replay "$TMP/record.jsonl" --pacing steps)" || die "could not play the record back"
    case "$OUT" in *"It decided the same throughout."*) ;; *) die "the pacer did not decide as it had: $OUT" ;; esac
    OUT="$("$BIN" replay "$TMP/record.jsonl" --pacing fixed:rate=3000000 --output "$TMP/replayed.jsonl")" || die "could not play the record back"
    case "$OUT" in *"They part ways at their decision number 1"*"this one went to 3000 kbit/s"*) ;; *) die "unexpected replay: $OUT" ;; esac
    grep -q '"pacing":"fixed:rate=3000000"' "$TMP/replayed.jsonl" || die "what was replayed was not saved as a record"
    case "$OUT" in *"What it came to, over"*"picture broken"*"frames shown"*) ;; *) die "the record was not summed up: $OUT" ;; esac

    step "strategies: the host is told to pace by another and to carry with another, and the next stream is"
    OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host pacing)" || die "could not ask what the host paces by: $OUT"
    case "$OUT" in "Streams are paced by steps, a loss is answered with ltr, and direct connections carried with none.") ;; *) die "unexpected answer: $OUT" ;; esac
    # From the others, so that choosing the defaults further on is a change as well.
    YONDA_HOME="$TMP/home/.yonda" "$BIN" host transport cubic > /dev/null || die "could not choose another transport"
    YONDA_HOME="$TMP/home/.yonda" "$BIN" host repair keyframe > /dev/null || die "could not choose another repair"
    if OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host pacing swift 2>&1)"; then die "a strategy there is not was chosen"; fi
    case "$OUT" in *"Nothing changed for that. Streams are paced by steps, "*) ;; *) die "unexpected message: $OUT" ;; esac
    OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host pacing gcc:start=1500000)" || die "could not choose a strategy: $OUT"
    case "$OUT" in "Streams are paced by gcc:start=1500000, a loss is answered with keyframe, and direct connections carried with cubic, from now"*) ;; *) die "unexpected answer: $OUT" ;; esac
    "$BIN" window yonda-it 2 --frames 30 "${ssh_opts[@]}" > /dev/null 2>&1 || die "could not open a window"
    OUT="$("$BIN" report yonda-it --output "$TMP/record-gcc.jsonl" "${ssh_opts[@]}" 2>&1)" || die "could not fetch a record: $OUT"
    case "$OUT" in *"paced by gcc:start=1500000"*) ;; *) die "the stream was not paced as chosen: $OUT" ;; esac
    grep -q '"rate":{"bitrate":1500000' "$TMP/record-gcc.jsonl" || die "the stream did not begin where the chosen strategy begins"
    grep -q '"arrived":{' "$TMP/record-gcc.jsonl" || die "the client's arrivals are not in the record"
    # With probing, datagrams that carry nothing go out, and the client says when each arrived.
    YONDA_HOME="$TMP/home/.yonda" "$BIN" host pacing gcc:probing=1 > /dev/null || die "could not choose probing"
    "$BIN" window yonda-it 2 --frames 60 "${ssh_opts[@]}" > /dev/null 2>&1 || die "could not open a window"
    OUT="$("$BIN" report yonda-it --output "$TMP/record-probed.jsonl" "${ssh_opts[@]}" 2>&1)" || die "could not fetch a record: $OUT"
    case "$OUT" in *"paced by gcc:probing=1"*"probed "*) ;; *) die "the stream was not probed: $OUT" ;; esac
    grep -q '"probe":{"cluster":1,"bitrate":6000000' "$TMP/record-probed.jsonl" || die "the first probe is not in the record"
    grep -q '"probe_sent":{' "$TMP/record-probed.jsonl" || die "no probe was sent"
    grep -q '"probe_arrived":{' "$TMP/record-probed.jsonl" || die "the client said nothing of a probe arriving"
    OUT="$("$BIN" replay "$TMP/record-probed.jsonl" --pacing gcc:probing=1)" || die "could not play the probed record back"
    case "$OUT" in *"It decided the same throughout."*) ;; *) die "the probing pacer did not decide as it had: $OUT" ;; esac
    # The transport is chosen the same way, and a record says what its stream was carried with.
    if OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host transport reno 2>&1)"; then die "a transport there is not was chosen"; fi
    case "$OUT" in *"Nothing changed for that."*"carried with cubic."*) ;; *) die "unexpected message: $OUT" ;; esac
    OUT="$(YONDA_HOME="$TMP/home/.yonda" "$BIN" host transport none)" || die "could not choose a transport: $OUT"
    case "$OUT" in *"direct connections carried with none, from now"*) ;; *) die "unexpected answer: $OUT" ;; esac
    "$BIN" window yonda-it 2 --frames 60 "${ssh_opts[@]}" > /dev/null 2>&1 || die "could not open a window"
    OUT="$("$BIN" report yonda-it --output "$TMP/record-none.jsonl" "${ssh_opts[@]}" 2>&1)" || die "could not fetch a record: $OUT"
    case "$OUT" in *"paced by gcc:probing=1, a loss answered with keyframe, carried with none where it went direct"*) ;; *) die "the record does not say its transport: $OUT" ;; esac
    grep -q '"window":16000000' "$TMP/record-none.jsonl" || die "the connection was not carried with the transport chosen"
    YONDA_HOME="$TMP/home/.yonda" "$BIN" host transport cubic > /dev/null || die "could not choose the first transport again"
    YONDA_HOME="$TMP/home/.yonda" "$BIN" host pacing steps > /dev/null || die "could not choose the first strategy again"
    # And while a stream runs, with its direct connection there, as someone watching has
    # it: each choice begins the stream afresh, and frames go on arriving after each.
    "$BIN" window yonda-it 2 --frames 500 "${ssh_opts[@]}" > "$TMP/running.log" 2>&1 &
    RUNNING=$!
    here() { YONDA_HOME="$TMP/home/.yonda" "$BIN" host "$@"; }
    goes_on() {
      sleep 1.5
      here report --output "$TMP/record-running.jsonl" > "$TMP/running-report.log" 2>&1 || die "no record of the running stream after $1"
      grep -q "paced by $2, a loss answered with $4, carried with $3 " "$TMP/running-report.log" || die "after $1 the stream is not $2 over $3 mended by $4: $(head -1 "$TMP/running-report.log")"
      [ "$(grep -c '"arrived":{' "$TMP/record-running.jsonl")" -ge 5 ] || die "after $1 frames stopped arriving"
    }
    sleep 1.5
    here pacing gcc:probing=1 > /dev/null || die "could not choose probing for a running stream"
    goes_on "choosing probing" "gcc:probing=1" cubic keyframe
    grep -q '"probe_sent":{' "$TMP/record-running.jsonl" || die "a running stream given a probing pacer sent no probe"
    here transport none > /dev/null || die "could not choose a transport for a running stream"
    goes_on "choosing a transport" "gcc:probing=1" none keyframe
    # What a loss is answered with is chosen the same way. Nothing is lost on this path, so
    # all this shows is that the stream goes on under it and its record says so.
    if OUT="$(here repair fec 2>&1)"; then die "a repair there is not was chosen"; fi
    case "$OUT" in *"Nothing changed for that."*"a loss is answered with keyframe"*) ;; *) die "unexpected message: $OUT" ;; esac
    here repair ltr > /dev/null || die "could not choose a repair for a running stream"
    goes_on "choosing a repair" "gcc:probing=1" none ltr
    here repair keyframe > /dev/null || die "could not choose the first repair again"
    goes_on "choosing the first repair" "gcc:probing=1" none keyframe
    here pacing steps > /dev/null || die "could not choose the first strategy again"
    goes_on "choosing the first strategy" steps none keyframe
    here transport cubic > /dev/null || die "could not choose the first transport again"
    goes_on "choosing the first transport" steps cubic keyframe
    for _ in $(seq 1 100); do kill -0 "$RUNNING" 2>/dev/null || break; sleep 0.2; done
    if kill -0 "$RUNNING" 2>/dev/null; then kill "$RUNNING"; die "the stream that was chosen for while it ran never finished"; fi
    wait "$RUNNING" || die "the stream that was chosen for while it ran failed: $(cat "$TMP/running.log")"
    # A client that says it lost frames is sent on its way with what was chosen.
    mended() { "$BIN" window yonda-it "$1" --frames 70 --lose-after 40 "${ssh_opts[@]}" 2>&1 | grep -o '[0-9]* that mend'; }
    [ "$(mended 2)" = "0 that mend" ] || die "a frame that mends was sent with a keyframe chosen: $(mended 2)"
    here repair ltr > /dev/null || die "could not choose a repair"
    [ "$(mended 2)" = "1 that mend" ] || die "a loss was not answered with one frame that mends: $(mended 2)"
    OUT="$(here report --every 600 --output "$TMP/record-mended.jsonl" 2>&1)" || die "no record of the mended stream: $OUT"
    case "$OUT" in *"a loss answered with ltr"*"1 frames that mend"*) ;; *) die "the record does not say the stream was mended: $OUT" ;; esac
    here repair keyframe > /dev/null || die "could not choose the first repair again"
    [ -z "$(relays_left)" ] || { sleep 1; [ -z "$(relays_left)" ]; } || die "a relay was left running on the host"
  fi

  if [ "$(uname)" = Darwin ] && [ "$REMOTE_BIN" = "$BIN" ]; then
    step "hook: watching another window still allows a reminder"
    streaming() {
      python3 - "$TMP/home/.yonda/streaming" <<'PYLOCK'
import fcntl, pathlib, sys
for mark in pathlib.Path(sys.argv[1]).glob("*"):
    with mark.open() as f:
        try:
            fcntl.flock(f, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit(0)
sys.exit(1)
PYLOCK
    }
    no_stream() { ! streaming; }
    reminds || die "the agent was not reminded while nobody has a window open"
    "$BIN" window yonda-it 2 --frames 90 "${ssh_opts[@]}" > /dev/null 2>&1 &
    WATCH_PID=$!
    wait_until 3 streaming || die "no active stream"
    reminds || die "sharing a window suppressed the reminder"
    wait "$WATCH_PID" || die "could not open a window"
    WATCH_PID=""
    wait_until 3 no_stream || die "a window that was closed still counts as open"
    # The connection stays, and nobody is at that end of it. Somebody is connected from elsewhere.
    "$BIN" window yonda-it 2 --frames 300 "${ssh_opts[@]}" > "$TMP/left.log" 2>&1 &
    WATCH_PID=$!
    wait_until 3 streaming || die "no active stream"
    reminds || die "sharing a window suppressed the reminder"
    kill -STOP "$WATCH_PID"
    sleep 20
    streaming || die "a window was given up a moment after its client was heard"
    wait_until 15 no_stream || die "a window left open on a device that fell silent still counts as open"
    kill "$WATCH_PID"; kill -CONT "$WATCH_PID"; wait "$WATCH_PID" 2> /dev/null || true
    WATCH_PID=""
  fi

  APP="build/Yonda.app/Contents/MacOS/Yonda"
  if [ -x "$APP" ]; then
    step "app: one side decodes the video the other shares, and a click comes back in the picture"
    kill "$HOST_PID"; wait "$HOST_PID" 2>/dev/null || true
    YONDA_HOME="$TMP/home/.yonda" "$APP" --serve --test-pattern > "$TMP/host.log" 2>&1 &
    HOST_PID=$!
    wait_until 10 grep -q "serving the test pattern" "$TMP/host.log" || { sed 's/^/   host| /' "$TMP/host.log" >&2; die "the app did not start sharing"; }
    OUT="$("$BIN" windows yonda-it "${ssh_opts[@]}")" || die "could not list the app's windows"
    case "$OUT" in *"Test pattern"*) ;; *) die "window list is missing the test pattern: $OUT" ;; esac
    OUT="$("$APP" --probe --host yonda-it "${ssh_opts[@]}" --window 1 --frames 20 --save "$TMP/before.png" 2>&1)" \
      || die "viewer could not decode the stream: $OUT"
    case "$OUT" in *"picture: 1280x960"*"quarters: pattern pattern pattern pattern"*) ;; *) die "unexpected picture: $OUT" ;; esac
    OUT="$("$APP" --probe --host yonda-it "${ssh_opts[@]}" --window 1 --frames 20 --click 0.75,0.75 --save "$TMP/after.png" 2>&1)" \
      || die "the click did not show up in the picture: $OUT"
    case "$OUT" in *"quarters: pattern pattern pattern lit"*) ;; *) die "unexpected picture after the click: $OUT" ;; esac
    if [ -n "${YONDA_KEEP_PICTURES:-}" ]; then cp "$TMP/before.png" "$TMP/after.png" "$YONDA_KEEP_PICTURES/"; fi

    step "app: a window it shares is closed from the other side, and only one it offers to close"
    OUT="$(close_there 2)" || die "the app did not close the window: $OUT"
    [ "$OUT" = "Closed the window of Closes." ] || die "unexpected message: $OUT"
    if OUT="$(close_there 6)"; then die "a window with an agent was closed: $OUT"; fi
    case "$OUT" in *"Codex is at work in With an agent"*) ;; *) die "unexpected message: $OUT" ;; esac
    if OUT="$(close_there 1)"; then die "a window was closed that is not to be: $OUT"; fi

    if [ -n "${YONDA_TEST_SWIFT_PACKAGE:-}" ]; then
      step "viewer: exercise the native session over SSH without the direct path"
      # One for the app to stop, with a yonda that ends nothing else.
      if [ -n "${GUARDED:-}" ]; then
        keep_serving
        export YONDA_TEST_KEPT_PORT="$KEPT" YONDA_TEST_GUARDED="$TMP/guarded-yonda"
      fi
      # With its own state directory: `yonda up` holds this host's connection in the other.
      YONDA_HOME="$STATE.app" YONDA_TEST_SERVER_PORT="$PORT" YONDA_TEST_HOST_HOME="$TMP/home" YONDA_DIRECT=off YONDA_TEST_SSH_CONFIG="$TMP/ssh_config" YONDA_TEST_TARGET=yonda-it YONDA_TEST_REMOTE="$REMOTE_BIN" \
        swift test --package-path "$YONDA_TEST_SWIFT_PACKAGE" --skip-build --no-parallel --filter SessionLoopbackTests
      if [ -n "${GUARDED:-}" ]; then
        ! grep refused "$TMP/guard" || die "the app would have ended what does not belong to the server"
        ! kill -0 "$KEPT_PID" 2>/dev/null || die "the shell that started the server is still there"
        wait "$KEPT_PID" 2>/dev/null || true
        KEPT_PID=""
      fi
    fi

    step "app: nothing is sent while nobody sees the picture, and it is there at once afterwards"
    OUT="$("$APP" --probe --host yonda-it "${ssh_opts[@]}" --window 1 --frames 40 --rest 3 2>&1)" || die "the picture did not come back: $OUT"
    printf '%s\n' "$OUT" | grep '^rest: '
    case "$OUT" in *"rest: 0 frames in"*"rest: first picture"*) ;; *) die "frames came while the client rested: $OUT" ;; esac

    step "app: what sounds there arrives as it was, beside the picture, directly and inside SSH"
    for way in true false; do
      OUT="$(if [ "$way" = false ]; then export YONDA_DIRECT=off; fi
        "$APP" --probe --host yonda-it "${ssh_opts[@]}" --window 1 --frames 40 --sound 2>&1)" || die "sound did not arrive: $OUT"
      printf '%s\n' "$OUT" | grep '^sound: '
      case "$OUT" in *"sound: 1000 Hz"*"quarters: pattern pattern pattern pattern"*) ;; *) die "it is not the tone, or not the picture: $OUT" ;; esac
      YONDA_HOME="$TMP/home/.yonda" "$BIN" host report --every 600 --output "$TMP/record-sound.jsonl" > /dev/null 2>&1 || die "no record of the stream with sound"
      grep -q '"sound":{"packets":' "$TMP/record-sound.jsonl" || die "the sound is not in the record"
      grep -q "\"direct\":{\"connected\":$way}" "$TMP/record-sound.jsonl" || die "the stream did not go the way it should: direct $way"
      if [ "$way" = false ] && grep -q '"direct":{"connected":true}' "$TMP/record-sound.jsonl"; then die "it went directly"; fi
    done

    step "app: a client that says it lost frames is mended by the encoder, without a keyframe"
    here() { YONDA_HOME="$TMP/home/.yonda" "$BIN" host "$@"; }
    lost() { "$BIN" window yonda-it 1 --frames 90 --lose-after 60 "${ssh_opts[@]}" 2>&1 | grep -o '([0-9]* keyframes, [0-9]* that mend'; }
    here repair keyframe > /dev/null || die "could not choose keyframes"
    WITH_KEYFRAMES="$(lost)"
    case "$WITH_KEYFRAMES" in *" 0 that mend") ;; *) die "a frame that mends was sent with a keyframe chosen: $WITH_KEYFRAMES" ;; esac
    here repair ltr > /dev/null || die "could not choose a repair on the app"
    MENDED="$(lost)"
    case "$MENDED" in *" 1 that mend") ;; *) die "the app's encoder did not mend: $MENDED (with keyframes: $WITH_KEYFRAMES)" ;; esac
    here repair keyframe > /dev/null || die "could not choose the first repair again"

    step "app: when sharing stops, the socket goes and clients are told nothing is running"
    kill "$HOST_PID"; wait "$HOST_PID" 2>/dev/null || true
    HOST_PID=""
    [ ! -e "$TMP/home/.yonda/host.sock" ] || die "the socket was left behind"
    if OUT="$("$BIN" windows yonda-it "${ssh_opts[@]}" 2>&1)"; then die "listing windows worked with sharing stopped"; fi
    case "$OUT" in *"is not sharing its windows"*) ;; *) die "unexpected message: $OUT" ;; esac
  else
    step "app: skipped (build it with Scripts/build-apple.sh)"
  fi
else
  step "window channel: skipped (the host's yonda predates it)"
fi

step "connection dies -> yonda reconnects and restores the mirror"
if [ "$(uname)" = Darwin ] && [ "$REMOTE_BIN" = "$BIN" ]; then
  reminds || die "the agent was not reminded before the connection died"
  # It must not come back at once.
  kill -STOP "$UP_PID"
  pkill -KILL -f -- "-M -S $STATE" || die "could not find the ssh master"
  wait_until 5 silent || die "somebody whose connection died still counts as connected"
  kill -CONT "$UP_PID"
else
  pkill -KILL -f -- "-M -S $STATE" || die "could not find the ssh master"
fi
wait_until 10 grep -q "connection to yonda-it lost" "$TMP/up.log" || die "lost connection was not noticed"
wait_until 20 fetch || die "mirror was not restored after reconnecting"
if [ "$(uname)" = Darwin ] && [ "$REMOTE_BIN" = "$BIN" ]; then
  reminds || die "somebody who connected again does not count as connected"
fi

step "yonda drop copies a file and prints its path on the host"
DROPPED="$("$BIN" drop yonda-it --no-copy --ssh-arg -F --ssh-arg "$TMP/ssh_config" "Tests/Fixtures/site/marker.txt")"
case "$DROPPED" in "$TMP/home/.yonda/drops/"*-marker.txt) ;; *) die "unexpected drop path: $DROPPED" ;; esac
cmp -s "$DROPPED" Tests/Fixtures/site/marker.txt || die "dropped file differs"

step "Ctrl-C -> everything is torn down"
kill -INT "$UP_PID"
wait "$UP_PID" 2>/dev/null || true
UP_PID=""
! fetch || die "port $LOCAL still answers after yonda exited"
! pgrep -f -- "-S $STATE" >/dev/null || die "an ssh process was left behind"
[ -z "$(ls "$STATE")" ] || die "control socket was left behind"

printf '\n--- yonda up output\n'; sed 's/^/   /' "$TMP/up.log"
printf '\nPASS\n'
