package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestAdjacentVariants(t *testing.T) {
	var m Message
	if err := json.Unmarshal([]byte(`{"t":"ping"}`), &m); err != nil {
		t.Fatal(err)
	}
	if _, ok := m.Value.(MessagePing); !ok {
		t.Fatalf("%#v", m.Value)
	}
	if out, _ := json.Marshal(m); string(out) != `{"t":"ping"}` {
		t.Fatalf("%s", out)
	}
	if err := json.Unmarshal([]byte(`{"t":"point","c":{"x":1,"y":2}}`), &m); err != nil {
		t.Fatal(err)
	}
	if p, ok := m.Value.(Point); !ok || p.X != 1 || p.Y != 2 {
		t.Fatalf("%#v", m.Value)
	}
	if out, _ := json.Marshal(m); string(out) != `{"t":"point","c":{"x":1,"y":2}}` {
		t.Fatalf("%s", out)
	}
}

func TestAdjacentNeedsTagAndContent(t *testing.T) {
	for _, bad := range []string{`{"t":"text"}`, `{"c":"x"}`, `{"t":7,"c":"x"}`, `"text"`} {
		var m Message
		if err := json.Unmarshal([]byte(bad), &m); err == nil {
			t.Errorf("%s decoded as %#v", bad, m.Value)
		}
	}
}

func TestAdjacentUnknownTagIsKeptAsReceived(t *testing.T) {
	raw := `{"t":"later","c":[1,2]}`
	var m Message
	if err := json.Unmarshal([]byte(raw), &m); err != nil {
		t.Fatal(err)
	}
	u, ok := m.Value.(MessageUnknown)
	if !ok || u.Tag != "later" || string(u.Raw) != raw {
		t.Fatalf("%#v", m.Value)
	}
	if out, _ := json.Marshal(m); string(out) != raw {
		t.Fatalf("%s", out)
	}
}
