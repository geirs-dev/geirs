package {pkg}

import (
	"encoding/json/jsontext"
	"encoding/json/v2"
	"testing"
)

func TestAdditionalPropertiesAreKeptAndSorted(t *testing.T) {
	var e Extensible
	if err := json.Unmarshal([]byte(`{"zeta":[1],"id":"a","alpha":{"k":null}}`), &e); err != nil {
		t.Fatal(err)
	}
	if e.ID != "a" || len(e.AdditionalProperties) != 2 {
		t.Fatalf("%+v", e)
	}
	out, err := json.Marshal(e)
	if err != nil {
		t.Fatal(err)
	}
	if string(out) != `{"id":"a","alpha":{"k":null},"zeta":[1]}` {
		t.Fatalf("%s", out)
	}
	// A declared name in the map does not duplicate the field.
	e.AdditionalProperties["id"] = jsontext.Value(`"b"`)
	out, _ = json.Marshal(e)
	if string(out) != `{"id":"a","alpha":{"k":null},"zeta":[1]}` {
		t.Fatalf("%s", out)
	}
}
