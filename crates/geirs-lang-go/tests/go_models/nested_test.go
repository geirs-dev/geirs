package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestNestedUnionFieldsSitBesideTheOuterTag(t *testing.T) {
	raw := `{"category":"text","type":"text_insert","pos":3,"value":"hi"}`
	var op EditorOperation
	if err := json.Unmarshal([]byte(raw), &op); err != nil {
		t.Fatal(err)
	}
	inner, ok := op.Value.(TextOperation)
	if !ok {
		t.Fatalf("%#v", op.Value)
	}
	ins, ok := inner.Value.(TextOperationTextInsert)
	if !ok || ins.Pos != 3 || ins.Value != "hi" {
		t.Fatalf("%#v", inner.Value)
	}
	out, err := json.Marshal(op)
	if err != nil {
		t.Fatal(err)
	}
	var a, b map[string]any
	_ = json.Unmarshal(out, &a)
	_ = json.Unmarshal([]byte(raw), &b)
	if len(a) != len(b) || a["category"] != "text" || a["type"] != "text_insert" || a["pos"] != b["pos"] {
		t.Fatalf("%s", out)
	}
}

func TestNestedUnknownInnerTagIsKept(t *testing.T) {
	raw := `{"category":"text","type":"text_rotate","deg":90}`
	var op EditorOperation
	if err := json.Unmarshal([]byte(raw), &op); err != nil {
		t.Fatal(err)
	}
	inner := op.Value.(TextOperation)
	if u, ok := inner.Value.(TextOperationUnknown); !ok || u.Tag != "text_rotate" {
		t.Fatalf("%#v", inner.Value)
	}
	out, err := json.Marshal(op)
	if err != nil {
		t.Fatal(err)
	}
	var a map[string]any
	_ = json.Unmarshal(out, &a)
	if a["category"] != "text" || a["type"] != "text_rotate" || a["deg"] != 90.0 {
		t.Fatalf("%s", out)
	}
}
