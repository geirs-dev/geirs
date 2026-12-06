package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

// "cat" and "kitty" map to the same schema: a wrapper tells them apart.
func TestSharedPayloadKeepsItsTag(t *testing.T) {
	for _, tag := range []string{"cat", "kitty"} {
		raw := `{"petType":"` + tag + `","name":"Tom"}`
		var p Pet
		if err := json.Unmarshal([]byte(raw), &p); err != nil {
			t.Fatal(err)
		}
		out, err := json.Marshal(p)
		if err != nil {
			t.Fatal(err)
		}
		var a map[string]any
		_ = json.Unmarshal(out, &a)
		if a["petType"] != tag || a["name"] != "Tom" || len(a) != 2 {
			t.Fatalf("%s -> %s", raw, out)
		}
	}
}

func TestInternalTagMustBeAString(t *testing.T) {
	for _, bad := range []string{`{"name":"Tom"}`, `{"petType":3}`, `[]`, `null`} {
		var p Pet
		if err := json.Unmarshal([]byte(bad), &p); err == nil {
			t.Errorf("%s decoded as %#v", bad, p.Value)
		}
	}
}
