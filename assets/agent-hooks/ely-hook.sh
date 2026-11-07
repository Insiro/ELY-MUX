#!/bin/sh
# ELYTerminal Insiro's SessionStart hook: one spool line naming the tab's session; always exits 0.
[ -n "${ELY_PANE-}" ] && [ -n "${ELY_AGENT_SPOOL-}" ] || exit 0
case ${1-} in claude | codex) ;; *) exit 0 ;; esac
case $ELY_PANE in '' | *[!0-9a-f-]*) exit 0 ;; esac
umask 077
# JSON strings hold no raw newline; a payload cut at 64 KiB no longer parses.
payload=$(head -c 65536 | tr -d '\r\n') || exit 0
cat >/dev/null 2>&1
[ -n "$payload" ] || exit 0
printf '{"payload":%s,"pane":"%s","agent":"%s"}\n' "$payload" "$ELY_PANE" "$1" >>"$ELY_AGENT_SPOOL" 2>/dev/null
exit 0
