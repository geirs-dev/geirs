package {pkg}

import (
	"encoding/json/v2"
	"fmt"
	"testing"
	"time"
)

func TestEmptyOptionalValuesAreSent(t *testing.T) {
	note, list, extra := "", []string{}, map[string]int64{}
	data, err := json.Marshal(Plain{Note: &note, List: &list, Extra: &extra})
	if err != nil {
		t.Fatal(err)
	}
	if want := `{"tags":[],"labels":{},"note":"","list":[],"extra":{}}`; string(data) != want {
		t.Errorf("got %s, want %s", data, want)
	}
}

func TestNilOptionalValuesAreLeftOutAndNilCollectionsAreEmpty(t *testing.T) {
	data, err := json.Marshal(Plain{})
	if err != nil {
		t.Fatal(err)
	}
	if want := `{"tags":[],"labels":{}}`; string(data) != want {
		t.Errorf("got %s, want %s", data, want)
	}
	data, err = json.Marshal(Custom{})
	if err != nil {
		t.Fatal(err)
	}
	if want := `{"labels":{}}`; string(data) != want {
		t.Errorf("got %s, want %s", data, want)
	}
}

func TestNamesAreExactAndUnique(t *testing.T) {
	p, err := decodeJSON[Plain]([]byte(`{"NOTE":"x","tags":[],"labels":{}}`))
	if err != nil || p.Note != nil {
		t.Errorf("matched another case: %v %+v", err, p)
	}
	for _, raw := range []string{
		`{"tags":[],"labels":{},"note":"a","note":"b"}`,
		"{\"tags\":[],\"labels\":{},\"note\":\"\xff\"}",
	} {
		if p, err := decodeJSON[Plain]([]byte(raw)); err == nil {
			t.Errorf("%q decoded as %+v", raw, p)
		}
	}
}

func TestRequestsEncodeMapsInAStableOrder(t *testing.T) {
	labels := map[string]int64{}
	for i := range 20 {
		labels[fmt.Sprintf("k%02d", i)] = int64(i)
	}
	values := map[string]any{
		"plain":  Plain{Labels: labels},
		"custom": Custom{Labels: labels, AdditionalProperties: map[string]map[string]int64{"more": labels}},
	}
	for name, value := range values {
		first, err := encodeJSON(value)
		if err != nil {
			t.Fatal(err)
		}
		for range 20 {
			again, err := encodeJSON(value)
			if err != nil {
				t.Fatal(err)
			}
			if string(again) != string(first) {
				t.Fatalf("%s: %s, then %s", name, first, again)
			}
		}
	}
}

func TestZeroTimesAreSent(t *testing.T) {
	zero := time.Time{}
	data, err := json.Marshal(Times{At: &zero, Stamp: &zero})
	if err != nil {
		t.Fatal(err)
	}
	if want := `{"at":"0001-01-01T00:00:00Z","stamp":"0001-01-01T00:00:00Z"}`; string(data) != want {
		t.Errorf("got %s, want %s", data, want)
	}
	if data, err = json.Marshal(Times{}); err != nil || string(data) != `{}` {
		t.Errorf("%v %s", err, data)
	}
}

func TestSmallIntegersAreNumbersInArrays(t *testing.T) {
	raw := `{"direct":[1,2],"named":[3,255],"one":4}`
	levels, err := decodeJSON[Levels]([]byte(raw))
	if err != nil {
		t.Fatal(err)
	}
	if data, err := encodeJSON(levels); err != nil || string(data) != raw {
		t.Errorf("%v %s", err, data)
	}
}

func TestAnyValues(t *testing.T) {
	for raw, isNil := range map[string]bool{
		`{"tags":[],"labels":{}}`:               true,
		`{"tags":[],"labels":{},"raw":[1, {}]}`: false,
	} {
		p, err := decodeJSON[Plain]([]byte(raw))
		if err != nil || (p.Raw == nil) != isNil {
			t.Errorf("%s: %v %+v", raw, err, p)
		}
	}
	null, err := decodeJSON[AnyValue]([]byte(`{"value":null}`))
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range []AnyValue{null, {}} {
		if data, err := encodeJSON(v); err != nil || string(data) != `{"value":null}` {
			t.Errorf("%v %s", err, data)
		}
	}
}
