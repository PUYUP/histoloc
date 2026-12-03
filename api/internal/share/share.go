// Package share draws what other sites show of histoloc: README badges (SVG) and the preview
// picture of a shared link (PNG, because social networks do not take SVG).
package share

import (
	"bytes"
	"fmt"
	"html"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"math"
	"strconv"
	"strings"
	"time"

	"golang.org/x/image/font"
	"golang.org/x/image/font/gofont/gobold"
	"golang.org/x/image/font/gofont/goregular"
	"golang.org/x/image/font/opentype"
	"golang.org/x/image/math/fixed"
	"golang.org/x/image/vector"

	"histoloc/api/internal/store"
)

var regular, bold = mustFont(goregular.TTF), mustFont(gobold.TTF)

func mustFont(ttf []byte) *opentype.Font {
	f, err := opentype.Parse(ttf)
	if err != nil {
		panic(err)
	}
	return f
}

func face(f *opentype.Font, size float64) font.Face {
	fc, err := opentype.NewFace(f, &opentype.FaceOptions{Size: size, DPI: 72, Hinting: font.HintingNone})
	if err != nil {
		panic(err)
	}
	return fc
}

func width(f font.Face, s string) int { return font.MeasureString(f, s).Ceil() }

// Short: 173454 -> "173K", 44455315 -> "44.5M".
func Short(n int64) string {
	f := float64(n)
	for _, u := range []struct {
		div  float64
		unit string
	}{{1e9, "B"}, {1e6, "M"}, {1e3, "K"}} {
		if math.Abs(f) >= u.div*0.9995 {
			v := f / u.div
			if math.Abs(v) < 99.95 {
				return strings.TrimSuffix(strconv.FormatFloat(v, 'f', 1, 64), ".0") + u.unit
			}
			return strconv.FormatFloat(v, 'f', 0, 64) + u.unit
		}
	}
	return strconv.FormatInt(n, 10)
}

// Comma: 173454 -> "173,454".
func Comma(n int64) string {
	s := strconv.FormatInt(n, 10)
	for i := len(s) - 3; i > 0 && s[i-1] != '-'; i -= 3 {
		s = s[:i] + "," + s[i:]
	}
	return s
}

// Percent: "+12%", "−3.4%", "+0%".
func Percent(p float64) string {
	digits := 0
	if math.Abs(p) < 10 {
		digits = 1
	}
	s := strings.TrimSuffix(strconv.FormatFloat(math.Abs(p), 'f', digits, 64), ".0")
	if p < 0 && s != "0" {
		return "−" + s + "%"
	}
	return "+" + s + "%"
}

// ---------------------------------------------------------------- badge

// Badge is a flat two-part badge like the ones READMEs are full of. textLength makes it fit in
// whatever font the viewer has.
func Badge(label, value string) []byte {
	f := face(regular, 11)
	lw, vw := width(f, label)+3, width(f, value)+3
	l, v := lw+12, vw+12
	label, value = html.EscapeString(label), html.EscapeString(value)
	return fmt.Appendf(nil, `<svg xmlns="http://www.w3.org/2000/svg" width="%[1]d" height="20" role="img" aria-label="%[2]s: %[3]s"><title>%[2]s: %[3]s</title>`+
		`<clipPath id="r"><rect width="%[1]d" height="20" rx="3"/></clipPath>`+
		`<g clip-path="url(#r)"><rect width="%[4]d" height="20" fill="#444"/><rect x="%[4]d" width="%[5]d" height="20" fill="#1b64be"/></g>`+
		`<g fill="#fff" font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11"><text x="6" y="14" textLength="%[6]d">%[2]s</text>`+
		`<text x="%[7]d" y="14" textLength="%[8]d">%[3]s</text></g></svg>`,
		l+v, label, value, l, v, lw, l+6, vw)
}

// ---------------------------------------------------------------- preview picture

const (
	W = 1200
	H = 630
)

var (
	paper  = color.RGBA{255, 255, 255, 255}
	ink    = color.RGBA{0x19, 0x19, 0x19, 255}
	muted  = color.RGBA{0x66, 0x66, 0x66, 255}
	grid   = color.RGBA{0xec, 0xec, 0xea, 255}
	series = []color.RGBA{{0x25, 0x7d, 0xe0, 255}, {0xf4, 0x72, 0x30, 255}, {0x00, 0xb8, 0x94, 255}} // --series-1..3
)

// MaxSeries: lines cross, and only these three colours stay apart for everyone.
const MaxSeries = 3

func text(img draw.Image, f font.Face, c color.Color, x, y int, s string) {
	(&font.Drawer{Dst: img, Src: image.NewUniform(c), Face: f, Dot: fixed.P(x, y)}).DrawString(s)
}

// fit returns the largest face up to size in which s is at most max wide, cutting s if need be.
func fit(f *opentype.Font, size, least float64, max int, s string) (font.Face, string) {
	for ; size > least; size -= 2 {
		if fc := face(f, size); width(fc, s) <= max {
			return fc, s
		}
	}
	fc := face(f, least)
	r := []rune(s)
	for len(r) > 1 && width(fc, string(r)+"…") > max {
		r = r[:len(r)-1]
	}
	if len(r) < len([]rune(s)) {
		s = string(r) + "…"
	}
	return fc, s
}

// Card is the preview of one project, or of a comparison of up to three. fromStart puts all first
// days at the left edge.
func Card(ts []*store.Timeline, site string, fromStart bool) ([]byte, error) {
	if len(ts) > MaxSeries {
		ts = ts[:MaxSeries]
	}
	img := image.NewRGBA(image.Rect(0, 0, W, H))
	draw.Draw(img, img.Bounds(), image.NewUniform(paper), image.Point{}, draw.Src)
	const left, right = 64, W - 64

	names := make([]string, len(ts))
	for i, t := range ts {
		names[i] = t.Name
	}
	tf, title := fit(bold, 60, 34, right-left, strings.Join(names, " vs "))
	text(img, tf, ink, left, 104, title)
	top := 250
	if len(ts) == 1 {
		t := ts[0]
		text(img, face(bold, 76), ink, left, 204, Comma(t.Latest.Code))
		x := left + width(face(bold, 76), Comma(t.Latest.Code)) + 20
		text(img, face(regular, 32), muted, x, 204, "lines of code")
		if g, ok := t.Growth(30 * 24 * time.Hour); ok {
			s := Percent(g) + " in 30 days"
			text(img, face(regular, 32), muted, right-width(face(regular, 32), s), 204, s)
		}
	} else {
		// legend with the current size; names are repeated in text, so colour is never alone
		col := (right - left) / len(ts)
		for i, t := range ts {
			x := left + i*col
			draw.Draw(img, image.Rect(x, 146, x+20, 166), image.NewUniform(series[i]), image.Point{}, draw.Src)
			nf, name := fit(regular, 28, 20, col-56, t.Name)
			text(img, nf, muted, x+32, 166, name)
			text(img, face(bold, 44), ink, x+32, 216, Short(t.Latest.Code)+" lines")
		}
		top = 264
	}

	plot := image.Rect(left, top, right, H-96)
	drawLines(img, plot, ts, fromStart)
	text(img, face(bold, 28), ink, left, H-28, "histoloc")
	text(img, face(regular, 24), muted, left+width(face(bold, 28), "histoloc")+16, H-28, "Historical lines of code")
	text(img, face(regular, 24), muted, right-width(face(regular, 24), site), H-28, site)

	var b bytes.Buffer
	err := (&png.Encoder{CompressionLevel: png.BestSpeed}).Encode(&b, img)
	return b.Bytes(), err
}

func drawLines(img *image.RGBA, r image.Rectangle, ts []*store.Timeline, fromStart bool) {
	pos := func(t *store.Timeline, at time.Time) float64 {
		if fromStart {
			return at.Sub(t.Points[0].At).Hours()
		}
		return float64(at.Unix()) / 3600
	}
	lo, hi, max := math.Inf(1), math.Inf(-1), 1.0
	for _, t := range ts {
		for _, p := range t.Points {
			x := pos(t, p.At)
			lo, hi, max = math.Min(lo, x), math.Max(hi, x), math.Max(max, float64(p.Code))
		}
	}
	for i := 0; i <= 4; i++ {
		y := r.Max.Y - i*(r.Dy())/4
		draw.Draw(img, image.Rect(r.Min.X, y, r.Max.X, y+1), image.NewUniform(grid), image.Point{}, draw.Src)
	}
	if hi <= lo {
		return
	}
	small := face(regular, 20)
	if a, b := "day 1", fmt.Sprintf("day %s", Comma(int64((hi-lo)/24)+1)); fromStart {
		text(img, small, muted, r.Min.X, r.Max.Y+26, a)
		text(img, small, muted, r.Max.X-width(small, b), r.Max.Y+26, b)
	} else {
		day := func(h float64) string { return time.Unix(int64(h*3600), 0).UTC().Format("Jan 2006") }
		text(img, small, muted, r.Min.X, r.Max.Y+26, day(lo))
		text(img, small, muted, r.Max.X-width(small, day(hi)), r.Max.Y+26, day(hi))
	}
	for i, t := range ts {
		var xy [][2]float64
		for _, p := range t.Points {
			xy = append(xy, [2]float64{
				float64(r.Min.X) + (pos(t, p.At)-lo)/(hi-lo)*float64(r.Dx()),
				float64(r.Max.Y) - float64(p.Code)/max*float64(r.Dy()-6),
			})
		}
		polyline(img, xy, 5, series[i])
	}
}

// polyline draws a line of the given width with round joins.
func polyline(img *image.RGBA, xy [][2]float64, w float64, c color.Color) {
	z := vector.NewRasterizer(W, H)
	poly := func(pts ...[2]float64) {
		// one winding direction for all pieces, or overlapping ones would cancel out
		area := 0.0
		for i, p := range pts {
			q := pts[(i+1)%len(pts)]
			area += p[0]*q[1] - q[0]*p[1]
		}
		if area < 0 {
			for i, j := 0, len(pts)-1; i < j; i, j = i+1, j-1 {
				pts[i], pts[j] = pts[j], pts[i]
			}
		}
		z.MoveTo(float32(pts[0][0]), float32(pts[0][1]))
		for _, p := range pts[1:] {
			z.LineTo(float32(p[0]), float32(p[1]))
		}
		z.ClosePath()
	}
	for i, p := range xy {
		var dot [][2]float64
		for k := range 12 {
			a := float64(k) * math.Pi / 6
			dot = append(dot, [2]float64{p[0] + w/2*math.Cos(a), p[1] + w/2*math.Sin(a)})
		}
		poly(dot...)
		if i == 0 {
			continue
		}
		q := xy[i-1]
		dx, dy := p[0]-q[0], p[1]-q[1]
		if n := math.Hypot(dx, dy); n > 0 {
			ox, oy := -dy/n*w/2, dx/n*w/2
			poly([2]float64{q[0] + ox, q[1] + oy}, [2]float64{p[0] + ox, p[1] + oy}, [2]float64{p[0] - ox, p[1] - oy}, [2]float64{q[0] - ox, q[1] - oy})
		}
	}
	z.Draw(img, img.Bounds(), image.NewUniform(c), image.Point{})
}
