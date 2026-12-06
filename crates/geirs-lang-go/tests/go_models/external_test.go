package {pkg}

import (
	"encoding/json/v2"
	"strings"
	"testing"
)

func TestExternalUnknownTagIsKeptAsReceived(t *testing.T) {
	raw := `{"Brand":{"x":1,"y":[true,null]}}`
	var e APIError
	if err := json.Unmarshal([]byte(raw), &e); err != nil {
		t.Fatal(err)
	}
	u, ok := e.Value.(APIErrorUnknown)
	if !ok || u.Tag != "Brand" || string(u.Raw) != raw {
		t.Fatalf("%#v", e.Value)
	}
	out, err := json.Marshal(e)
	if err != nil || string(out) != raw {
		t.Fatalf("%v %s", err, out)
	}
}

func TestExternalUnitAndPayloadVariants(t *testing.T) {
	var e APIError
	if err := json.Unmarshal([]byte(`"Unauthorized"`), &e); err != nil {
		t.Fatal(err)
	}
	if _, ok := e.Value.(APIErrorUnauthorized); !ok {
		t.Fatalf("%#v", e.Value)
	}
	if out, _ := json.Marshal(e); string(out) != `"Unauthorized"` {
		t.Fatalf("%s", out)
	}
	if err := json.Unmarshal([]byte(`{"Conflict":"id = 1"}`), &e); err != nil {
		t.Fatal(err)
	}
	if c, ok := e.Value.(APIErrorConflict); !ok || c.Value != "id = 1" {
		t.Fatalf("%#v", e.Value)
	}
	if err := json.Unmarshal([]byte(`{"Invalid":{"field":"name"}}`), &e); err != nil {
		t.Fatal(err)
	}
	if f, ok := e.Value.(FieldError); !ok || f.Field != "name" {
		t.Fatalf("%#v", e.Value)
	}
}

func TestExternalErrors(t *testing.T) {
	for _, bad := range []string{`"Conflict"`, `{"Conflict":"a","Many":[]}`, `{}`, `[1]`, `7`, `{"Conflict":3}`} {
		var e APIError
		if err := json.Unmarshal([]byte(bad), &e); err == nil {
			t.Errorf("%s decoded as %#v", bad, e.Value)
		}
	}
}

func TestEncodingAnEmptyUnionFails(t *testing.T) {
	_, err := json.Marshal(APIError{})
	if err == nil || !strings.Contains(err.Error(), "no variant") {
		t.Fatalf("%v", err)
	}
}
