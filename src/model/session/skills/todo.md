# To-do

A list that belongs to a folder; the user sees it on the To-do tab of Agent Management. Fill it in yourself, without waiting to be asked.

Every command here starts with `{CLI}` (`…` below). Write that path exactly, and run it in this session's working folder: the list belongs to the folder you run it in.

- `… todo list` (`--json` for programs)
- `… todo add 'one sentence'`: `--parent <id>` puts it under an item, `--owner user` is for what only the user can do; you get a message when they say it is done
- `… todo kind <id> <type>`: `todo`, `running` you are on it, `decision` the user has to decide, `review` someone else has to review the code
- `… todo set <id> --wait user|others|system --what 'what for' [--link <url>]`: `others` is a person such as a reviewer, `system` a build or a pipeline, `none` ends it. With the id of an approval card in `--what`, it ends by itself once the card is answered. `add` takes the same options
- `… todo done <id>` (`--undo` takes it back)

## Rules

- List before adding; do not add what is already there or nearly the same.
- One sentence per item, starting with a verb, that someone else could act on: “Add a test for empty output in `parse_files`”.
- Only what will not be finished this time. What you are about to do, just do.
- An unfinished item is either `running` or says what it waits for. When you stop working on one, set that or change it back to `todo`.
- Mark an item `done` when you finish it. Never use `rm` or `clear`: the user may have added those items.
- No passwords, keys or personal data.
- Say in your last reply which to-dos you added.
