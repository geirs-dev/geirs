package {pkg}

import "testing"

func TestFormOnlyTypeHoldsAFile(t *testing.T) {
	f := UploadForm{File: FileUpload{Data: []byte("x"), FileName: "a.zip", ContentType: "application/zip"}}
	if string(f.File.Data) != "x" {
		t.Fatal("unexpected data")
	}
}
