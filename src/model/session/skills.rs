//! 給 claude 的技能裡，跟核可、驗收、模擬器有關的幾份。

use am_core::locale::{Msg, msg};

pub(super) const APPROVAL_SKILL: Msg = msg(r"---
name: approval
description: Hand anything that goes out or is hard to take back to the user for approval first: pushing branches, opening PRs/MRs, leaving review or ordinary comments, approving, merging, closing, opening issues, publishing releases, creating, commenting on or moving Jira issues, and proposing features or plans. Also use it to ask the user a question with options when you need a decision. Unless the user clearly told you to do it directly, use this instead of running git push, gh, glab or acli yourself.
---

# Approvals

What you propose becomes a card on the Approvals tab in Agent Management. Once the user approves it, Agent Management sends it exactly as written on the card. You do not have to, and must not, send it yourself.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder and do not `cd` elsewhere first.

## Commands

- Propose: `{CLI} approval add <category> --title 'title' --body 'content'` (the content can have several lines; you can also write it to a file and use `--body-file <path>`)
- See what was proposed: `{CLI} approval list` (add `--all` to include handled ones), `{CLI} approval show <id>`
- Labels for your own grouping: add `--tag <word>` when proposing (repeatable, up to 5); list them with `{CLI} approval list --tag <word>`
- No longer needed, for example because you found the answer yourself: `{CLI} approval resolve <id> --note 'why'`. The card leaves the user's list and stays on record
- All categories: `{CLI} approval kinds`

## What each category needs

- `github:pr`, `gitlab:mr`: `--title`, the description as content, `[--base <branch>] [--branch <branch>] [--draft]`. Commit first; approving pushes the commit from the moment you proposed it and then opens the PR/MR
- `git:push`: `[--branch <branch>]`, only pushes
- `github:pr-comment`, `github:review`, `github:approve`, `github:request-changes`, `github:pr-close`, `github:issue-comment`, `github:issue-close`: `--target <number>` and content. To leave a `github:review` on a line, add `--file <path> --line <line> --commit <latest commit of the PR>`
- `github:submit-review`, `gitlab:submit-review`: a whole review in one go: `--target <number> --verdict comment|approve|request-changes --commit <latest commit of the PR/MR>` and the summary as content
- `github:merge`, `gitlab:merge`: `--target <number> --commit <latest commit you reviewed> [--squash]` (on GitHub, find it with `gh pr view <number> --json headRefOid`)
- To have the website merge an MR by itself once its checks and reviews have passed, run `{CLI} mr auto-merge <number>`; it makes the card, and `--undo` proposes cancelling it
- `gitlab:mr-comment`, `gitlab:approve`, `gitlab:mr-close`, `gitlab:issue-comment`, `gitlab:issue-close`: `--target <number>`; comments need content
- To change a comment the user already posted, do not use a category: run `{CLI} review open <number>`, then `{CLI} review edit-comment <number> <comment id> --body-file -`; ids are in `{CLI} review show <number> --json`
- On an issue, change it with `{CLI} issue edit-comment <number> <comment id> --body-file -`; ids are in `{CLI} issue view <number> --json`
- To have a scheduled quick command also run while the window is closed, do not use a category: run `{CLI} quick launch <quick command id>`; it makes the card
- `github:issue`, `gitlab:issue`: title and content; `github:release`, `gitlab:release`: `--target <tag> --title --body`
- To change a release that already exists, do not use a category: `{CLI} release edit <tag> --title --body-file -`, `{CLI} release publish <tag>` (a draft), `{CLI} release upload <tag> <file>…` or `{CLI} release delete <tag>`; each makes the card
- `jira:issue`: `--project <key> --type <type> --title --body`; `jira:comment`: `--target <issue key> --body`; `jira:transition`: `--target <issue key> --status <status>`
- `proposal:feature|improvement|plan`: ask whether something should be done. Once approved, it is handed to you to start on

## Asking for a decision

- `{CLI} approval add question --title 'question' --body 'background' --option 'first' --option 'second' --recommend 1`; add `--multi` when several can be chosen, and `--link 'text=https://…'` for pages the user should look at. `--option-detail '1=details'` puts an explanation under that option (`1=@file` reads a file)
- Several small questions on one card: repeat `--item 'question::first|second'` instead of `--option`; without `::` it is answered in writing. Some may come back unanswered
- A list the user ticks off as a whole, such as before a release: `{CLI} approval add checklist --title 'title' --item 'first' --item 'second'`
- End your turn after asking. The answer arrives as your next message, with what was chosen and any comment; a comment may overrule the options.
- The user may ask you something first. Reply to it and end your turn again; the question is still open.
- When the question changed, ask again with `--replaces <old id>`. If the old one was already answered, the command fails and prints that answer; go on with it.

## Rules

- Run `list` before proposing, and do not propose the same thing twice. One thing per card.
- The content is sent in full as written. Use a language the reader understands, and leave out passwords, keys, personal data and local paths.
- Do not approve, send back or edit cards for the user, and do not send something another way because it was not approved.
- When something is sent back you are told why; fix it and propose it again as a new card.
- Say in your last reply what you proposed and that it is waiting for the user's approval.
");

pub(super) const ACCEPTANCE_SKILL: Msg = msg(r"---
name: acceptance
description: Ask the user to test something and tell you whether it passes, with screenshots on the card when you have them. Use it after finishing a change the user should try, or before calling something accepted.
---

# Acceptance

An acceptance request becomes a card on the Approvals tab in Agent Management. The user marks it passed or sends it back. Nothing is sent anywhere.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder and do not `cd` elsewhere first.

## Commands

- Ask: `{CLI} approval add acceptance:android|ios|web|desktop|other --title 'title' --body 'how to open it, which steps to follow and what to expect'`; add `--attach <path>` for each screenshot (PNG or JPEG)
- On a real device (the user's own phone): `{CLI} approval add acceptance:real-device --title 'title' --body 'what to try and what to expect' --target 'how to open it on the phone'`. The card records the folder you run it in
- Several things to try with one build: repeat `--check 'title::how to test it'` (`title::@file` reads a file). Each gets its own result: passed, did not pass or not tested
- Pages the user should look at, such as the MR or a test build: `--link 'text=https://…'` (repeatable)
- When trying it needs a command first, such as a build or preparing data: `--run '<command>' [--run-name 'button text']` puts a button on the card. It runs only when the user presses it, in this folder, through the heavy queue, for at most 30 minutes (`--run-timeout 1h`). Use a command that ends by itself, never a server or a watcher. If it fails you get the end of its output as a message
- Labels for your own grouping: `--tag <word>` (repeatable, up to 5); list them with `{CLI} approval list --tag <word>`
- See what was asked: `{CLI} approval list --kind acceptance` (add `--all` to include handled ones), `{CLI} approval show <id>`

## Rules

- Run `list` before asking, and do not ask for the same thing twice. One thing per card.
- Leave passwords, keys, personal data and local paths out of the text and the screenshots.
- Never install anything on a real device, and never say something was tested on one. Queue it and wait for the result.
- Do not mark cards passed or send them back for the user. End your turn after asking; the result arrives as your next message. When it passed, continue with what comes next. When it did not, fix it and ask again with `--replaces <old id>`; parts with the same title that already passed stay passed.
- The user may put a card on hold or confirm it another way than you described. Never say it was tested in a way it was not.
- Say in your last reply what you asked and that it is waiting for the user.
");

pub(super) const DEVICE_SKILL: Msg = msg(r"---
name: device
description: Build an iOS or Android app, run it on the simulator or emulator of this worktree, take screenshots and ask the user to accept it with those screenshots. Use it after changing an iOS or Android app, whenever you need to see the app running, or before asking the user to test it.
---

# Simulators and emulators

Each worktree has its own device, so two versions of the same app never overwrite each other. Do not use `xcrun simctl`, `adb` or `emulator` yourself to start, install on or shut down devices.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder. Add `--platform ios` or `--platform android` when the project has both.

## Steps

1. Look: `{CLI} device list`
2. Start the device of this worktree: `{CLI} device boot`
3. Build the app with the project's own tools (run heavy builds through the `heavy` skill)
4. Install and start it: `{CLI} device install <path to .app or .apk>`, then `{CLI} device launch <bundle id or package name>`. A link can be opened with `{CLI} device open <url>`
5. Screenshot: `{CLI} device screenshot` prints the path of a PNG; look at it with the Read tool and check it shows what you meant
6. If you have the `acceptance` skill, ask for acceptance: `{CLI} approval add acceptance:ios --title 'title' --body 'what to try and what to expect' --target <bundle id> --attach <screenshot path>` (`acceptance:android` for Android; repeat `--attach` for more screenshots). `--target` is what “Open on the device” on the card starts: the bundle id or package name, or a link

## Rules

- If a tool or a device is missing, say what is missing. Do not install Xcode, the Android SDK, simulator images or other tools.
- Do not shut down or take over a device you did not start; `{CLI} device shutdown` only stops what was started here.
- Screenshots must not show passwords, keys or personal data.
");
