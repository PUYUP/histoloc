package share

import (
	"bytes"
	"encoding/xml"
	"image/png"
	"os"
	"testing"
	"time"

	"histoloc/api/internal/store"
)

func TestNumbers(t *testing.T) {
	for n, want := range map[int64]string{0: "0", 999: "999", 1000: "1K", 4615: "4.6K", 173454: "173K", 999999: "1M", 44455315: "44.5M", 2e9: "2B"} {
		if got := Short(n); got != want {
			t.Errorf("Short(%d) = %s, want %s", n, got, want)
		}
	}
	for n, want := range map[int64]string{7: "7", 1234: "1,234", 44455315: "44,455,315", -1234: "-1,234", -123: "-123"} {
		if got := Comma(n); got != want {
			t.Errorf("Comma(%d) = %s", n, got)
		}
	}
	for p, want := range map[float64]string{12.4: "+12%", 3.44: "+3.4%", -3: "−3%", 0: "+0%", -0.01: "+0%", 250: "+250%"} {
		if got := Percent(p); got != want {
			t.Errorf("Percent(%v) = %s, want %s", p, got, want)
		}
	}
}

func TestBadgeIsSafeXML(t *testing.T) {
	b := Badge(`a"><script>x</script>`, "524K <lines>")
	if err := xml.Unmarshal(b, new(struct{})); err != nil || bytes.Contains(b, []byte("<script")) {
		t.Fatalf("%v: %s", err, b)
	}
}

func TestCard(t *testing.T) {
	mk := func(name string, days int, f func(int) int64) *store.Timeline {
		tl := &store.Timeline{Name: name}
		for i := range days {
			tl.Points = append(tl.Points, store.TimelinePoint{At: time.Now().AddDate(0, 0, i-days), Code: f(i)})
		}
		if days > 0 {
			tl.Latest.Code = f(days - 1)
		}
		return tl
	}
	up := mk("A project with a remarkably long name that has to be cut somewhere", 300, func(i int) int64 { return int64(i * 1000) })
	for name, ts := range map[string][]*store.Timeline{
		"one": {up}, "empty": {mk("empty", 0, nil)}, "single day": {mk("x", 1, func(int) int64 { return 5 })},
		"four": {up, mk("b", 50, func(i int) int64 { return int64(i * i * 90) }), mk("c", 0, nil), mk("d", 9, func(int) int64 { return 1 })},
	} {
		for _, fromStart := range []bool{false, true} {
			b, err := Card(ts, "histoloc.com", fromStart)
			if err != nil {
				t.Fatalf("%s: %v", name, err)
			}
			if img, err := png.Decode(bytes.NewReader(b)); err != nil || img.Bounds().Dx() != W || img.Bounds().Dy() != H {
				t.Fatalf("%s: bad picture: %v", name, err)
			}
			if dir := os.Getenv("SHARE_OUT"); dir != "" && !fromStart {
				_ = os.WriteFile(dir+"/card-"+name+".png", b, 0o644)
			}
		}
	}
}
