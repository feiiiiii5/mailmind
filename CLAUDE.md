# CLAUDE.md

This branch (`home`) is frozen; the live MailMind is on `main`. Read README.md.

It is kept for mail chores run by hand, at their owner's request: they use `manage.py`
and `accounts.py`, which lean on `config.py`, `mailsecrets.py` and `mailmind.config.json`.
No other program imports it.

Never print `mailmind.config.json` or anything a credential resolves to; it is
gitignored, and this repository is public. Never push this branch to `main`.
