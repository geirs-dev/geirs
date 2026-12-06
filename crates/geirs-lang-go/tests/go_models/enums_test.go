package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestOpenStringEnumKeepsUnknownValues(t *testing.T) {
	var a Awkward
	if err := json.Unmarshal([]byte(`"brand new"`), &a); err != nil {
		t.Fatal(err)
	}
	if a.IsKnown() || a != "brand new" {
		t.Fatalf("%q", string(a))
	}
	out, _ := json.Marshal(a)
	if string(out) != `"brand new"` {
		t.Fatalf("%s", out)
	}
	if !AwkwardPlus.IsKnown() {
		t.Fatal("a declared value is not known")
	}
}

func TestOpenIntegerEnumKeepsUnknownValues(t *testing.T) {
	var p Priority
	if err := json.Unmarshal([]byte(`987654321`), &p); err != nil {
		t.Fatal(err)
	}
	if p.IsKnown() || p != 987654321 {
		t.Fatalf("%d", p)
	}
	var s Signed
	if err := json.Unmarshal([]byte(`-1`), &s); err != nil || s != SignedMinus1 {
		t.Fatalf("%v %d", err, s)
	}
}

func TestClosedEnumRejectsUnknownValues(t *testing.T) {
	var c Closed
	if err := json.Unmarshal([]byte(`"x"`), &c); err != nil || !c.IsKnown() {
		t.Fatalf("%v", err)
	}
	if err := json.Unmarshal([]byte(`"z"`), &c); err == nil {
		t.Fatal("expected an error for an undeclared value")
	}
	if err := json.Unmarshal([]byte(`3`), &c); err == nil {
		t.Fatal("expected an error for a number")
	}
}
