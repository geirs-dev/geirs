package {pkg}

import (
	"encoding/json/v2"
	"testing"
	"time"
)

func TestDateAndDateTime(t *testing.T) {
	var d TrackingInfo
	if err := json.Unmarshal([]byte(`{"code":"ZX81","eta":"2024-01-02","status":"pending"}`), &d); err != nil {
		t.Fatal(err)
	}
	if d.Eta == nil || *d.Eta != (Date{Year: 2024, Month: time.January, Day: 2}) {
		t.Fatalf("%+v", d.Eta)
	}
	out, _ := json.Marshal(d)
	var m map[string]any
	_ = json.Unmarshal(out, &m)
	if m["eta"] != "2024-01-02" {
		t.Fatalf("%s", out)
	}
	if err := json.Unmarshal([]byte(`{"code":"ZX81","eta":"2024-13-02","status":"pending"}`), &d); err == nil {
		t.Fatal("expected an error for month 13")
	}
	if err := json.Unmarshal([]byte(`{"code":"ZX81","eta":"2024-01-02T00:00:00Z","status":"pending"}`), &d); err == nil {
		t.Fatal("expected an error for a date-time")
	}
}

func TestDateTimeKeepsItsOffset(t *testing.T) {
	for _, at := range []string{"2024-01-02T03:04:05+02:00", "2024-01-02T03:04:05Z"} {
		var a OperatorAssignment
		raw := `{"assigned_at":"` + at + `","assigned_by":"o0","operator_id":"o1","role":"picker","warehouse_id":"w1"}`
		if err := json.Unmarshal([]byte(raw), &a); err != nil {
			t.Fatal(err)
		}
		out, _ := json.Marshal(a)
		var m map[string]any
		_ = json.Unmarshal(out, &m)
		if m["assigned_at"] != at {
			t.Fatalf("%s", out)
		}
	}
	var a OperatorAssignment
	raw := `{"assigned_at":"2024-01-02T03:04:05+02:00","assigned_by":"o0","operator_id":"o1","role":"picker","warehouse_id":"w1"}`
	if err := json.Unmarshal([]byte(raw), &a); err != nil {
		t.Fatal(err)
	}
	if _, off := a.AssignedAt.Zone(); off != 2*3600 {
		t.Fatalf("offset %d", off)
	}
}
