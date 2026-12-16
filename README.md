# MailMind (the `home` branch)

**This branch is frozen.** It is the old web version of MailMind, kept for one
reason: mail chores run by hand still use its code. The live product is on
[`main`](https://github.com/lanterno/mailmind/tree/main): native apps over an
encrypted database, which cannot open this branch's `mailmind.db`. New work goes
there, not here.

Nothing runs this copy as a service any more, and no other program imports it: one
that reads mail asks `main`'s
[MCP server](https://github.com/lanterno/mailmind/blob/main/docs/mcp.md). Its web app
(`server.py` and `dashboard.html`) still starts with `just run`, but nobody uses it.

## What the chores need

| From | What |
|---|---|
| `manage.py` | the junk sweep and the expiry: each **moves mail** unless given `--dry` |
| `accounts.py` | `accounts()`, `connect(acct, timeout=...)`, `trash_folder(acct)`, `imap_quote(s)` |
| `config.py` | `accounts()`, which normalises the config file, and `resolve_credential(acct)`, which `connect()` calls |
| `mailsecrets.py` | the Proton Bridge password, for `proton` accounts |
| `mailmind.config.json` | the accounts themselves (gitignored; shape in `mailmind.config.example.json`, credential styles in `config.py`'s docstring) |

`just check-config` says, per account, whether its credential resolves; it
prints ok or fail, never a secret.

## Tests

Standard library only; nothing to install.

```
just test       # classifier, HTML and CSS sanitizers, expiry rules
just verify     # the above plus pyflakes, byte-compile and the inline JS check
```

`just test` passes. Nothing tests `accounts.py` directly.

## License

See [LICENSE](LICENSE).
