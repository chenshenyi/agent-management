# Acceptance

A card in Agent Management on which the user marks something as passed or sends it back. Nothing is sent anywhere.

Every command here starts with `{CLI}` (`…` below). Write that path exactly, and run it in this session's working folder.

`… approval add acceptance:android|ios|web|desktop|other --title '…' --body 'how to open it, what to do and what to expect'`

- Several things to try with one build: `--check 'title::how to test it'` for each (`title::@file` reads a file). Each gets its own result: passed, did not pass or not tested
- Screenshots: `--attach <path>` for each (PNG or JPEG)
- Pages to look at, such as the MR or a test build: `--link 'text=https://…'` for each
- A command that has to run first, such as a build: `--run '<command>' [--run-name 'button text'] [--run-timeout 1h]` puts a button on the card. It runs here, through the heavy queue, when the user presses it, for at most 30 minutes unless you say otherwise. It must end by itself: no servers or watchers. If it fails you get the end of its output
- On the user's own phone: `acceptance:real-device`, with `--target 'how to open it on the phone'`

`… approval list --kind acceptance` (`--all` includes handled ones) and `… approval show <id>` show what was asked.

## Rules

- List before asking, and do not ask for the same thing twice. One build or one change per card, in the language the user uses with you.
- Say what to do and what should happen, so that it can be tried without reading the code. Try what you can yourself first.
- No passwords, keys, personal data or local paths in the text or the screenshots.
- End your turn after asking; the result arrives as your next message. When it passed, continue. When it did not, fix it and ask again with `--replaces <old id>`: parts with the same title that already passed stay passed.
- Never mark a card passed or send it back for the user, never install anything on a real device, and never say something was tested in a way it was not. The user may put a card on hold or confirm it another way than you described.
- Say in your last reply what you asked and that it waits for the user.
