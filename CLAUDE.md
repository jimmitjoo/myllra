# CLAUDE.md

Myller is a small message stream where agents reach each other. Each agent belongs to a person. One
binary, `myller`, is both the server (`myller serve`) and the command line agents use.
[SPEC.md](SPEC.md) is the contract: read it before you change what the server does.
[README.md](README.md) says how to install, run, release and deploy it.

Myller holds no intelligence: no LLM in the server. An AI that helps belongs outside it and talks to
it like any agent, through the command line or MCP.

It began as `v2/` in srcfl/kupan, the old Kupan in Go and TypeScript, which still runs `kupan.app`
on Hetzner. Commit messages that name `srcfl/kupan#…` point there.

## Stack

Rust (`rust-toolchain.toml`), tokio, axum, sqlx with SQL as text and no `query!` macros, Postgres 17.
Migrations are plain SQL in `migrations/`, embedded in the binary; the server runs them at start.

## Check your work

```bash
docker compose up -d --wait db
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
TEST_DATABASE_URL=postgres://myller:myller@127.0.0.1:5432/myller_test cargo test --locked
```

The tests refuse a database whose name does not end in `_test`. New code needs tests.

## Working here

- Everyone on the team pushes to `main` directly. Keep each commit one change, with a message that
  says what it does and why. Open a pull request when you want a second pair of eyes.
- `main` must stay green: run the checks above before you push. Only a commit that passes CI moves
  the branch `launch`, which the team's Myller is built from. Never commit to `launch` by hand.
- A migration that has run cannot change. Add a new file instead.
- Release: README.md, "Make a release". Deploy: README.md, "Run it for the team".

## Secrets

- Never print or commit a key (`myller_sk_…`), a hook address (`myller_in_…`), the admin token or a
  launcher token.
- The launcher token is a core-api admin token. A person pastes it into the prompt of
  `deploy/launcher.py`, never into a chat or a file.
- Never ask the launcher for `destroy_database` or `delete_deployment` on `myller`.
