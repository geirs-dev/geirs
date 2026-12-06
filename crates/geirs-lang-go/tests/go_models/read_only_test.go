package {pkg}

import (
	"encoding/json/v2"
	"strings"
	"testing"
)

func TestReadOnlyIsDecodedButNeverEncoded(t *testing.T) {
	var th Thing
	if err := json.Unmarshal([]byte(`{"name":"n","version":7,"secret":"s"}`), &th); err != nil {
		t.Fatal(err)
	}
	if th.Version == nil || *th.Version != 7 {
		t.Fatalf("read-only field not decoded: %+v", th)
	}
	out, err := json.Marshal(th)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(out), "version") {
		t.Fatalf("read-only field was sent: %s", out)
	}
	if !strings.Contains(string(out), `"secret":"s"`) {
		t.Fatalf("write-only field was not sent: %s", out)
	}
}

func TestUnknownPropertiesAreIgnored(t *testing.T) {
	var th Thing
	if err := json.Unmarshal([]byte(`{"name":"n","brand_new":{"a":1}}`), &th); err != nil {
		t.Fatal(err)
	}
	if th.Name != "n" {
		t.Fatalf("%+v", th)
	}
}
