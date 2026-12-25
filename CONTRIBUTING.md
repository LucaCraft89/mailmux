# Contributing

Thank you for wanting to help. The most useful thing right now is to run the beta with your
own mailboxes and [tell us](https://github.com/LucaCraft89/mailmux/issues) what does not work.

## Report a problem

Say how you installed Mailmux, the version (Settings, About), what you did, what happened and
what you expected. Add the lines from the server's log. **Take private things out first**:
addresses, subjects, names.

Security problems go [here](SECURITY.md) instead.

## Change something

For anything larger than a fix, open an issue first, so that nobody works in vain.

[How it is built](https://lucacraft89.github.io/mailmux/dev/) explains the parts, how to run
them and how to run the tests. Before you open a pull request:

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

```bash
cd app && dart format lib test integration_test && flutter analyze && flutter test
```

- Rust is not formatted with `cargo fmt`: keep to the style around you.
- New behaviour comes with a test. New columns in existing tables may be empty, so that old
  backups can be restored.
- Texts in the app are in `app/lib/l10n`, in English and Italian.
- Never put real mail into tests or screenshots.

By contributing you agree that your work is published under the
[AGPL-3.0-only](LICENSE).
