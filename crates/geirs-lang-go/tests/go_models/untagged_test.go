package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestUntaggedRejectsAKindOfNoVariant(t *testing.T) {
	var s StringOrNumber
	if err := json.Unmarshal([]byte(`true`), &s); err == nil {
		t.Fatal("expected no variant to match")
	}
	if err := json.Unmarshal([]byte(`null`), &s); err == nil {
		t.Fatal("expected null to match no variant")
	}
}

func TestUntaggedObjectKeysPickTheVariant(t *testing.T) {
	// An unknown property does not rule a variant out.
	var sh Shape
	if err := json.Unmarshal([]byte(`{"radius":1,"extra":true}`), &sh); err != nil || sh.Circle == nil {
		t.Errorf("%v %+v", err, sh)
	}
	// A missing required property does.
	sh = Shape{}
	if err := json.Unmarshal([]byte(`{}`), &sh); err != nil || sh.ShapeVariant4 == nil {
		t.Errorf("%v %+v", err, sh)
	}
}
