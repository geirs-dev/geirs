"""Behavior of generated aiohttp clients that the conformance corpus does not show.

usage: python aiohttp.py <root>   (the scratch directory of `toolchain.rs`) <packages.json>

Requests go to a local `aiohttp.web` server that records them.
"""

from __future__ import annotations

import asyncio
import importlib
import json
import sys
from pathlib import Path
from typing import Any

import aiohttp
from aiohttp import web

ROOT = Path(sys.argv[1])
PACKAGES = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
FAILURES: list[str] = []


def load(spec: str, role: str = "default") -> Any:
    entry = PACKAGES[role][spec]
    sys.path.insert(0, str(ROOT / entry["dir"] / "src"))
    importlib.import_module(entry["package"])
    return importlib.import_module(entry["package"] + ".client")


def check(cond: bool, what: str) -> None:
    if not cond:
        FAILURES.append(what)
        print(f"FAIL {what}")


class Server:
    """Records requests; `/slow` answers after `delay` seconds."""

    def __init__(self) -> None:
        self.requests: list[web.Request] = []
        self.delay = 0.0
        self.status = 200

    async def handle(self, request: web.Request) -> web.Response:
        self.requests.append(request)
        if request.path.endswith("/public"):
            await asyncio.sleep(self.delay)
        return web.Response(status=self.status)

    async def __aenter__(self) -> str:
        app = web.Application()
        app.router.add_route("*", "/{tail:.*}", self.handle)
        self.runner = web.AppRunner(app)
        await self.runner.setup()
        site = web.TCPSite(self.runner, "127.0.0.1", 0)
        await site.start()
        port = self.runner.addresses[0][1]
        return f"http://127.0.0.1:{port}/v1/"

    async def __aexit__(self, *_: object) -> None:
        await self.runner.cleanup()


async def ownership() -> None:
    mod = load("security-schemes")
    async with Server() as base:
        async with aiohttp.ClientSession() as session:
            client = mod.AsyncClient(base, http_client=session)
            async with client:
                await client.no_auth()
            check(not session.closed, "an injected aiohttp.ClientSession is closed by the client")
        own = mod.AsyncClient(base)
        check(own._session is None, "the client's own session is created before the first request")
        async with own:
            await own.no_auth()
            check(own._session is not None and not own._session.closed, "no own session after a call")
            session_in_use = own._session
        check(session_in_use.closed, "the client's own session stays open after `async with`")


async def default_headers_and_timeout() -> None:
    mod = load("security-schemes")
    server = Server()
    async with server as base:
        async with mod.AsyncClient(base, headers={"X-Trace": "t1"}, timeout=0.05) as client:
            server.delay = 0.0
            await client.no_auth()
            check(server.requests[0].headers.get("X-Trace") == "t1", "default headers are not sent")
            check(server.requests[0].path == "/v1/public", f"base URL: {server.requests[0].path}")
            server.delay = 0.4
            try:
                await client.no_auth()
                check(False, "the client timeout is not applied")
            except TimeoutError:
                pass


async def per_call_options() -> None:
    mod = load("security-schemes")
    server = Server()
    async with server as base:
        async with mod.AsyncClient(
            base,
            headers={"X-Trace": "t1", "X-Keep": "k"},
            timeout=0.05,
            bearer="b1",
            api_key_header="k1",
        ) as client:
            # Headers of the call replace the client's of the same name, whatever the case.
            await client.no_auth(
                request_options={"headers": {"x-trace": "t2", "X-New": "n"}, "timeout": 5.0}
            )
            first = server.requests[0]
            check(first.headers.getall("X-Trace") == ["t2"], f"X-Trace: {first.headers.getall('X-Trace')}")
            check(first.headers.get("X-Keep") == "k", "a header the call does not name was dropped")
            check(first.headers.get("X-New") == "n", "a new header of the call is not sent")
            # A call timeout beats the client's; `None` turns it off.
            server.delay = 0.3
            await client.no_auth(request_options={"timeout": None})
            await client.no_auth(request_options={"timeout": aiohttp.ClientTimeout(total=5)})
            try:
                await client.no_auth(request_options={})
                check(False, "the client timeout was lost")
            except TimeoutError:
                pass
            server.delay = 0.0
            await client.no_auth(request_options={})
            check(server.requests[-1].headers.get("X-Trace") == "t1", "client header lost")
            # Even the credentials' header can be replaced for one call.
            await client.bearer_or_key(request_options={"headers": {"Authorization": "Bearer other"}})
            auth = server.requests[-1].headers.getall("Authorization")
            check(auth == ["Bearer other"], f"Authorization: {auth}")
            # Without a header of the call, the credential is sent.
            await client.bearer_or_key()
            auth = server.requests[-1].headers.getall("Authorization")
            check(auth == ["Bearer b1"], f"Authorization: {auth}")


async def operation_headers_replace_defaults() -> None:
    shapes = load("client-shapes")
    server = Server()
    async with server as base:
        async with shapes.AsyncClient(
            base, headers={"X-Ids": "default", "Cookie": "d=1", "X-Keep": "k"}, basic=("a", "b")
        ) as client:
            server.status = 204
            await client.header_and_cookie_shapes(x_ids=[1, 2], flag=True)
            sent = server.requests[0].headers
            check(sent.getall("X-Ids") == ["1,2"], f"default X-Ids not replaced: {sent.getall('X-Ids')}")
            check(sent.getall("Cookie") == ["flag=true"], f"default Cookie not replaced: {sent.getall('Cookie')}")
            check(sent.get("X-Keep") == "k", "an unrelated default was dropped")


async def missing_credentials() -> None:
    mod = load("security-schemes")
    server = Server()
    async with server as base, mod.AsyncClient(base) as client:
        try:
            await client.scoped()
            check(False, "a missing credential did not fail")
        except mod.MissingCredentialsError:
            pass
        check(not server.requests, "a request was sent without credentials")


async def main() -> None:
    for step in (
        ownership,
        default_headers_and_timeout,
        per_call_options,
        operation_headers_replace_defaults,
        missing_credentials,
    ):
        try:
            await step()
        except Exception as e:  # noqa: BLE001 (a test script reports every failure)
            FAILURES.append(f"{step.__name__}: {type(e).__name__}: {e}")
            print(f"FAIL {step.__name__}: {type(e).__name__}: {e}")


asyncio.run(main())
if FAILURES:
    sys.exit(1)
print("aiohttp behaviour: ok")
