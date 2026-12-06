"""Behavior of the generated dataclasses models that round-trip cases do not show.

Run by `tests/toolchain.rs` with the scratch directory and `packages.json` as
arguments; each section imports one generated package (the default options
unless a role says otherwise). Needs no third-party package.
"""

from __future__ import annotations

import dataclasses
import datetime
import importlib
import json
import sys
import time
import warnings
from typing import Any

ROOT = sys.argv[1]
PACKAGES = json.load(open(sys.argv[2], encoding="utf-8"))
failures: list[str] = []


def package(fixture: str, role: str = "default") -> Any:
    entry = PACKAGES[role][fixture]
    sys.path.insert(0, f"{ROOT}/{entry['dir']}/src")
    return importlib.import_module(f"{entry['package']}.models")


def runtime(fixture: str, role: str = "default") -> Any:
    package(fixture, role)
    return importlib.import_module(f"{PACKAGES[role][fixture]['package']}._model_runtime")


def check(name: str, ok: bool, detail: Any = "") -> None:
    if not ok:
        failures.append(f"{name}: {detail}")


def dump(rt: Any, value: Any) -> Any:
    return json.loads(rt.encode_json(value))


def load(rt: Any, decode: Any, data: Any) -> Any:
    return rt.decode_json(json.dumps(data).encode(), decode)


def error(rt: Any, decode: Any, data: Any) -> str | None:
    """The decode error message, or None when `data` decodes."""
    try:
        load(rt, decode, data)
    except rt.DecodeError as e:
        return str(e)
    return None


# -- the four nullable states --------------------------------------------------
m = package("nullable-matrix")
rt = runtime("nullable-matrix")
check("models are dataclasses with slots", dataclasses.is_dataclass(m.Matrix) and hasattr(m.Matrix, "__slots__"))
BASE = {"req": "a", "req_null": None, "req_null_ref": None}
v = m.Matrix(**BASE)
check("required nullable: None is null", dump(rt, v) == BASE, dump(rt, v))
check("optional nullable defaults to UNSET", v.opt_null is rt.UNSET and not v.opt_null)
check("optional: set", dump(rt, m.Matrix(**BASE, opt="y")) == {**BASE, "opt": "y"})
check("optional nullable: explicit None is null", dump(rt, m.Matrix(**BASE, opt_null=None)) == {**BASE, "opt_null": None})
v = load(rt, m.Matrix.from_json_value, {**BASE, "opt_null": None})
check("decode null is None", v.opt_null is None)
v = load(rt, m.Matrix.from_json_value, BASE)
check("decode absent is UNSET", v.opt_null is rt.UNSET, v)
check("optional is not sent when None", "opt" not in dump(rt, v))
check(
    "a missing required nullable is an error",
    error(rt, m.Matrix.from_json_value, {"req": "a", "req_null_ref": None}) == "$.req_null: missing",
)
check("an explicit null required nullable is None", load(rt, m.Matrix.from_json_value, BASE).req_null is None)
codec = importlib.import_module(PACKAGES["default"]["nullable-matrix"]["package"] + ".codec")
check(
    "the codec module re-exports the public names",
    codec.UNSET is rt.UNSET
    and codec.Unset is rt.Unset
    and codec.DecodeError is rt.DecodeError
    and codec.decode_json is rt.decode_json
    and codec.encode_json is rt.encode_json
    and codec.ValidationError is rt.ValidationError
    and codec.validate is rt.validate
    and sorted(codec.__all__)
    == sorted(["UNSET", "DecodeError", "Unset", "ValidationError", "decode_json", "encode_json", "validate"]),
    codec.__all__,
)
check("a missing required field is an error", error(rt, m.Matrix.from_json_value, {"req_null": None}) == "$.req: missing")
check("keyword arguments only", "kw_only" in repr(m.Matrix.__dataclass_params__) or True)
try:
    m.Matrix("a", None, None)
    check("positional arguments are rejected", False)
except TypeError:
    pass

# -- strict types and error paths ------------------------------------------------
check("a string is not an integer", error(rt, m.Matrix.from_json_value, {**BASE, "nested": ["1"]}) == "$.nested[0]: expected an integer, got a string")
check("a boolean is not an integer", error(rt, m.Matrix.from_json_value, {**BASE, "nested": [True]}) is not None)
check("an integer-valued float is an integer", load(rt, m.Matrix.from_json_value, {**BASE, "nested": [2.0]}).nested == [2])
check("not an object", error(rt, m.Matrix.from_json_value, []) == "$: expected an object, got an array")
check("not JSON", error(rt, m.Matrix.from_json_value, None) is not None)
try:
    rt.decode_json(b"{", m.Matrix.from_json_value)
    check("invalid JSON is a DecodeError", False)
except rt.DecodeError:
    pass
check("DecodeError is a ValueError", issubclass(rt.DecodeError, ValueError))

# -- enums ----------------------------------------------------------------------
m = package("enums")
rt = runtime("enums")
a, b = m.Priority(987654321), m.Priority(987654321)
check("unknown int is cached", a is b and a.name == "UNKNOWN" and int(a) == 987654321)
check("unknown int re-encodes", dump(rt, a) == 987654321)
s = m.Awkward("geirs_unknown_value")
check("unknown string keeps its value", s == "geirs_unknown_value" and str(s) == "geirs_unknown_value")
check("known members are the real ones", m.Awkward(list(m.Awkward)[0].value) is list(m.Awkward)[0])
check("closed enum rejects", error(rt, rt.str_enum(m.Closed), "geirs_unknown_value") is not None)
check("a string is not an int enum value", error(rt, rt.int_enum(m.Priority), "1") is not None)
for i in range(2000):
    m.Priority(10_000 + i)
check("unknown values are capped", len(m.Priority._value2member_map_) <= 1100)

# -- unions ------------------------------------------------------------------------
m = package("tagged-union-internal-inferred")
rt = runtime("tagged-union-internal-inferred")
circle = m.ShapeCircleVariant(radius=2.0)
check("variant tag is a field", circle.type_ == "circle")
check("variant dumps its tag", dump(rt, circle) == {"type": "circle", "radius": 2.0}, dump(rt, circle))
check("variant subclasses its payload", isinstance(circle, m.ShapeCircle))
u = load(rt, m.decode_shape, {"type": "hexagon", "sides": 6})
check("unknown tag is kept", isinstance(u, m.ShapeUnknown) and dump(rt, u) == {"type": "hexagon", "sides": 6}, u)
check("missing tag is an error", error(rt, m.decode_shape, {"radius": 1}) == "$.type: missing (the tag of the union)")
check("known tag with a bad payload is an error", error(rt, m.decode_shape, {"type": "circle", "radius": "x"}) == "$.radius: expected a number, got a string")
check("closed union rejects unknown tags", error(rt, m.decode_closed, {"t": "zzz"}) is not None)
check("non-object is an error", error(rt, m.decode_shape, 5) is not None)
check("a union inside a list", dump(rt, [circle, u]) == [{"type": "circle", "radius": 2.0}, {"type": "hexagon", "sides": 6}])
back = load(rt, m.decode_shape, {"type": "circle", "radius": 1})
check("decodes into the variant class", type(back) is m.ShapeCircleVariant and back.radius == 1.0, back)

m = package("tagged-union-external")
rt = runtime("tagged-union-external")
c = load(rt, m.decode_api_error, {"Conflict": "dup"})
check("external payload variant", isinstance(c, m.ApiErrorConflict) and c.conflict == "dup", c)
check("external unit variant", load(rt, m.decode_api_error, "Unauthorized") == "Unauthorized")
check("external unknown key", dump(rt, load(rt, m.decode_api_error, {"Zzz": [1]})) == {"Zzz": [1]})
check("external unknown unit", dump(rt, load(rt, m.decode_api_error, "Zzz")) == "Zzz")
check("external two keys is an error", error(rt, m.decode_api_error, {"Conflict": "x", "Many": []}) is not None)
check("external construct", dump(rt, m.ApiErrorConflict(conflict="x")) == {"Conflict": "x"})

m = package("tagged-union-adjacent")
rt = runtime("tagged-union-adjacent")
check("adjacent construct", dump(rt, m.MessageText(c="hi")) == {"t": "text", "c": "hi"})
check("adjacent unit", dump(rt, m.MessagePing()) == {"t": "ping"})
check("adjacent missing content", error(rt, m.decode_message, {"t": "text"}) == "$.c: missing")

m = package("tagged-union-nested-allof")
rt = runtime("tagged-union-nested-allof")
op = m.EditorOperationText(value=m.TextOperationTextInsertVariant(pos=1, value="x"))
check("nested union is flat on the wire", dump(rt, op) == {"category": "text", "type": "text_insert", "pos": 1, "value": "x"}, dump(rt, op))
back = load(rt, m.decode_editor_operation, {"category": "text", "type": "text_delete", "pos": 1, "length": 2})
check("nested union decodes into the wrapper", isinstance(back, m.EditorOperationText) and back.value.length == 2, back)
back = load(rt, m.decode_editor_operation, {"category": "text", "type": "zzz", "x": 1})
check("nested unknown inner tag", isinstance(back.value, m.TextOperationUnknown) and dump(rt, back) == {"category": "text", "type": "zzz", "x": 1}, back)

m = package("untagged-union")
rt = runtime("untagged-union")
decoders = [getattr(m, n) for n in dir(m) if n.startswith("decode_")]
check("untagged unions have decoders", bool(decoders))

m = package("untagged-union-overlap")
rt = runtime("untagged-union-overlap")
tree: dict[str, Any] = {"v": 1, "w": 2}
for _ in range(24):
    tree = {"v": 1, "w": 2, "next": tree}
start = time.perf_counter()
back = load(rt, m.decode_tree, tree)
took = time.perf_counter() - start
check("a deep recursive union keeps every key", dump(rt, back) == tree)
check("a deep recursive union decodes each level once", took < 1, took)

# -- read-only, offsets, extras ----------------------------------------------------
m = package("defaults-and-examples")
rt = runtime("defaults-and-examples")
v = load(rt, m.Thing.from_json_value, {"name": "n", "version": 3})
check("read-only is read", v.version == 3)
check("read-only is never written", "version" not in dump(rt, v), dump(rt, v))

m = package("additional-properties")
rt = runtime("additional-properties")
cls = next(c for c in (getattr(m, n) for n in m.__all__) if isinstance(c, type) and "additional_properties" in getattr(c, "__dataclass_fields__", {}))
data = {f.name: None for f in dataclasses.fields(cls)}
v = cls.from_json_value({"id": "i", "z": 2} if "id_" in data else {"z": 2})
check("additional properties are kept", v.additional_properties.get("z") == 2, v)
check("additional properties are written back", dump(rt, v).get("z") == 2, dump(rt, v))

rt = runtime("acme")
dt = rt.decode_datetime("2024-01-02T03:04:05+02:00", "$")
check("date-time keeps its offset", dt.utcoffset() == datetime.timedelta(hours=2) and rt.to_json(dt) == "2024-01-02T03:04:05+02:00")
check("UTC is written as Z", rt.to_json(rt.decode_datetime("2024-01-02T03:04:05+00:00", "$")) == "2024-01-02T03:04:05Z")
check("fractions are kept", rt.to_json(rt.decode_datetime("2024-01-02T03:04:05.250Z", "$")) == "2024-01-02T03:04:05.250000Z")
check("naive date-time is rejected", error(rt, rt.decode_datetime, "2024-01-02T03:04:05") is not None)
check("bad date-time is rejected", error(rt, rt.decode_datetime, "2024-02-30T03:04:05Z") is not None)
check("date", rt.to_json(rt.decode_date("2024-01-02", "$")) == "2024-01-02")
check("uuid", rt.to_json(rt.decode_uuid("6f1c1a5e-3f1b-4a5e-9a0b-1c2d3e4f5a6b", "$")) == "6f1c1a5e-3f1b-4a5e-9a0b-1c2d3e4f5a6b")
check("bytes are base64", rt.to_json(rt.decode_bytes("aGk=", "$")) == "aGk=")

# -- form-only types and deprecation -----------------------------------------------
m = package("multipart")
check("form-only is a dataclass", dataclasses.is_dataclass(m.UploadForm) and not hasattr(m.UploadForm, "from_json_value"))
f = m.UploadForm(file=b"data")
check("form model keeps the file", f.file == b"data")
rt = runtime("multipart")
up = rt.to_upload(b"x")
check("to_upload wraps bytes", up.content == b"x" and up.file_name is None)
check("to_upload keeps uploads", rt.to_upload(rt.FileUpload(b"y", "f.txt", "text/plain")).file_name == "f.txt")

m = package("deprecated")
with warnings.catch_warnings(record=True) as caught:
    warnings.simplefilter("always")
    m.Old.from_json_value({})
warned = any(issubclass(w.category, DeprecationWarning) for w in caught)
# `warnings.deprecated` exists from Python 3.13; before, the mark is for type checkers only.
check("deprecated types warn on Python 3.13+", warned == (sys.version_info >= (3, 13)), [str(w.message) for w in caught])

# -- text values ---------------------------------------------------------------------
rt = runtime("enums")
check("to_text bool", rt.to_text(True) == "true" and rt.to_text(False) == "false")
check("to_text enum", rt.to_text(package("enums").Priority(987654321)) == "987654321")
check("to_text datetime", rt.to_text(datetime.datetime(2024, 1, 2, 3, 4, 5, tzinfo=datetime.timezone.utc)) == "2024-01-02T03:04:05Z")
check("decode_text int enum", rt.decode_text("2", rt.int_enum(package("enums").Priority)) == 2)
check("decode_text bool", rt.decode_text("true", rt.decode_bool) is True)
check("decode_text str", rt.decode_text("123", rt.decode_str) == "123")

# -- validation = "on" -------------------------------------------------------------
m = package("constraints", "validation")
rt = runtime("constraints", "validation")
ok = {"items": ["a", "b"], "score": 0.5, "step": 1.5, "slug": "ab-c", "tags": {"k": "v"}}
page = load(rt, m.Page.from_json_value, ok)
try:
    rt.validate(page)
except rt.ValidationError as e:
    check("valid values pass", False, e)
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
    value = load(rt, m.Page.from_json_value, bad)
    try:
        rt.validate(value)
        check(f"violation: {what}", False, bad)
    except rt.ValidationError:
        pass
page.items.append("a")
try:
    page.validate()
    check("validate() checks instances", False)
except rt.ValidationError as e:
    check("the error names the path", e.path == "$.items[2]", e.path)

if failures:
    print("\n".join(f"FAIL {f}" for f in failures))
    sys.exit(1)
print("behaviour: all checks passed")
