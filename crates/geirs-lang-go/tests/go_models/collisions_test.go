package {pkg}

import (
	"encoding/json/jsontext"
	"encoding/json/v2"
	"testing"
)

// Schemas named like runtime types or like generated helpers get other
// names instead of clashing.
func TestSchemasNamedLikeGeneratedNames(t *testing.T) {
	var s Shape
	if err := json.Unmarshal([]byte(`{"kind":"a"}`), &s); err != nil {
		t.Fatal(err)
	}
	var d DateType
	var n NullableType
	var f FileUploadType
	_, _, _ = d, n, f
	var c Color = ColorRed2
	if !c.IsKnown() || string(c) != "red" {
		t.Fatalf("%q", string(c))
	}
	var z jsontext.Value
	_ = z
	if _, ok := s.Value.(ShapeA2); !ok {
		t.Fatalf("%#v", s.Value)
	}
}
