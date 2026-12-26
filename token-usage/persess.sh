#!/usr/bin/env bash
# persess.sh <transcript.jsonl>: one line per session transcript: calls, model,
# cache-read, cache-write and output tokens for TOKEN_USAGE_DAY (default today),
# the session's cwd and the first 8 characters of the transcript file name.
set -eu
[ $# -eq 1 ] || { echo "usage: ${0##*/} <transcript.jsonl>" >&2; exit 2; }
[ -r "$1" ] && [ -f "$1" ] || { echo "${0##*/}: cannot read the transcript $1" >&2; exit 2; }
conf=${TOKEN_USAGE_SETTINGS:-${XDG_CONFIG_HOME:-$HOME/.config}/caiu/token-usage.sh}
# shellcheck source=/dev/null
if [ -f "$conf" ]; then . "$conf"; fi
# value VAR: the value of VAR, else the output of the command in VAR_COMMAND.
value() {
  local direct=$1 command=$1_COMMAND
  if [ -n "${!direct:-}" ]; then printf '%s' "${!direct}"
  elif [ -n "${!command:-}" ]; then bash -c "${!command}"
  else return 1; fi
}
DAY=$(value TOKEN_USAGE_DAY) || DAY=$(date +%F)
f=$1
line=$(jq -rc --arg day "$DAY" 'select(.type=="assistant" and (.timestamp // "" | startswith($day)) and .message.usage != null) | [(.message.id // .uuid), (.message.model // "?"), (.message.usage.cache_read_input_tokens // 0), (.message.usage.cache_creation_input_tokens // 0), (.message.usage.output_tokens // 0)] | @tsv' "$f" 2>/dev/null | sort -u -t$'\t' -k1,1 | awk -F'\t' '{n++; m=$2; cr+=$3; cw+=$4; o+=$5} END{if (n) printf "%d\t%s\t%.0f\t%.0f\t%.0f", n, m, cr, cw, o}')
[ -n "$line" ] || exit 0
cwd=$(jq -r 'select(.cwd != null) | .cwd' "$f" 2>/dev/null | tail -1)
printf '%s\t%s\t%s\n' "$line" "${cwd/#$HOME/~}" "$(basename "$f" .jsonl | cut -c1-8)"
