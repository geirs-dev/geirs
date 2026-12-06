"""Behavior of the generated models that round-trip cases do not show.

Run by `tests/toolchain.rs` with the scratch directory and `packages.json` as
arguments; each section imports one generated package (the default options
unless a role says otherwise).
"""

from __future__ import annotations

import dataclasses
import datetime
import importlib
import json
import sys
import warnings
from typing import Any

from pydantic import TypeAdapter, ValidationError

ROOT = sys.argv[1]
PACKAGES = json.load(open(sys.argv[2], encoding="utf-8"))
failures: list[str] = []


def package(fixture: str, role: str = "default") -> Any:
    entry = PACKAGES[role][fixture]
    sys.path.insert(0, f"{ROOT}/{entry['dir']}/src")
    return importlib.import_module(f"{entry['package']}.models")


def submodule(fixture: str, name: str) -> Any:
    package(fixture)
    return importlib.import_module(f"{PACKAGES['default'][fixture]['package']}.{name}")


def dump(tp: Any, value: Any) -> Any:
    return json.loads(TypeAdapter(tp).dump_json(value, by_alias=True, exclude_unset=True))


def load(tp: Any, data: Any) -> Any:
    return TypeAdapter(tp).validate_json(json.dumps(data).encode())


def check(name: str, ok: bool, detail: Any = "") -> None:
    if not ok:
        failures.append(f"{name}: {detail}")


def raises(tp: Any, data: Any) -> bool:
    try:
        load(tp, data)
    except ValidationError:
        return True
    return False


# -- the four nullable states --------------------------------------------------
m = package("nullable-matrix")
BASE = {"req": "a", "req_null": None, "req_null_ref": None}
WIRE = dict(BASE)
v = m.Matrix(**BASE)
check("required nullable: None is null", dump(m.Matrix, v) == WIRE, dump(m.Matrix, v))
v = m.Matrix(**{**BASE, "opt": "y"})
check("optional: set", dump(m.Matrix, v) == {**WIRE, "opt": "y"})
v = m.Matrix(**{**BASE, "opt_null": None})
check("optional nullable: explicit None is null", dump(m.Matrix, v) == {**WIRE, "opt_null": None})
v = load(m.Matrix, {**WIRE, "opt_null": None})
check("decode null is set", "opt_null" in v.model_fields_set and v.opt_null is None)
v = load(m.Matrix, WIRE)
check("decode absent is unset", "opt_null" not in v.model_fields_set and v.opt_null is None)
check("required nullable may not be absent", raises(m.Matrix, {"req": "a", "req_null_ref": None}))
check("optional is not sent when unset", "opt" not in dump(m.Matrix, v))

# -- enums ----------------------------------------------------------------------
m = package("enums")
a, b = m.Priority(987654321), m.Priority(987654321)
check("unknown int is cached", a is b and a.name == "UNKNOWN" and int(a) == 987654321)
check("unknown int re-encodes", dump(m.Priority, a) == 987654321)
s = m.Awkward("geirs_unknown_value")
check("unknown string keeps its value", s == "geirs_unknown_value" and str(s) == "geirs_unknown_value")
check("known members are the real ones", m.Awkward(list(m.Awkward)[0].value) is list(m.Awkward)[0])
check("closed enum rejects", raises(m.Closed, "geirs_unknown_value"))
check("a string is not an int enum value", raises(m.Priority, "x"))
for i in range(2000):
    m.Priority(10_000 + i)
check("unknown values are capped", len(m.Priority._value2member_map_) <= 1100)

# -- unions ------------------------------------------------------------------------
m = package("tagged-union-internal-inferred")
circle = m.ShapeCircleVariant(radius=2.0)
check("variant dumps its tag", dump(m.Shape, circle) == {"type": "circle", "radius": 2.0}, dump(m.Shape, circle))
check("variant with the tag set by the user", dump(m.Shape, m.ShapeCircleVariant(type="circle", radius=1.0))["type"] == "circle")
u = load(m.Shape, {"type": "hexagon", "sides": 6})
check("unknown tag is kept", isinstance(u, m.ShapeUnknown) and dump(m.Shape, u) == {"type": "hexagon", "sides": 6})
check("missing tag is an error", raises(m.Shape, {"radius": 1}))
check("known tag with a bad payload is an error", raises(m.Shape, {"type": "circle", "radius": "x"}))
check("closed union rejects unknown tags", raises(m.Closed, {"type": "zzz"}))
check("non-object is an error", raises(m.Shape, 5))
check("a union inside a list", dump(list[m.Shape], [circle, u]) == [{"type": "circle", "radius": 2.0}, {"type": "hexagon", "sides": 6}])

m = package("tagged-union-external")
c = load(m.ApiError, {"Conflict": "dup"})
check("external payload variant", isinstance(c, m.ApiErrorConflict) and c.conflict == "dup")
check("external unit variant", load(m.ApiError, "Unauthorized") == "Unauthorized")
check("external unknown key", dump(m.ApiError, load(m.ApiError, {"Zzz": [1]})) == {"Zzz": [1]})
check("external unknown unit", dump(m.ApiError, load(m.ApiError, "Zzz")) == "Zzz")
check("external two keys is an error", raises(m.ApiError, {"Conflict": "x", "Many": []}))
check("external construct", dump(m.ApiError, m.ApiErrorConflict(conflict="x")) == {"Conflict": "x"})

m = package("tagged-union-adjacent")
check("adjacent construct", dump(m.Message, m.MessageText(c="hi")) == {"t": "text", "c": "hi"})
check("adjacent unit", dump(m.Message, m.MessagePing()) == {"t": "ping"})

m = package("tagged-union-nested-allof")
op = m.EditorOperationText(value=m.TextOperationTextInsertVariant(pos=1, value="x"))
check("nested union is flat on the wire", dump(m.EditorOperation, op) == {"category": "text", "type": "text_insert", "pos": 1, "value": "x"}, dump(m.EditorOperation, op))
back = load(m.EditorOperation, {"category": "text", "type": "text_delete", "pos": 1, "length": 2})
check("nested union decodes into the wrapper", isinstance(back, m.EditorOperationText) and back.value.length == 2, back)
back = load(m.EditorOperation, {"category": "text", "type": "zzz", "x": 1})
check("nested unknown inner tag", isinstance(back.value, m.TextOperationUnknown) and dump(m.EditorOperation, back) == {"category": "text", "type": "zzz", "x": 1})

# -- untagged unions: the best fit -------------------------------------------------
# The round-trip corpus decodes these from JSON: this decodes them from Python objects.
m = package("untagged-union-best-fit")
DEEP = {"inner": {"a": 1, "b": 2, "c": 3, "d": 4}, "x": 5, "y": 6}
for name, data, kept in [
    ("SummaryOrMap", {"total": 1, "other": 2}, None),
    ("MapOrSummary", {"total": 1, "other": 2}, None),
    ("SummaryOrMap", {}, None),
    # The highest-scoring member rejects the value: the next one takes it.
    ("SummaryOrMap", {"total": 1, "other": "x"}, {"total": 1}),
    ("MapOrSummary", {"total": 1, "other": "x"}, {"total": 1}),
    ("DeepOrWide", DEEP, None),
    ("WideOrDeep", DEEP, None),
    ("SummaryOrExtras", {"total": 1, "other": 2}, None),
    ("Holder", {"value": {"total": 1}, "maybe": {"total": 1, "other": 2}}, None),
    ("Holder", {"value": {"total": 1}, "maybe": None}, None),
    ("NullableVariant", {"total": 1, "other": 2}, None),
    ("NullableVariant", None, None),
    ("Nested", {"total": 1, "other": 2}, None),
    ("Nested", {"total": "a", "other": "b"}, None),
    # Equal scores keep the order of the members.
    ("Tie", {"id": 1, "left": 2, "right": 3}, {"id": 1, "left": 2}),
    ("ReversedTie", {"id": 1, "left": 2, "right": 3}, {"id": 1, "right": 3}),
    # Equal scores: smart mode keeps the type of the value.
    ("NumberOrText", {"value": "1"}, None),
    ("NumberOrText", {"value": 1}, None),
    ("Tree", {"total": 1, "other": {"total": 2, "deep": {"x": 3}}}, None),
    ("Tree", 5, None),
]:
    tp = getattr(m, name)
    want = data if kept is None else kept
    try:
        got = dump(tp, TypeAdapter(tp).validate_python(data))
    except ValidationError as e:
        got = e
    check(f"best fit: {name} from Python", got == want, (data, got))
check("best fit: null decodes from JSON", load(m.NullableVariant, None) is None)
check("equal scores: the first model", isinstance(load(m.SummaryOrMap, {"total": 1}), m.Summary))
check("equal scores: the first member", load(m.MapOrSummary, {"total": 1}) == {"total": 1})

blob = b'{"total":1,"data":"aGk=","at":"2024-01-02T03:04:05Z"}'
for strict in (False, True):
    b = TypeAdapter(m.BlobOrSummary).validate_json(blob, strict=strict)
    check("best fit: JSON bytes and dates", isinstance(b, m.Blob) and b.data == b"hi", (strict, b))
check("best fit: bytes encode as base64", TypeAdapter(m.BlobOrSummary).dump_json(b, by_alias=True) == blob, b)

holder = m.Holder(value=m.Summary(total=1), other=[m.Wide(inner=1, x=2)])
check("best fit: instances are kept", isinstance(holder.value, m.Summary) and isinstance(holder.other[0], m.Wide), holder)
with warnings.catch_warnings():
    warnings.simplefilter("error")
    check("best fit: instances encode", dump(m.Holder, holder) == {"value": {"total": 1}, "other": [{"inner": 1, "x": 2}]})
    check("best fit: a dict encodes", dump(m.SummaryOrMap, {"total": 1, "a": 2}) == {"total": 1, "a": 2})

try:
    load(m.SummaryOrMap, {"total": "x", "other": 2})
    check("best fit: no member fits", False)
except ValidationError as e:
    found = sorted((str(x["loc"][-2]), x["loc"][-1], x["type"]) for x in e.errors())
    check(
        "best fit: one error per member",
        found == [("Summary", "total", "int_parsing"), ("dict[str, int]", "total", "int_parsing")],
        e.errors(),
    )
for mode in ("validation", "serialization"):
    schema = TypeAdapter(m.SummaryOrMap).json_schema(mode=mode)
    check(
        f"best fit: the {mode} JSON schema is a plain anyOf",
        schema.get("anyOf") == [{"$ref": "#/$defs/Summary"}, {"additionalProperties": {"type": "integer"}, "type": "object"}],
        schema,
    )

# Every level would double the work if each member were decoded to compare them.
m = package("untagged-union-overlap")
deep: Any = {"v": 1}
for _ in range(40):
    deep = {"v": 1, "w": 1, "next": deep}
check("best fit: a deep value decodes in linear time", dump(m.Tree, load(m.Tree, deep)) == deep)

# -- read-only, offsets, extras ----------------------------------------------------
m = package("defaults-and-examples")
ro = [n for n, f in m.Thing.model_fields.items() if f.exclude]
check("read-only fields are excluded", ro, ro)
v = m.Thing.model_validate_json(b'{"name": "n", "version": 3}')
check("read-only is read but never written", "version" not in json.loads(v.model_dump_json(by_alias=True, exclude_unset=True)))

m = package("additional-properties")
cls = next(c for c in (getattr(m, n) for n in m.__all__) if isinstance(c, type) and getattr(c, "model_config", {}).get("extra") == "allow")
v = cls.model_validate_json(b'{"id": "i", "z": 2}')
check("additional properties are kept", (v.model_extra or {}).get("z") == 2, v.model_extra)

dt = TypeAdapter(__import__("pydantic").AwareDatetime)
check("date-time keeps its offset", dt.dump_json(dt.validate_json(b'"2024-01-02T03:04:05+02:00"')) == b'"2024-01-02T03:04:05+02:00"')
check("UTC is written as Z", dt.dump_json(dt.validate_json(b'"2024-01-02T03:04:05Z"')) == b'"2024-01-02T03:04:05Z"')
check("naive date-time is rejected", raises(__import__("pydantic").AwareDatetime, "2024-01-02T03:04:05"))

# -- form-only types and deprecation -----------------------------------------------
m = package("multipart")
check("form-only is a dataclass", dataclasses.is_dataclass(m.UploadForm) and not hasattr(m.UploadForm, "model_validate_json"))
f = m.UploadForm(file=b"data")
check("form model keeps the file", f.file == b"data")
rt = submodule("multipart", "_model_runtime")
up = rt.to_upload(b"x")
check("to_upload wraps bytes", up.content == b"x" and up.file_name is None)
check("to_upload keeps uploads", rt.to_upload(rt.FileUpload(b"y", "f.txt", "text/plain")).file_name == "f.txt")

m = package("deprecated")
with warnings.catch_warnings(record=True) as caught:
    warnings.simplefilter("always")
    m.Old.model_validate_json(b"{}")
check("deprecated types warn", any(issubclass(w.category, DeprecationWarning) for w in caught), [str(w.message) for w in caught])

# -- text values ---------------------------------------------------------------------
rt = submodule("enums", "_model_runtime")
check("to_text bool", rt.to_text(True) == "true" and rt.to_text(False) == "false")
check("to_text enum", rt.to_text(package("enums").Priority(987654321)) == "987654321")
check("to_text datetime", rt.to_text(datetime.datetime(2024, 1, 2, 3, 4, 5, tzinfo=datetime.timezone.utc)) == "2024-01-02T03:04:05Z")
check("to_text offset", rt.to_text(datetime.datetime(2024, 1, 2, 3, 4, 5, tzinfo=datetime.timezone(datetime.timedelta(hours=2)))) == "2024-01-02T03:04:05+02:00")
check("validate_strings int enum", TypeAdapter(package("enums").Priority).validate_strings("2") == 2)
check("validate_strings bool", TypeAdapter(bool).validate_strings("true") is True)

# -- validation = "on" -------------------------------------------------------------
m = package("constraints", "validation")
ok = {"items": ["a", "b"], "score": 0.5, "step": 1.5, "slug": "ab-c", "tags": {"k": "v"}}
check("valid values pass", not raises(m.Page, ok))
for what, bad in {
    "unique items": {"items": ["a", "a"]},
    "item min length": {"items": [""]},
    "exclusive minimum": {"items": [], "score": 0},
    "exclusive maximum": {"items": [], "score": 1},
    "multiple of": {"items": [], "step": 0.3},
    "alias pattern": {"items": [], "slug": "Not A Slug"},
    "alias max length": {"items": [], "slug": "a" * 65},
    "min properties": {"items": [], "tags": {}},
    "value max length": {"items": [], "tags": {"k": "x" * 33}},
}.items():
    check(f"violation: {what}", raises(m.Page, bad), bad)
page = m.Page.model_validate_json(json.dumps(ok))
page.items.append("a")  # mutation is not checked, validate() is
try:
    TypeAdapter(m.Page).validate_python(page)
    check("validate() re-checks instances", False)
except ValidationError:
    pass
off = package("constraints", "unvalidated")
check("validation can be turned off", not raises(off.Page, {"items": ["a", "a"], "score": 5}))

if failures:
    print("\n".join(f"FAIL {f}" for f in failures))
    sys.exit(1)
print("behaviour: all checks passed")
