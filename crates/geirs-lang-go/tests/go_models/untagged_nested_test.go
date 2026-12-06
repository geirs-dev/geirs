package {pkg}

import (
	"encoding/json/v2"
	"testing"
	"time"
)

func TestDeepRecursiveUnionIsFast(t *testing.T) {
	raw := `{"v":1,"w":2}`
	for range 14 {
		raw = `{"v":1,"w":2,"next":` + raw + `,"extra":true}`
	}
	start := time.Now()
	var tree Tree
	if err := json.Unmarshal([]byte(raw), &tree); err != nil || tree.BigTree == nil {
		t.Fatalf("%v %+v", err, tree)
	}
	if took := time.Since(start); took > time.Second {
		t.Fatalf("decoding took %v", took)
	}
}
