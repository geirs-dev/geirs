package __PKG__

import "testing"

func TestTextOfNamedEventsReplacesInvalidUTF8(t *testing.T) {
	kinds := map[string]string{"t": "text", "j": "json"}
	for name, want := range map[string]string{
		"t":       `{"data":"caf\ufffd","event":"t"}`,
		"new\xff": `{"data":"caf\ufffd","event":"new\ufffd"}`,
	} {
		got, err := namedEvent(kinds, name, []byte("caf\xe9"))
		if err != nil {
			t.Errorf("%q: %v", name, err)
			continue
		}
		a, errA := decodeJSON[map[string]string](got)
		b, errB := decodeJSON[map[string]string]([]byte(want))
		if errA != nil || errB != nil || a["data"] != b["data"] || a["event"] != b["event"] {
			t.Errorf("%q: got %s (%v), want %s (%v)", name, got, errA, want, errB)
		}
	}
	if got, err := namedEvent(kinds, "j", []byte("\"caf\xe9\"")); err == nil {
		t.Errorf("a JSON event with invalid UTF-8 became %s", got)
	}
}

func TestObjectPairs(t *testing.T) {
	pairs, err := objectPairs([]byte(`{"s":"a b","n":1.5,"none":null,"o":{"x":[1]}}`))
	if err != nil || len(pairs) != 3 {
		t.Fatalf("%v %+v", err, pairs)
	}
	for i, want := range []textPair{{key: "s", value: "a b"}, {key: "n", value: "1.5"}, {key: "o", value: `{"x":[1]}`}} {
		if pairs[i] != want {
			t.Errorf("got %+v, want %+v", pairs[i], want)
		}
	}
	for _, raw := range []string{``, `[]`, `null`, `{`, `{"a"`, `{"a":`, `{"a":1`, `{"a":1]`, `{"a":1,}`, `{1:2}`, `{"a":1,"a":2}`} {
		if pairs, err := objectPairs([]byte(raw)); err == nil {
			t.Errorf("%q gave %+v", raw, pairs)
		}
	}
}
