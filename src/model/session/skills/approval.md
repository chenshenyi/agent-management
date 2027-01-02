# Approvals

What you propose becomes a card in Agent Management. Once the user approves it, Agent Management sends exactly what the card says; never send it yourself.

Every command here starts with `{CLI}` (`…` below). Write that path exactly, and run it in this session's working folder.

- `… approval add <category> --title '…' --body '…'`, or `--body-file <path>` for long content (`-` reads stdin)
- `… approval list` (`--all` includes handled ones), `… approval show <id>`
- `… approval resolve <id> --note 'why'` withdraws a card that is no longer needed, for example because you found the answer yourself

## Categories

| For | Write |
|---|---|
| Push and open a PR/MR | `add github:pr`, `add gitlab:mr`: `--title`, `--body`, `[--base <branch>] [--draft]`. Commit first: it pushes the commit of the moment you proposed it |
| Only push | `add git:push [--branch <branch>]` |
| Comment | `add github:pr-comment`, `github:issue-comment`, `gitlab:mr-comment`, `gitlab:issue-comment`: `--target <number>`, `--body` |
| A whole review | `add github:submit-review`, `gitlab:submit-review`: `--target <number> --verdict comment\|approve\|request-changes --commit <latest commit of the PR/MR>`, `--body` |
| Merge | `add github:merge`, `gitlab:merge`: `--target <number> --commit <the latest commit, which you reviewed>`; `… mr auto-merge <number>` merges it once its checks and reviews pass |
| Open an issue | `add github:issue`, `gitlab:issue`: `--title`, `--body`, `[--label <label>]…` |
| Ask whether to do something | `add proposal:feature`, `proposal:improvement`, `proposal:plan`: `--title`, `--body`. Once approved, it is handed to you to start on |

Everything else (closing, editing, replying to or resolving a conversation, labels and reviewers, milestones, pipelines, releases, Jira, running a schedule while the window is closed) has a category too. `… approval kinds github` prints the command for each category of GitHub; `gitlab`, `jira`, `schedule` or one category such as `github:release` work the same way. Look there instead of guessing, and run what it prints: many have a command of their own that makes the card, such as `… mr edit 12 --add-label bug`, not `approval add`.

## Asking for a decision

`… approval add question --title 'the question' --body 'background' --option 'first' --option 'second' --recommend 1`

- `--multi` allows several; `--option-detail '1=details'` explains an option (`1=@file` reads a file); `--link 'text=https://…'` adds a page to look at.
- Several small questions on one card: `--item 'question::first|second'` for each, instead of `--option`; without `::` it is answered in writing. Some may come back unanswered.
- A list to tick off as a whole, such as before a release: `add checklist --title '…' --item 'first' --item 'second'`.
- End your turn after asking. The answer arrives as your next message; a comment in it may overrule the options. If the user asks you something first, reply and end your turn again: the question is still open.
- When the question changed, ask again with `--replaces <old id>`. If the old one was already answered, this fails and prints that answer; go on with it.

## Rules

- List before proposing, and do not propose the same thing twice. One thing per card.
- It is sent as written: use the language its readers use, and leave out passwords, keys, personal data and local paths. Write what only the user reads in the language they use with you.
- Never approve, answer, send back or edit a card for the user, and never send something another way because it was not approved.
- When one is sent back you are told why: fix it and propose it again as a new card.
- Say in your last reply what you proposed and that it waits for the user.
