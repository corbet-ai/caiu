# token-usage: what a day of agent sessions cost

`persess.sh` reads one agent session transcript (`*.jsonl`) and prints one
line per model that answered that day: calls, model, cache-read, cache-write and output tokens for the chosen
day, the session's cwd and the first 8 characters of the transcript name.
`loc.sh` counts commits and added/removed lines that reached `origin/main`
since a chosen time in every repo under a chosen root (locks, JSON, fixtures
and paths matching `retained` excluded; added lines in test files counted
separately). Together they give the day's token cost next to what landed.

    ./persess.sh <transcript.jsonl>        # or over a day's transcripts:
    find DIR -name '*.jsonl' -print0 | xargs -0 -P 8 -n 1 ./persess.sh > persess.tsv
    ./loc.sh                               # per-repo lines plus a TOTAL line

Settings (environment or the settings file `TOKEN_USAGE_SETTINGS`, default
`~/.config/caiu/token-usage.sh`; a `<name>_COMMAND` setting prints the value
of `<name>`): `TOKEN_USAGE_DAY` (day `YYYY-MM-DD` for `persess.sh`, default
today), `TOKEN_USAGE_ROOT` (folder holding the repos for `loc.sh`, default
`.`), `TOKEN_USAGE_SINCE` (from when `loc.sh` counts, default today at
00:00). `loc.sh` fetches nothing: it counts what the last fetch of each repo brought.
Needs `jq` for `persess.sh` and `git` for `loc.sh`.
