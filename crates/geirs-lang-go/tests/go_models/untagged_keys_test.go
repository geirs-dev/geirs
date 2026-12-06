package {pkg}

import (
	"encoding/json/v2"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestOneObjectVariantNeedsItsKeys(t *testing.T) {
	for _, raw := range []string{`{}`, `{"note":null}`, `[]`, `1`, `null`} {
		var v TextOrSummary
		if err := json.Unmarshal([]byte(raw), &v); err == nil {
			t.Errorf("%s decoded as %+v", raw, v)
		}
	}
}

// Each union is A{data} | B{data}: both variants know the same top-level keys.
func TestNestedKeysDecideATie(t *testing.T) {
	for _, c := range []struct {
		raw    string
		decode func([]byte) (isA, isB bool, err error)
		want   string
	}{
		{`{"data":{"y":1,"new":{"x":1}},"new":2}`, pickPlain, "B"},
		{`{"data":{"x":1,"o":null}}`, pickPlain, "A"},
		{`{"data":{"new":1}}`, pickPlain, ""},
		{`{"data":{"x":null}}`, pickPlain, ""},
		{`{"data":null}`, pickPlain, ""},
		{`{"data":[]}`, pickPlain, ""},
		{`{"data":[{"x":1,"y":1},null,{"y":1,"new":2}]}`, pickItems, "B"},
		{`{"data":{"k":{"y":1,"new":2}}}`, pickValues, "B"},
		{`{"data":[1,{"y":1,"new":2}]}`, pickPos, "B"},
		{`{"data":{"id":1,"k":{"y":1,"new":2}}}`, pickExtra, "B"},
		{`{"data":{"b":1}}`, pickOpt, "B"},
		{`{"data":{"b":1,"new":2}}`, pickOpt, "B"},
		{`{"data":{"b":1},"new":2}`, pickOpt, "B"},
		{`{"data":{"x":1,"y":1,"next":{"y":1,"new":2}}}`, pickChain, "B"},
		{`{"data":{"type":"one","y":1,"new":2}}`, pickInternal, "B"},
		{`{"data":{"type":"two","new":2}}`, pickInternal, "A"},
		{`{"data":{"one":{"y":1,"new":2}}}`, pickExternal, "B"},
		{`{"data":{"t":"one","c":{"y":1,"new":2},"new":3}}`, pickAdjacent, "B"},
		{`{"data":[{"x":1,"y":1},[[{"y":1,"new":2},[]]]]}`, pickLink, "B"},
	} {
		isA, isB, err := c.decode([]byte(c.raw))
		got := ""
		if isA {
			got += "A"
		}
		if isB {
			got += "B"
		}
		if got != c.want || (err != nil) != (c.want == "") {
			t.Errorf("%s: got %q, want %q (%v)", c.raw, got, c.want, err)
		}
	}
}

func pickPlain(raw []byte) (bool, bool, error) {
	var v Plain
	err := json.Unmarshal(raw, &v)
	return v.PlainA != nil, v.PlainB != nil, err
}

func pickItems(raw []byte) (bool, bool, error) {
	var v Items
	err := json.Unmarshal(raw, &v)
	return v.ItemsA != nil, v.ItemsB != nil, err
}

func pickValues(raw []byte) (bool, bool, error) {
	var v Values
	err := json.Unmarshal(raw, &v)
	return v.ValuesA != nil, v.ValuesB != nil, err
}

func pickPos(raw []byte) (bool, bool, error) {
	var v Pos
	err := json.Unmarshal(raw, &v)
	return v.PosA != nil, v.PosB != nil, err
}

func pickExtra(raw []byte) (bool, bool, error) {
	var v Extra
	err := json.Unmarshal(raw, &v)
	return v.ExtraA != nil, v.ExtraB != nil, err
}

func pickOpt(raw []byte) (bool, bool, error) {
	var v Opt
	err := json.Unmarshal(raw, &v)
	return v.OptA != nil, v.OptB != nil, err
}

func pickChain(raw []byte) (bool, bool, error) {
	var v Chain
	err := json.Unmarshal(raw, &v)
	return v.ChainA != nil, v.ChainB != nil, err
}

func pickInternal(raw []byte) (bool, bool, error) {
	var v Internal
	err := json.Unmarshal(raw, &v)
	return v.InternalA != nil, v.InternalB != nil, err
}

func pickExternal(raw []byte) (bool, bool, error) {
	var v External
	err := json.Unmarshal(raw, &v)
	return v.ExternalA != nil, v.ExternalB != nil, err
}

func pickAdjacent(raw []byte) (bool, bool, error) {
	var v Adjacent
	err := json.Unmarshal(raw, &v)
	return v.AdjacentA != nil, v.AdjacentB != nil, err
}

func pickLink(raw []byte) (bool, bool, error) {
	var v Link
	err := json.Unmarshal(raw, &v)
	return v.LinkA != nil, v.LinkB != nil, err
}

func TestNullOnlyFitsKeysThatCanBeNull(t *testing.T) {
	for _, raw := range []string{`{"n":null,"j":null,"q":1,"o":null}`, `{"j":null,"q":1}`} {
		var v Nulls
		if err := json.Unmarshal([]byte(raw), &v); err != nil || v.NullsA == nil {
			t.Errorf("%s: %v %+v", raw, err, v)
		}
	}
}

func TestStructsNeedTheirKeysOutsideUnions(t *testing.T) {
	for raw, missing := range map[string]string{
		`{}`:                  "/data",
		`{"data":null}`:       "/data",
		`{"data":{}}`:         "/data/x",
		`{"data":{"x":null}}`: "/data/x",
	} {
		v := PlainA{Data: NeedX{X: 7}}
		err := json.Unmarshal([]byte(raw), &v)
		if err == nil || v.Data.X != 7 {
			t.Errorf("%s: %v %+v", raw, err, v)
			continue
		}
		key := missing[strings.LastIndex(missing, "/")+1:]
		if !strings.Contains(err.Error(), strconv.Quote(key)) {
			t.Errorf("%s: the error does not name %q: %v", raw, key, err)
		}
	}
	var v PlainA
	if err := json.Unmarshal([]byte(`{"data":{"x":1,"new":[{}]},"new":2}`), &v); err != nil || v.Data.X != 1 {
		t.Errorf("%v %+v", err, v)
	}
	if err := json.Unmarshal([]byte(`{"data":{"x":1},"new":2}`), &v, json.RejectUnknownMembers(true)); err == nil {
		t.Error("RejectUnknownMembers is ignored")
	}
	var n NullsA
	if err := json.Unmarshal([]byte(`{"j":null,"q":1,"o":null}`), &n); err != nil || n.Q != 1 || n.N != nil {
		t.Errorf("%v %+v", err, n)
	}
	var l Login
	if err := json.Unmarshal([]byte(`{"user":"a"}`), &l); err != nil || l.User != "a" {
		t.Errorf("%v %+v", err, l)
	}
}

func TestStructsWithExtraKeysNeedTheirKeys(t *testing.T) {
	var o Open
	if err := json.Unmarshal([]byte(`{"id":1,"a\"b":2,"k":3}`), &o); err != nil || o.ID != 1 || len(o.AdditionalProperties) != 1 || o.AdditionalProperties["k"] != 3 {
		t.Errorf("%v %+v", err, o)
	}
	if err := json.Unmarshal([]byte(`{"k":3}`), &o); err == nil {
		t.Errorf("decoded as %+v", o)
	}
	if err := json.Unmarshal([]byte(`{"id":1,"k":"text"}`), &o); err == nil {
		t.Errorf("decoded as %+v", o)
	}
}

// Every value is a valid RecB. Only checking the keys while decoding takes
// exponential time: RecA fails after it has decoded next.
func TestRecursiveUnionWithAKeyAfterItIsFast(t *testing.T) {
	raw := `{"data":{"y":1}}`
	for range 60 {
		raw = `{"next":` + raw + `,"data":{"y":1}}`
	}
	done := make(chan error, 1)
	var v Rec
	go func() { done <- json.Unmarshal([]byte(raw), &v) }()
	select {
	case err := <-done:
		if err != nil || v.RecB == nil {
			t.Fatalf("%v %+v", err, v)
		}
	case <-time.After(time.Second):
		t.Fatal("decoding takes more than a second")
	}
}

func TestRecursiveTieIsFast(t *testing.T) {
	for _, depth := range []int{12, 200} {
		raw := `{"v":1,"new":2}`
		for range depth {
			raw = `{"v":1,"next":` + raw + `,"new":2}`
		}
		start := time.Now()
		done := make(chan error, 1)
		go func() {
			var v Tie
			done <- json.Unmarshal([]byte(raw), &v)
		}()
		select {
		case err := <-done:
			if err != nil {
				t.Fatal(err)
			}
			t.Logf("depth %d: %v", depth, time.Since(start))
		case <-time.After(time.Second):
			t.Fatalf("depth %d takes more than a second", depth)
		}
	}
}
