package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestAwkwardWireNamesRoundTrip(t *testing.T) {
	raw := `{"-":1,"a,b":2,"say \"hi\"":3,"back\\slash":4,"it's":5,"with space":6,"plain":7}`
	var a Awkward
	if err := json.Unmarshal([]byte(raw), &a); err != nil {
		t.Fatal(err)
	}
	if a.Dash != 1 || a.AB != 2 || a.Quoted != 3 || a.Backslash != 4 || a.Apostrophe != 5 || a.WithSpace != 6 || a.Plain != 7 {
		t.Fatalf("%+v", a)
	}
	out, err := json.Marshal(a)
	if err != nil {
		t.Fatal(err)
	}
	var want, got map[string]any
	_ = json.Unmarshal([]byte(raw), &want)
	_ = json.Unmarshal(out, &got)
	if len(want) != len(got) {
		t.Fatalf("%s", out)
	}
	for k, v := range want {
		if got[k] != v {
			t.Fatalf("%q: %v != %v in %s", k, got[k], v, out)
		}
	}
}
