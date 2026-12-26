#!/usr/bin/env bash
# loc.sh: commits and added/removed lines that reached origin/main since
# TOKEN_USAGE_SINCE (default today at 00:00) in every repo under TOKEN_USAGE_ROOT
# (default: the current directory's subdirectories). Locks, JSON, fixtures and
# paths matching "retained" are excluded; added lines in test files counted separately.
# Settings: TOKEN_USAGE_ROOT, TOKEN_USAGE_SINCE, each or its _COMMAND output;
# read from the environment or the settings file (TOKEN_USAGE_SETTINGS, default
# ~/.config/caiu/token-usage.sh).
set -u  # no -e: grep -c answers 1 for a repository without new commits
conf=${TOKEN_USAGE_SETTINGS:-${XDG_CONFIG_HOME:-$HOME/.config}/caiu/token-usage.sh}
# shellcheck source=/dev/null
if [ -f "$conf" ]; then . "$conf"; fi
value() {
  local direct=$1 command=$1_COMMAND
  if [ -n "${!direct:-}" ]; then printf '%s' "${!direct}"
  elif [ -n "${!command:-}" ]; then bash -c "${!command}"
  else return 1; fi
}
ROOT=$(value TOKEN_USAGE_ROOT) || ROOT=.
SINCE=$(value TOKEN_USAGE_SINCE) || SINCE=$(date +%F)T00:00
cd "$ROOT" || exit 1
tc=0; ta=0; td=0; tta=0
for r in */; do
  r=${r%/}
  git -C "$r" rev-parse -q --verify refs/remotes/origin/main >/dev/null 2>&1 || continue
  out=$(git -C "$r" log refs/remotes/origin/main --since="$SINCE" --no-merges --numstat --format='tformat:@C')
  c=$(grep -c '^@C$' <<<"$out")
  [ "$c" -gt 0 ] || continue
  read a d ta_ <<<"$(awk -F'\t' 'NF==3 && $1!="-" { if ($3 ~ /Cargo\.lock|package-lock|\.json$|fixture|retained/) next; a+=$1; d+=$2; if ($3 ~ /(^|\/)tests?\/|_test\.rs$|tests\.rs$/) t+=$1 } END{print a+0, d+0, t+0}' <<<"$out")"
  printf '%-6s commits %3d  +%6d -%6d  (of the + in test files: %d)\n' "$r" "$c" "$a" "$d" "$ta_"
  tc=$((tc+c)); ta=$((ta+a)); td=$((td+d)); tta=$((tta+ta_))
done
echo "TOTAL commits $tc  +$ta -$td  (+ in test files: $tta)"
