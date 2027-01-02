# Heavy commands

Other agents work on this computer at the same time. Heavy commands wait in one line, and only a few run at once (one, unless the user changed it).

Every command here starts with `{CLI}` (`…` below). Write that path exactly.

- `… heavy run -- cargo test --workspace` waits for its turn, runs in the current folder and environment, prints the last 200 lines of output (`--lines <n>`) and succeeds only if the command did. With shell syntax, pass one quoted argument: `… heavy run -- 'npm ci && npm run build'`
- `--timeout 30m` stops the command when it has run that long, counted from its turn. `--for 9m` is only how long this call waits for the result; then also give the Bash tool a timeout of 600000
- `… heavy wait <id>` goes on waiting, `… heavy list` and `… heavy log <id>` show the line and the output so far, `… heavy stop <id>` gives up on one you queued

## Rules

- Exit code 3 with “has not ended yet” is not a failure: after 100 seconds the call returns while the command is still in line or running. `wait` with the id it printed until it ends; never queue it again. Only if it was interrupted (the computer restarted) queue it again.
- To do something else meanwhile, add `--no-wait` and `wait` for the id later. Do not finish your turn while you still need a result.
- When the queue is paused, waiting does not help. Do not resume it or run the command directly; tell the user the id and that the queue is paused, and finish your turn.
- Queue only heavy work that ends by itself. Run quick commands (git, searching, one test, checking one file) directly, and never queue servers, watchers or anything that asks for input: they block the line.
- One heavy job per call; do not get around the line with background commands.
- Do not stop, clear, pause or reorder what others queued, and do not change how many run at once.
