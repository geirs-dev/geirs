package {pkg}

import (
	"encoding/json/v2"
	"testing"
)

func TestListsAreChosenByTheKeysOfTheirItems(t *testing.T) {
	var v Lists
	if err := json.Unmarshal([]byte(`[{"f":1}]`), &v); err != nil || v.Array == nil {
		t.Errorf("%v %+v", err, v)
	}
	v = Lists{}
	if err := json.Unmarshal([]byte(`[{"b":1}]`), &v); err != nil || v.Array2 == nil {
		t.Errorf("%v %+v", err, v)
	}
}
