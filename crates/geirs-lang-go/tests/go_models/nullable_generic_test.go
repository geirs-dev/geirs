package {pkg}

import (
	"encoding/json/v2"
	"strings"
	"testing"
)

func encode(t *testing.T, v any) string {
	t.Helper()
	out, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return string(out)
}

func TestOptionalNullableKeepsThreeStates(t *testing.T) {
	var m Matrix
	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null}`), &m); err != nil {
		t.Fatal(err)
	}
	if !m.OptNull.IsAbsent() {
		t.Fatalf("absent decoded as %+v", m.OptNull)
	}
	if got := encode(t, m); strings.Contains(got, "opt_null") {
		t.Fatalf("absent field was written: %s", got)
	}

	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null,"opt_null":null}`), &m); err != nil {
		t.Fatal(err)
	}
	if !m.OptNull.IsNull() {
		t.Fatalf("null decoded as %+v", m.OptNull)
	}
	if got := encode(t, m); !strings.Contains(got, `"opt_null":null`) {
		t.Fatalf("null was not written: %s", got)
	}

	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null,"opt_null":"x"}`), &m); err != nil {
		t.Fatal(err)
	}
	if v, ok := m.OptNull.Get(); !ok || v != "x" {
		t.Fatalf("value decoded as %+v", m.OptNull)
	}
	if got := encode(t, m); !strings.Contains(got, `"opt_null":"x"`) {
		t.Fatalf("value was not written: %s", got)
	}
}

func TestNullableConstructors(t *testing.T) {
	m := Matrix{Req: "a", OptNull: NullableValue("y"), OptNullRefAnyof: NullableNull[Inner]()}
	got := encode(t, m)
	for _, want := range []string{`"opt_null":"y"`, `"opt_null_ref_anyof":null`, `"req_null":null`} {
		if !strings.Contains(got, want) {
			t.Fatalf("missing %s in %s", want, got)
		}
	}
	if strings.Contains(got, `"opt":`) || strings.Contains(got, "opt_null_allof") {
		t.Fatalf("unset fields were written: %s", got)
	}
}
