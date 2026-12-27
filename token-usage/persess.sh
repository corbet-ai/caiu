#!/usr/bin/env bash
# persess.sh <transcript.jsonl>: one line per session transcript and model: calls, model,
# cache-read, cache-write and output tokens for TOKEN_USAGE_DAY (default today),
# the session's cwd and the first 8 characters of the transcript file name.
set -euo pipefail
[ $# -eq 1 ] || { echo "usage: ${0##*/} <transcript.jsonl>" >&2; exit 2; }
[ -r "$1" ] && [ -f "$1" ] || { echo "${0##*/}: cannot read the transcript $1" >&2; exit 2; }
conf=${TOKEN_USAGE_SETTINGS:-${XDG_CONFIG_HOME:-$HOME/.config}/caiu/token-usage.sh}
# shellcheck source=/dev/null
if [ -f "$conf" ]; then . "$conf"; fi
# value VAR DEFAULT: the value of VAR, else the output of the command in VAR_COMMAND, else DEFAULT.
value() {
  local direct=$1 command=$1_COMMAND
  if [ -n "${!direct:-}" ]; then printf '%s' "${!direct}"
  elif [ -n "${!command:-}" ]; then
    bash -c "${!command}" || { echo "${0##*/}: $command failed" >&2; return 1; }
  else printf '%s' "$2"; fi
}
DAY=$(value TOKEN_USAGE_DAY "$(date +%F)") || exit 1
f=$1
line=$(jq -rc --arg day "$DAY" 'select(.type=="assistant" and (.timestamp // "" | startswith($day)) and .message.usage != null) | [(.message.id // .uuid), (.message.model // "?"), (.message.usage.cache_read_input_tokens // 0), (.message.usage.cache_creation_input_tokens // 0), (.message.usage.output_tokens // 0)] | @tsv' "$f" | awk -F'\t' '
  # A streamed message is written several times; its last line carries the final usage.
  { last[$1]=$0 }
  END{ for (id in last) { split(last[id], v, "\t"); m=v[2]; n[m]++; cr[m]+=v[3]; cw[m]+=v[4]; o[m]+=v[5] }
    for (m in n) printf "%d\t%s\t%.0f\t%.0f\t%.0f\n", n[m], m, cr[m], cw[m], o[m] }' | sort -t$'\t' -k2,2)
[ -n "$line" ] || exit 0
cwd=$(jq -r 'select(.cwd != null) | .cwd' "$f" | tail -1)
name=$(basename "$f" .jsonl | cut -c1-8)
while IFS= read -r totals; do
  printf '%s\t%s\t%s\n' "$totals" "${cwd/#$HOME/~}" "$name"
done <<<"$line"
