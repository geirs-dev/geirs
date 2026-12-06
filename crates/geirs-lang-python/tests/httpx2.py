"""Behavior of generated httpx2 clients that the conformance corpus does not show.

usage: python httpx2.py <root>   (the scratch directory of `toolchain.rs`) <packages.json>

Requests go to `httpx2.MockTransport`s injected through `http_client`.
"""

from __future__ import annotations

import asyncio
import importlib
import json
import sys
import warnings
from pathlib import Path
from typing import Any

import httpx2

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


class Recorder:
    """A mock transport handler that records requests and answers with `responses`."""

    def __init__(self, *responses: httpx2.Response) -> None:
        self.requests: list[httpx2.Request] = []
        self.responses = list(responses) or [httpx2.Response(200)]

    def __call__(self, request: httpx2.Request) -> httpx2.Response:
        request.read()
        self.requests.append(request)
        return self.responses[min(len(self.requests), len(self.responses)) - 1]


def sync_client(mod: Any, recorder: Recorder, **kwargs: Any) -> tuple[Any, httpx2.Client]:
    http = httpx2.Client(transport=httpx2.MockTransport(recorder))
    return mod.Client("https://api.test/v1/", http_client=http, **kwargs), http


# -- construction and ownership ---------------------------------------------------------


def injected_client_is_not_closed() -> None:
    mod = load("security-schemes")
    rec = Recorder()
    client, http = sync_client(mod, rec)
    with client:
        client.no_auth()
    check(not http.is_closed, "an injected httpx2.Client is closed by the client")
    own = mod.Client("https://api.test")
    with own:
        pass
    check(own._http.is_closed, "the client's own httpx2.Client stays open after `with`")
    check(rec.requests[0].url == "https://api.test/v1/public", f"base URL: {rec.requests[0].url}")


def default_headers_and_timeout() -> None:
    mod = load("security-schemes")
    rec = Recorder()
    client, _ = sync_client(mod, rec, headers={"X-Trace": "t1"}, timeout=2.5)
    client.no_auth()
    request = rec.requests[0]
    check(request.headers.get("X-Trace") == "t1", "default headers are not sent")
    timeout = request.extensions.get("timeout", {})
    check(timeout.get("read") == 2.5, f"timeout not applied: {timeout}")


def per_call_options() -> None:
    mod = load("security-schemes")
    rec = Recorder()
    client, _ = sync_client(
        mod, rec, headers={"X-Trace": "t1", "X-Keep": "k"}, timeout=2.5, bearer="b1", api_key_header="k1"
    )
    # Headers of the call replace the client's of the same name, whatever the case.
    client.no_auth(request_options={"headers": {"x-trace": "t2", "X-New": "n"}, "timeout": 9.0})
    first = rec.requests[0]
    check(first.headers.get_list("X-Trace") == ["t2"], f"X-Trace: {first.headers.get_list('X-Trace')}")
    check(first.headers.get("X-Keep") == "k", "a header the call does not name was dropped")
    check(first.headers.get("X-New") == "n", "a new header of the call is not sent")
    check(first.extensions.get("timeout", {}).get("read") == 9.0, "call timeout not applied")
    # `None` turns the timeout off; nothing given keeps the client's.
    client.no_auth(request_options={"timeout": None})
    check(rec.requests[1].extensions["timeout"]["read"] is None, "timeout=None did not disable it")
    client.no_auth(request_options={})
    check(rec.requests[2].extensions["timeout"]["read"] == 2.5, "client timeout lost")
    check(rec.requests[2].headers.get("X-Trace") == "t1", "client header lost")
    # The operation's own headers (here the cookies and credentials) replace a default of
    # the same name, so the name is sent once.
    shapes = load("client-shapes")
    srec = Recorder(httpx2.Response(204))
    sclient, _ = sync_client(
        shapes, srec, headers={"X-Ids": "default", "Cookie": "d=1", "X-Keep": "k"}, basic=("a", "b")
    )
    sclient.header_and_cookie_shapes(x_ids=[1, 2], flag=True)
    sent = srec.requests[0].headers
    check(sent.get_list("X-Ids") == ["1,2"], f"default X-Ids not replaced: {sent.get_list('X-Ids')}")
    check(sent.get_list("Cookie") == ["flag=true"], f"default Cookie not replaced: {sent.get_list('Cookie')}")
    check(sent.get("X-Keep") == "k", "an unrelated default was dropped")
    # Even the credentials' header can be replaced for one call.
    client.bearer_or_key(request_options={"headers": {"Authorization": "Bearer other"}})
    check(
        rec.requests[3].headers.get_list("Authorization") == ["Bearer other"],
        f"Authorization: {rec.requests[3].headers.get_list('Authorization')}",
    )

    async def main() -> None:
        arec = Recorder()
        http = httpx2.AsyncClient(transport=httpx2.MockTransport(arec))
        async with mod.AsyncClient("https://api.test", http_client=http, timeout=2.5) as aclient:
            await aclient.no_auth(request_options={"headers": {"X-Call": "c"}, "timeout": 7.0})
        check(arec.requests[0].headers.get("X-Call") == "c", "async call header")
        check(arec.requests[0].extensions["timeout"]["read"] == 7.0, "async call timeout")
        await http.aclose()

    asyncio.run(main())


# -- authentication -----------------------------------------------------------------------


def missing_credentials_fail_before_sending() -> None:
    mod = load("security-schemes")
    rec = Recorder()
    client, _ = sync_client(mod, rec)
    try:
        client.uses_default()
    except mod.MissingCredentialsError as e:
        check(e.operation == "uses_default", f"operation: {e.operation}")
    else:
        check(False, "no MissingCredentialsError without credentials")
    check(not rec.requests, "a request was sent without credentials")
    # Anonymous is allowed: no credentials needed, none sent.
    client.optional_auth()
    check("Authorization" not in rec.requests[-1].headers, "anonymous call sent credentials")


def first_satisfiable_alternative_wins() -> None:
    mod = load("security-schemes")
    rec = Recorder()
    client, _ = sync_client(mod, rec, bearer="b1", api_key_header="k1", api_key_query="q1")
    client.bearer_or_key()
    request = rec.requests[0]
    check(request.headers.get("Authorization") == "Bearer b1", "bearer not applied first")
    check("X-API-Key" not in request.headers, "a second alternative was applied too")
    check(not request.url.query, f"query key sent: {request.url.query!r}")


def basic_auth() -> None:
    mod = load("client-shapes")
    rec = Recorder(httpx2.Response(204))
    client, _ = sync_client(mod, rec, basic=("ana", "s3cret"))
    client.header_and_cookie_shapes()
    got = rec.requests[0].headers.get("Authorization")
    check(got == "Basic YW5hOnMzY3JldA==", f"basic auth header: {got}")


# -- errors and responses -----------------------------------------------------------------


def errors() -> None:
    mod = load("client-shapes")
    rec = Recorder(
        httpx2.Response(409, json={"f1": "a"}),
        httpx2.Response(500, text="teapot"),
        httpx2.Response(202, content=b"not json"),
        httpx2.Response(201, json={"name": "x"}),
    )
    client, _ = sync_client(mod, rec)
    try:
        client.multi_success()
    except mod.UnexpectedStatusError:
        check(False, "a documented 4XX raised UnexpectedStatusError")
    except mod.ApiError as e:
        check(e.status == 409, f"status {e.status}")
        check(type(e.parsed).__name__ == "Big", f"parsed is {type(e.parsed).__name__}")
        check(json.loads(e.content) == {"f1": "a"}, "raw content")
        check(e.headers.get("content-type") == "application/json", "headers")
    # `default` covers 500 (418 would be `4XX`).
    try:
        client.multi_success()
    except mod.ApiError as e:
        check(not isinstance(e, mod.UnexpectedStatusError), "default is documented")
        check(e.parsed is None and e.content == b"teapot", f"default body: {e.parsed!r}")
    try:
        client.multi_success()
    except mod.DecodeError as e:
        check(e.status == 202 and e.content == b"not json", "DecodeError fields")
        check(e.__cause__ is not None, "DecodeError has no cause")
    else:
        check(False, "an undecodable 2xx did not raise DecodeError")
    # An undocumented 2xx is unexpected.
    try:
        client.multi_success()
    except mod.UnexpectedStatusError as e:
        check(e.status == 201 and e.parsed is None, "UnexpectedStatusError fields")
        check(isinstance(e, mod.ApiError), "UnexpectedStatusError is an ApiError")
    else:
        check(False, "an undocumented 2xx did not raise UnexpectedStatusError")


def response_with_headers() -> None:
    mod = load("client-shapes")
    rec = Recorder(httpx2.Response(200, json={"name": "n"}, headers={"X-Mode": "fast"}))
    client, _ = sync_client(mod, rec)
    got = client.multi_success(body=None)
    check(isinstance(got, mod.ApiResponse), f"not an ApiResponse: {got!r}")
    check(got.status == 200 and got.headers.get("X-Mode") == "fast", "status/headers")
    check(got.body.name == "n", f"body: {got.body!r}")
    check(rec.requests[0].content == b"", "an absent optional body was sent")


def keyword_arguments_dict() -> None:
    mod = load("client-shapes")
    rec = Recorder(httpx2.Response(200, json={"name": "n"}))
    client, _ = sync_client(mod, rec, basic=("a", "b"))
    client.many_inputs(a="x", b=1, q1="1", q2="2", q3="3", q4="4", x_trace="t")
    url = rec.requests[0].url
    check(url.path == "/v1/many/x/1", f"path: {url.path}")
    check("opt" not in url.params, "an absent optional key was sent")


# -- bodies -------------------------------------------------------------------------------


def read_only_fields_are_not_sent() -> None:
    mod = load("defaults-and-examples")
    models = importlib.import_module(PACKAGES["default"]["defaults-and-examples"]["package"] + ".models")
    rec = Recorder(httpx2.Response(201, json={"name": "a", "version": 2}))
    client, _ = sync_client(mod, rec)
    thing = models.Thing.model_validate({"name": "a", "version": 1})
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        got = client.create_thing(thing)
    sent = json.loads(rec.requests[0].content)
    check(sent == {"name": "a"}, f"sent {sent}")
    check(got.version == 2, "the server's read-only value is decoded")
    check(
        any(issubclass(w.category, DeprecationWarning) for w in caught),
        "a kept deprecated operation does not warn",
    )


def multipart_files() -> None:
    mod = load("multipart")
    rec = Recorder(httpx2.Response(204))
    client, _ = sync_client(mod, rec)
    client.inline_upload([b"raw", ("b.txt", b"named", "text/plain")])
    body = rec.requests[0].content
    check(b'name="files"\r\nContent-Type: application/octet-stream\r\n\r\nraw' in body, f"raw file part: {body!r}")
    check(b'filename="b.txt"\r\nContent-Type: text/plain' in body, f"named file part: {body!r}")
    check(rec.requests[0].headers["content-type"].startswith("multipart/form-data"), "content type")


# -- async --------------------------------------------------------------------------------


def async_client() -> None:
    mod = load("client-shapes")

    async def main() -> None:
        rec = Recorder(httpx2.Response(200, json={"name": "n"}, headers={"X-Mode": "m"}))
        http = httpx2.AsyncClient(transport=httpx2.MockTransport(rec))
        async with mod.AsyncClient("https://api.test", http_client=http) as client:
            got = await client.multi_success(body=None)
        check(got.body.name == "n", "async result")
        check(not http.is_closed, "an injected httpx2.AsyncClient is closed")
        await http.aclose()
        own = mod.AsyncClient("https://api.test")
        async with own:
            pass
        check(own._http.is_closed, "the async client's own httpx2.AsyncClient stays open")

    asyncio.run(main())


def exploded_form_objects() -> None:
    # An exploded `form` object or map: one pair per property, without the name.
    mod = load("edges")
    models = importlib.import_module(PACKAGES["default"]["edges"]["package"] + ".models")
    rec = Recorder(httpx2.Response(204))
    client, _ = sync_client(mod, rec)
    client.exploded(flat=models.ExplodedFlat(m=3, n="z y"), extra={"k": "v"})
    query = rec.requests[0].url.query.decode()
    check(query == "m=3&n=z%20y&k=v", f"exploded query: {query}")


def mutual_tls_needs_no_credential() -> None:
    mod = load("edges")
    rec = Recorder(httpx2.Response(204))
    client, _ = sync_client(mod, rec)
    client.needs_mtls()
    check("Authorization" not in rec.requests[0].headers, "mutual TLS sent a credential")


def modes() -> None:
    entry = PACKAGES["sync_only"]["client-shapes"]
    text = (ROOT / entry["dir"] / "src" / entry["package"] / "client.py").read_text()
    check("\nclass Client:" in text and "class AsyncClient" not in text, "async = false")
    async_only = load("client-shapes", "async_only")
    check(hasattr(async_only, "AsyncClient") and not hasattr(async_only, "Client"), "sync = false")


for test in [
    injected_client_is_not_closed,
    default_headers_and_timeout,
    per_call_options,
    missing_credentials_fail_before_sending,
    first_satisfiable_alternative_wins,
    basic_auth,
    errors,
    response_with_headers,
    keyword_arguments_dict,
    read_only_fields_are_not_sent,
    multipart_files,
    exploded_form_objects,
    mutual_tls_needs_no_credential,
    async_client,
    modes,
]:
    try:
        test()
    except Exception as e:  # noqa: BLE001
        FAILURES.append(test.__name__)
        print(f"FAIL {test.__name__}: {type(e).__name__}: {e}")

print(f"{len(FAILURES)} failure(s)")
sys.exit(1 if FAILURES else 0)
