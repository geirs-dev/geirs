package {pkg}

import (
	"encoding/json/v2"
	"strings"
	"testing"
)

func TestRequiredNullableKeepsNull(t *testing.T) {
	var m Matrix
	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null}`), &m); err != nil {
		t.Fatal(err)
	}
	if m.ReqNull != nil || m.ReqNullRef != nil {
		t.Fatalf("%+v", m)
	}
	out, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(out), `"req_null":null`) || !strings.Contains(string(out), `"req_null_ref":null`) {
		t.Fatalf("null was not written back: %s", out)
	}
}

// The documented limit of nullable = "pointer": an explicit null in an
// optional nullable field is the same as an absent one.
func TestOptionalNullableCollapses(t *testing.T) {
	var m Matrix
	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null,"opt_null":null}`), &m); err != nil {
		t.Fatal(err)
	}
	if m.OptNull != nil {
		t.Fatalf("%+v", m)
	}
	out, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(out), "opt_null") {
		t.Fatalf("expected the field to be absent: %s", out)
	}
}

func TestOptionalEmptyArrayIsNotAbsent(t *testing.T) {
	var m Matrix
	if err := json.Unmarshal([]byte(`{"req":"a","req_null":null,"req_null_ref":null,"nested":[]}`), &m); err != nil {
		t.Fatal(err)
	}
	out, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(out), `"nested":[]`) {
		t.Fatalf("the empty array was dropped: %s", out)
	}
}
