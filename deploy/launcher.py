#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp>=1.9,<2"]
# ///
"""The launcher's tools from a shell, for the deployment `myller`.

The launcher (srcfl/srcful-launcher) runs the small core on Sourceful's cluster. People drive it
from a chat, through its MCP server. This script calls the same tools from a shell, so that the
admin token is made, kept and sent without passing through a chat. README.md, "Run it for the
team", says when to run what.

    ./launcher.py up          first start, safe to run again: deploy, database, settings
    ./launcher.py redeploy    build the branch launch again and roll to it
    ./launcher.py status
    ./launcher.py logs [N]    the last N lines, 50 unless given
    ./launcher.py stop        no container runs; the address, the settings and the database stay
    ./launcher.py start       runs it again after a stop

It reads the launcher's token from LAUNCHER_TOKEN, else asks for it without showing it. The token
is a core-api admin token: keep it out of files and chats.
"""

import asyncio
import getpass
import os
import secrets
import sys
from pathlib import Path

from mcp import ClientSession
from mcp.client.streamable_http import streamablehttp_client

LAUNCHER_MCP = os.environ.get("LAUNCHER_MCP_URL", "https://mcp.launch.sourceful.dev/launcher-mcp/mcp")
SLUG = "myller"
PUBLIC_URL = f"https://{SLUG}.launch.sourceful.dev"
GIT_URL = "https://github.com/srcfl/myller"
# CI moves this branch to each commit on main that passes CI (.github/workflows/ci.yml, job launch).
GIT_REF = "launch"
PORT = 8787
# Tools that take the slug and nothing else. Each is a command here under the launcher's own name.
PLAIN = ("redeploy", "status", "stop", "start")
# Where Myller's admin token is kept on this machine. MYLLER_ADMIN_TOKEN_FILE names another place.
ADMIN_TOKEN_FILE = Path(os.environ.get("MYLLER_ADMIN_TOKEN_FILE") or Path.home() / ".config" / "myller" / "admin-token")


class Failed(Exception):
    pass


def admin_token() -> str:
    """The admin token from its file. Makes both on first use: 64 hex characters, mode 0600."""
    if ADMIN_TOKEN_FILE.exists():
        token = ADMIN_TOKEN_FILE.read_text().strip()
        if len(token) < 32:
            raise Failed(f"{ADMIN_TOKEN_FILE} holds fewer than 32 characters; delete it to make a new token")
        return token
    ADMIN_TOKEN_FILE.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    token = secrets.token_hex(32)
    fd = os.open(ADMIN_TOKEN_FILE, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(token + "\n")
    print(f"made an admin token in {ADMIN_TOKEN_FILE}")
    return token


async def call(session: ClientSession, tool: str, **args) -> str:
    """Calls one tool and returns its text. The launcher reports its own errors as text too."""
    result = await session.call_tool(tool, args)
    text = "\n".join(c.text for c in result.content if c.type == "text")
    if result.isError or text.startswith("core/ returned HTTP"):
        raise Failed(f"{tool}: {text}")
    return text


async def up(session: ClientSession) -> None:
    try:
        await call(session, "status", slug=SLUG)
        print(f"{SLUG} is already deployed")
    except Failed as e:
        if "HTTP 404" not in str(e):
            raise
        await call(session, "deploy", git_url=GIT_URL, git_ref=GIT_REF, name=SLUG, port=PORT, health_path="/healthz")
        print(f"asked the launcher to build and deploy {SLUG} from {GIT_REF}")
    # Safe to repeat: the same database comes back.
    await call(session, "enable_database", slug=SLUG)
    print("the database is on; the launcher sets DATABASE_URL")
    # One call, so the pod rolls once. The answer names the keys, never the values.
    values = {"MYLLER_PUBLIC_URL": PUBLIC_URL, "MYLLER_ADMIN_TOKEN": admin_token()}
    print(await call(session, "set_env_bulk", slug=SLUG, values=values))
    print(await call(session, "status", slug=SLUG))
    print(f"\nThe build takes some minutes. Follow it with `{sys.argv[0]} status`, then try {PUBLIC_URL}/healthz")


async def run(argv: list[str]) -> None:
    command = argv[0] if argv else ""
    if command not in ("up", "logs", *PLAIN):
        raise Failed("give one of: up, redeploy, status, logs [N], stop, start")
    tail = 50
    if command == "logs" and len(argv) > 1:
        if not argv[1].isdigit():
            raise Failed(f"logs takes a number of lines, not {argv[1]!r}")
        tail = int(argv[1])
    token = os.environ.get("LAUNCHER_TOKEN", "").strip()
    if not token:
        if not sys.stdin.isatty():
            raise Failed("set LAUNCHER_TOKEN, or run this in a terminal to be asked for the token")
        token = getpass.getpass("Launcher token: ").strip()
    if not token:
        raise Failed("no launcher token given")
    headers = {"Authorization": f"Bearer {token}"}
    async with (
        streamablehttp_client(LAUNCHER_MCP, headers=headers) as (read, write, _),
        ClientSession(read, write) as session,
    ):
        await session.initialize()
        if command == "up":
            await up(session)
        elif command == "logs":
            print(await call(session, "logs", slug=SLUG, tail=tail))
        else:
            print(await call(session, command, slug=SLUG))


def causes(e: BaseException) -> list[BaseException]:
    """The errors inside a group: a refused connection or a 401 comes wrapped in one."""
    if isinstance(e, BaseExceptionGroup):
        return [c for inner in e.exceptions for c in causes(inner)]
    return [e]


def main() -> int:
    try:
        asyncio.run(run(sys.argv[1:]))
    # Whatever went wrong, here or in the connection, comes out as one line each.
    except Exception as e:  # noqa: BLE001
        for cause in causes(e):
            if isinstance(cause, Failed):
                print(f"launcher: {cause}", file=sys.stderr)
                continue
            # The first line only: httpx adds a link to a page about the status code.
            why = (str(cause) or type(cause).__name__).splitlines()[0]
            print(f"launcher: could not talk to {LAUNCHER_MCP}: {why}", file=sys.stderr)
            if "401" in why or "403" in why:
                print("launcher: the token is wrong, has run out, or is not an admin's", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
